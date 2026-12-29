/* Hardware inputs: capture from the device, and the way out to the Sound Zero input device (D56).
 * Included by the IOProc and its deterministic harness. Never waits or allocates (I2). */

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
