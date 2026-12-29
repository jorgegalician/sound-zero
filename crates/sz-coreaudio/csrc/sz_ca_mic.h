/* A microphone that is not part of the playing device, so it runs on its own clock (D58).
 *
 * Its IOProc writes a ring; the output's IOProc reads it at a rate that is corrected by at most
 * 0.5 % so that the distance between the two never drifts. The system audio path is not touched.
 * `mic_write` runs on the microphone's audio thread and `mic_read` on the output's. Neither ever
 * waits or allocates (I2). */
#ifndef SOUND_ZERO_CA_MIC_H
#define SOUND_ZERO_CA_MIC_H

#include "sz_ca_bridge.h"
#include "sz_ca_resample.h"

#include <string.h>

enum { SZ_MIC_RING = 32768, SZ_MIC_SPAN = 8192, SZ_MIC_CHUNK = 256, SZ_MIC_FADE = 64 };

struct sz_ca_mic {
    AudioObjectID device_id;
    AudioDeviceIOProcID io_proc_id;
    double rate, ticks_per_sec;
    sz_chan_map_t map[SZ_MAX_IN_CHANNELS];
    uint32_t channels;
    uint16_t left;

    /* Written by the microphone's IOProc. */
    _Atomic(uint64_t) callbacks;
    _Atomic(uint32_t) block; /* frames in its latest callback */
    _Atomic(int64_t) write_end;
    _Atomic(uint32_t) anchor_seq;
    _Atomic(int64_t) anchor_end; /* this many samples had arrived ... */
    _Atomic(uint64_t) anchor_host; /* ... at this host time */
    _Atomic(float) ring[2][SZ_MIC_RING];

    /* Used by the output's IOProc only, once attached. */
    sz_rs_kernel_t kernel;
    double out_rate;
    bool locked;
    double pos;    /* next source sample to play */
    double phase;  /* clock estimate minus `pos` when the two were locked together */
    double err;    /* smoothed drift from that phase, in source samples */
    double margin; /* extra samples kept in the ring; grows after each miss */
    int64_t resume; /* after a gap, nothing older than this is played */
    int64_t last_end;
    uint64_t last_host;
    float gain, last_l, last_r;
    float span[2][SZ_MIC_SPAN];
    _Atomic(uint64_t) misses;
    _Atomic(uint32_t) latency_us;
};

/* One callback's audio. A microphone with one channel is heard on both sides. `end_host` is when
 * the last of these samples was captured. */
static inline void mic_write(sz_ca_mic_t *m, const AudioBufferList *in, uint64_t end_host) {
    if (!in || m->left >= m->channels) return;
    const sz_chan_map_t a = m->map[m->left];
    const sz_chan_map_t b = m->left + 1u < m->channels ? m->map[m->left + 1u] : a;
    if (a.buffer_idx >= in->mNumberBuffers || b.buffer_idx >= in->mNumberBuffers || !a.stride || !b.stride) return;
    const AudioBuffer *ba = &in->mBuffers[a.buffer_idx], *bb = &in->mBuffers[b.buffer_idx];
    const uint32_t frames = ba->mDataByteSize / ((uint32_t)sizeof(float) * a.stride);
    if (!ba->mData || !bb->mData || !frames || frames > SZ_MAX_BLOCK_FRAMES ||
        bb->mDataByteSize / ((uint32_t)sizeof(float) * b.stride) < frames) return;
    const int64_t start = atomic_load_explicit(&m->write_end, memory_order_relaxed);
    const float *sa = (const float *)ba->mData, *sb = (const float *)bb->mData;
    for (uint32_t f = 0; f < frames; ++f) {
        const uint32_t i = (uint32_t)(start + f) & (SZ_MIC_RING - 1u);
        const float l = sa[f * a.stride + a.channel_in_buf], r = sb[f * b.stride + b.channel_in_buf];
        atomic_store_explicit(&m->ring[0][i], isfinite(l) ? l : 0.0f, memory_order_relaxed);
        atomic_store_explicit(&m->ring[1][i], isfinite(r) ? r : 0.0f, memory_order_relaxed);
    }
    const uint32_t seq = atomic_load_explicit(&m->anchor_seq, memory_order_relaxed);
    atomic_store_explicit(&m->anchor_seq, seq + 1u, memory_order_relaxed);
    atomic_thread_fence(memory_order_release);
    atomic_store_explicit(&m->anchor_end, start + frames, memory_order_relaxed);
    atomic_store_explicit(&m->anchor_host, end_host, memory_order_relaxed);
    atomic_store_explicit(&m->anchor_seq, seq + 2u, memory_order_release);
    atomic_store_explicit(&m->block, frames, memory_order_relaxed);
    atomic_store_explicit(&m->write_end, start + frames, memory_order_release);
    atomic_fetch_add_explicit(&m->callbacks, 1u, memory_order_relaxed);
}

