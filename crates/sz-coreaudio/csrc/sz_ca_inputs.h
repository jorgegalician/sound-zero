/* Hardware inputs: capture from the device, and the way out to the Sound Zero input device (D56).
 * Included by the IOProc and its deterministic harness. Never waits or allocates (I2). */

#include "sz_ca_mic.h"

/* One device channel into `dst`, or silence when the device does not deliver it. */
static void capture_channel(const sz_ca_session_t *s, const AudioBufferList *in, uint32_t channel,
                            float *dst, uint32_t frames) {
    memset(dst, 0, (size_t)frames * sizeof(float));
    if (!in || channel >= s->in_map_count) return;
    const sz_chan_map_t m = s->in_map[channel];
    if (m.buffer_idx >= in->mNumberBuffers || m.stride == 0 || m.channel_in_buf >= m.stride) return;
    const AudioBuffer *b = &in->mBuffers[m.buffer_idx];
    if (!b->mData || (uint64_t)b->mDataByteSize < (uint64_t)frames * (uint64_t)m.stride * sizeof(float)) return;
    const float *src = (const float *)b->mData;
    for (uint32_t f = 0; f < frames; ++f) dst[f] = src[f * m.stride + m.channel_in_buf];
}

static void capture_hardware_inputs(sz_ca_session_t *s, const AudioBufferList *in, uint32_t frames) {
    for (uint32_t i = 0; i < s->hw_in_count; ++i) {
        capture_channel(s, in, s->hw_in_lefts[i], s->hw_l[i], frames);
        capture_channel(s, in, s->hw_in_lefts[i] + 1u, s->hw_r[i], frames);
    }
}

/* Inputs from other devices. `reading_mics` tells the control thread when it may free one. */
static void read_mics(sz_ca_session_t *s, uint64_t out_host, uint32_t frames) {
    atomic_store(&s->reading_mics, true);
    for (uint32_t i = 0; i < s->hw_in_count; ++i) {
        sz_ca_mic_t *m = atomic_load(&s->mics[i]);
        if (m) mic_read(m, out_host, frames, s->hw_l[i], s->hw_r[i]);
    }
    atomic_store(&s->reading_mics, false);
}

/* One writer (this IOProc); any number of readers in the driver, which drop what
 * `input_valid_start` says is being replaced. */
static void write_input_ring(sz_shared_block_t *b, float (*planar)[SZ_MAX_BLOCK_FRAMES],
                             int64_t start, uint32_t frames) {
    _Atomic int64_t *lo = (_Atomic int64_t *)&b->app.input_valid_start;
    _Atomic int64_t *end = (_Atomic int64_t *)&b->app.input_write_end;
    const int64_t oldest = start + (int64_t)frames - (int64_t)SZ_INPUT_RING_FRAMES;
    if (start != atomic_load(end)) {
        /* A new timeline: nothing is valid while the two bounds change. */
        atomic_store(lo, INT64_MAX);
        atomic_store(end, start);
        atomic_store(lo, start);
    } else if (atomic_load(lo) < oldest) {
        atomic_store(lo, oldest);
    }
    atomic_thread_fence(memory_order_release);
    for (uint32_t f = 0; f < frames; ++f) {
        float *dst = &b->input_ring[((uint32_t)(start + f) & (SZ_INPUT_RING_FRAMES - 1u)) * SZ_INPUT_CHANNELS];
        for (uint32_t c = 0; c < SZ_INPUT_CHANNELS; ++c)
            atomic_store_explicit((_Atomic float *)&dst[c], planar[c][f], memory_order_relaxed);
    }
    atomic_store_explicit(end, start + (int64_t)frames, memory_order_release);
}

/* Passes the processed inputs on. Bluetooth playback changes rate when a call starts, but an app
 * that is already recording must not see that, so the input device keeps its own rate then (D58).
 * Its sample n is the hardware's sample n / ratio, and the driver scales the clock the same way. */
static void write_sends(sz_ca_session_t *s, int64_t start, uint32_t frames) {
    if (s->send_ratio == 1.0) { write_input_ring(s->block, s->send_planar, start, frames); return; }
    if (start != s->send_next) memset(s->send_line, 0, sizeof(s->send_line));
    s->send_next = start + frames;
    for (uint32_t at = 0; at < frames; at += SZ_SEND_CHUNK) {
        const uint32_t n = frames - at < SZ_SEND_CHUNK ? frames - at : SZ_SEND_CHUNK;
        const double from = (double)(start + at);
        const int64_t first = (int64_t)ceil(from * s->send_ratio);
        const uint32_t count = (uint32_t)((int64_t)ceil((from + n) * s->send_ratio) - first);
        for (uint32_t c = 0; c < SZ_INPUT_CHANNELS; ++c) {
            float *line = s->send_line[c];
            memcpy(line + SZ_RS_TAPS, s->send_planar[c] + at, n * sizeof(float));
            for (uint32_t k = 0; k < count; ++k) {
                /* Half a kernel late, so nothing is needed from the next block. */
                const double p = fmax(0.0, (double)(first + k) / s->send_ratio - from) + SZ_RS_TAPS / 2;
                uint32_t i = (uint32_t)p;
                if (i > n + SZ_RS_TAPS / 2 - 1u) i = n + SZ_RS_TAPS / 2 - 1u;
                s->send_out[c][k] = sz_rs_at(&s->send_kernel, line + i - (SZ_RS_TAPS / 2 - 1), p - i);
            }
            memmove(line, line + n, SZ_RS_TAPS * sizeof(float));
        }
        write_input_ring(s->block, s->send_out, first, count);
    }
}
