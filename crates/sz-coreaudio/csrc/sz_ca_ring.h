/* Included by the IOProc and its deterministic harness. Single reader and writer.
 * The writer advances valid_start before overwriting, write_end after copying,
 * and brackets timeline changes with an odd epoch. Never spin on a late writer. */
static void read_system_ring(sz_ca_session_t *s, int64_t start, uint32_t frames) {
    sz_driver_state_t *d = &s->block->driver;
    uint64_t epoch = atomic_load((_Atomic uint64_t *)&d->ring_epoch);
    bool running = atomic_load((_Atomic uint32_t *)&d->io_running) != 0;
    int64_t end = atomic_load((_Atomic int64_t *)&d->write_end);
    int64_t oldest = atomic_load((_Atomic int64_t *)&d->valid_start);
    int64_t stop = start + frames;
    if (running && (!s->was_running || end < s->prev_write_end || end - s->prev_write_end > 16384))
        s->settle_frames = (int64_t)s->sample_rate;
    s->prev_write_end = end;
    s->was_running = running;
    bool settling = s->settle_frames > 0;
    if (settling) s->settle_frames -= frames;

    int64_t lo = oldest > start ? oldest : start, hi = end < stop ? end : stop;
    if (!running || (epoch & 1) || hi <= lo) lo = hi = stop;
    bool audible = false;
    for (int64_t i = lo; i < hi; ++i) {
        float *src = &s->block->ring[((uint32_t)i & (SZ_RING_FRAMES - 1)) * 2];
        s->sys_l[i-start] = atomic_load_explicit((_Atomic float *)src, memory_order_relaxed);
        s->sys_r[i-start] = atomic_load_explicit((_Atomic float *)(src+1), memory_order_relaxed);
        audible |= s->sys_l[i-start] != 0 || s->sys_r[i-start] != 0;
    }
    atomic_thread_fence(memory_order_acquire);
    const bool reset = (epoch & 1) || atomic_load((_Atomic uint64_t *)&d->ring_epoch) != epoch;
    if (reset || atomic_load((_Atomic int64_t *)&d->valid_start) > lo) lo = hi = stop;
    uint32_t missing = frames - (uint32_t)(hi - lo);
    if (running) {
        int64_t margin = end - stop;
        if (!settling && !reset) {
            unsigned bin = margin < 0 ? 0 : margin == 0 ? 1 :
                2u + (63u - (unsigned)__builtin_clzll((uint64_t)margin));
            atomic_fetch_add_explicit(&s->margin_histogram[bin > 15 ? 15 : bin], 1, memory_order_relaxed);
        }
        if (margin < atomic_load(&s->min_margin_frames)) atomic_store(&s->min_margin_frames, margin);
        if (missing) {
            atomic_fetch_add(&s->silent_frames, missing);
            atomic_fetch_add(&s->invalid_blocks, 1);
            if (settling) atomic_fetch_add(&s->startup_missing_frames, missing);
        }
        if (margin < 0) {
            atomic_fetch_add(&s->late_callbacks, 1);
            if (!settling && !reset) {
                uint32_t deficit = -margin > SZ_MAX_SAFETY_OFFSET_FRAMES ?
                    SZ_MAX_SAFETY_OFFSET_FRAMES : (uint32_t)-margin;
                uint32_t prev = atomic_load(&s->shortfall);
                while (prev < deficit && !atomic_compare_exchange_weak(&s->shortfall, &prev, deficit)) {}
            }
        } else if (!settling && !missing && audible) atomic_fetch_add(&s->active_callbacks, 1);
    }
    /* Fade the last real sample to zero and fade in the next valid run. */
    if (!running && s->fade_out == 32) {
        memset(s->sys_l, 0, frames * sizeof(float));
        memset(s->sys_r, 0, frames * sizeof(float));
    } else if (missing || s->fade_in) {
        for (uint32_t i = 0; i < frames; ++i) {
            if (start+i < lo || start+i >= hi) {
                s->fade_in = 32;
                if (s->fade_out < 32) ++s->fade_out;
                float gain = (32 - s->fade_out) / 32.0f;
                s->sys_l[i] = s->last_l * gain;
                s->sys_r[i] = s->last_r * gain;
            } else {
                s->fade_out = 0;
                if (s->fade_in) {
                    float gain = (33 - s->fade_in--) / 32.0f;
                    s->sys_l[i] *= gain;
                    s->sys_r[i] *= gain;
                }
                s->last_l = s->sys_l[i];
                s->last_r = s->sys_r[i];
            }
        }
    } else {
        s->last_l = s->sys_l[frames-1];
        s->last_r = s->sys_r[frames-1];
        s->fade_out = 0;
    }
}