/* How many samples the microphone's clock has reached at host time `host`. False once it stopped. */
static inline bool mic_clock(sz_ca_mic_t *m, uint64_t host, double *out) {
    for (int tries = 0; tries < 4; ++tries) {
        const uint32_t s1 = atomic_load_explicit(&m->anchor_seq, memory_order_acquire);
        if (s1 & 1u) continue;
        const int64_t end = atomic_load_explicit(&m->anchor_end, memory_order_relaxed);
        const uint64_t at = atomic_load_explicit(&m->anchor_host, memory_order_relaxed);
        atomic_thread_fence(memory_order_acquire);
        if (atomic_load_explicit(&m->anchor_seq, memory_order_relaxed) != s1) continue;
        m->last_end = end;
        m->last_host = at;
        break;
    }
    if (!m->last_host) return false;
    const double ahead = host >= m->last_host ? (double)(host - m->last_host) : -(double)(m->last_host - host);
    *out = (double)m->last_end + ahead / m->ticks_per_sec * m->rate;
    return fabs(ahead) < m->ticks_per_sec;
}

/* Decides whether this block can play and at which `step`. Losing the lock costs a short fade. */
static inline bool mic_follow(sz_ca_mic_t *m, uint64_t out_host, uint32_t frames, double *step) {
    const int64_t end = atomic_load_explicit(&m->write_end, memory_order_acquire);
    const double ratio = m->rate / m->out_rate, block = atomic_load_explicit(&m->block, memory_order_relaxed);
    double clock = 0.0;
    if (!mic_clock(m, out_host, &clock)) { m->locked = false; m->resume = end; return false; }
    if (!m->locked) {
        if (m->margin < 0.004 * m->rate) m->margin = 0.004 * m->rate;
        const double need = frames * ratio + SZ_RS_TAPS / 2 + 1.0 + block + m->margin;
        if ((double)end < need + SZ_RS_TAPS + (double)m->resume) return false;
        m->pos = (double)end - need;
        m->phase = clock - m->pos;
        m->err = 0.0;
        m->locked = true;
    }
    const double e = clock - m->phase - m->pos;
    m->err += (e - m->err) * fmin(1.0, frames / (0.5 * m->out_rate));
    *step = ratio * (1.0 + fmax(-0.005, fmin(0.005, m->err / (2.0 * m->rate))));
    const bool late = m->pos + (frames - 1.0) * *step + SZ_RS_TAPS / 2 + 1.0 > (double)end;
    const bool lost = fabs(e) > 0.1 * m->rate ||
                      m->pos < (double)end - (SZ_MIC_RING - 2 * SZ_MAX_BLOCK_FRAMES);
    if (late) {
        /* Its callbacks come less evenly than assumed: keep more in hand from now on. */
        m->margin = fmin(m->margin + 0.5 * block, 0.1 * m->rate);
        atomic_fetch_add_explicit(&m->misses, 1u, memory_order_relaxed);
    }
    m->locked = !late && !lost;
    if (!m->locked) m->resume = end;
    return m->locked;
}

static inline void mic_read(sz_ca_mic_t *m, uint64_t out_host, uint32_t frames, float *l, float *r) {
    double step = 1.0;
    const bool play = mic_follow(m, out_host, frames, &step);
    const float slope = 1.0f / SZ_MIC_FADE;
    if (!play) {
        for (uint32_t f = 0; f < frames; ++f) {
            m->gain = m->gain > slope ? m->gain - slope : 0.0f;
            l[f] = m->last_l * m->gain;
            r[f] = m->last_r * m->gain;
        }
        return;
    }
    for (uint32_t at = 0; at < frames; at += SZ_MIC_CHUNK) {
        const uint32_t n = frames - at < SZ_MIC_CHUNK ? frames - at : SZ_MIC_CHUNK;
        const int64_t base = (int64_t)floor(m->pos) - (SZ_RS_TAPS / 2 - 1);
        uint32_t span = (uint32_t)(n * step) + SZ_RS_TAPS + 2u;
        if (span > SZ_MIC_SPAN) span = SZ_MIC_SPAN;
        for (uint32_t c = 0; c < 2; ++c)
            for (uint32_t i = 0; i < span; ++i)
                m->span[c][i] = atomic_load_explicit(&m->ring[c][(uint32_t)(base + i) & (SZ_MIC_RING - 1u)],
                                                     memory_order_relaxed);
        for (uint32_t f = 0; f < n; ++f) {
            const double p = m->pos + f * step, whole = floor(p);
            const uint32_t i = (uint32_t)((int64_t)whole - (SZ_RS_TAPS / 2 - 1) - base);
            if (i + SZ_RS_TAPS > SZ_MIC_SPAN) break;
            m->last_l = sz_rs_at(&m->kernel, &m->span[0][i], p - whole);
            m->last_r = sz_rs_at(&m->kernel, &m->span[1][i], p - whole);
            m->gain = m->gain + slope < 1.0f ? m->gain + slope : 1.0f;
            l[at + f] = m->last_l * m->gain;
            r[at + f] = m->last_r * m->gain;
        }
        m->pos += n * step;
    }
    const double held = (double)atomic_load_explicit(&m->write_end, memory_order_relaxed) - m->pos;
    atomic_store_explicit(&m->latency_us, held > 0.0 ? (uint32_t)(held / m->rate * 1e6) : 0u, memory_order_relaxed);
}

/* Control thread, while no output reads `m`. */
static inline void mic_prepare(sz_ca_mic_t *m, double out_rate) {
    if (m->out_rate != out_rate) sz_rs_design(&m->kernel, m->rate / out_rate);
    m->out_rate = out_rate;
    m->locked = false;
    m->gain = m->last_l = m->last_r = 0.0f;
}

#endif /* SOUND_ZERO_CA_MIC_H */
