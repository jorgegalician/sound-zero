/* Smooth 12 ms C1 ramp on output planes so hardware mute toggles never click or pop (I2: RT-safe). */
static inline void apply_mute_ramp(sz_ca_session_t *s, uint32_t frames) {
    const bool want_mute = atomic_load_explicit(&s->rt_mute_target, memory_order_acquire) != 0u;
    float p = s->rt_mute_phase;
    if (!want_mute && p >= 1.0f) {
        if (atomic_load_explicit(&s->rt_mute_silent_blocks, memory_order_relaxed) != 0u) {
            atomic_store_explicit(&s->rt_mute_silent_blocks, 0u, memory_order_release);
        }
        return;
    }
    if (want_mute && p <= 0.0f) {
        for (uint32_t c = 0; c < s->out_map_count; ++c) {
            memset(s->out_planar[c], 0, (size_t)frames * sizeof(float));
        }
        atomic_fetch_add_explicit(&s->rt_mute_silent_blocks, 1u, memory_order_release);
        return;
    }
    const float ramp_frames = (float)(s->sample_rate * 0.012);
    const float step = ramp_frames > 1.0f ? (1.0f / ramp_frames) : 1.0f;
    const float dir = want_mute ? -step : step;
    for (uint32_t f = 0; f < frames; ++f) {
        p += dir;
        if (p < 0.0f) p = 0.0f;
        else if (p > 1.0f) p = 1.0f;
        const float g = p * p * (3.0f - 2.0f * p);
        for (uint32_t c = 0; c < s->out_map_count; ++c) {
            s->out_planar[c][f] *= g;
        }
    }
    s->rt_mute_phase = p;
    atomic_store_explicit(&s->rt_mute_silent_blocks, 0u, memory_order_release);
}

/* A headset on a call has one output channel. Halving the sum keeps full scale from clipping. */
static inline void mix_to_mono(sz_ca_session_t *s, uint32_t frames) {
    for (uint32_t f = 0; f < frames; ++f) {
        s->out_planar[0][f] = s->out_planar[1][f] = 0.5f * (s->out_planar[0][f] + s->out_planar[1][f]);
    }
}

/* Included by the IOProc and its deterministic harness. Single reader and writer.
 * The writer advances valid_start before overwriting, write_end after copying,
 * and brackets timeline changes with an odd epoch. Never spin on a late writer. */
static uint32_t take_current_shortfall(sz_ca_session_t *s) {
    uint64_t peak = atomic_exchange(&s->shortfall, 0);
    uint32_t applied = atomic_load((_Atomic uint32_t *)&s->block->driver.applied_safety_frames);
    return (peak >> 32) == applied ? (uint32_t)peak : 0;
}

static sz_ca_incident_t read_system_ring(sz_ca_session_t *s, int64_t start, uint32_t frames) {
    sz_driver_state_t *d = &s->block->driver;
    uint32_t applied = atomic_load((_Atomic uint32_t *)&d->applied_safety_frames);
    uint32_t requested = atomic_load((_Atomic uint32_t *)&s->block->app.requested_safety_frames);
    uint64_t epoch = atomic_load((_Atomic uint64_t *)&d->ring_epoch);
    bool running = atomic_load((_Atomic uint32_t *)&d->io_running) != 0;
    int64_t end = atomic_load((_Atomic int64_t *)&d->write_end);
    int64_t oldest = atomic_load((_Atomic int64_t *)&d->valid_start);
    int64_t stop = start + frames;
    if (running && (!s->was_running || end < s->prev_write_end || end - s->prev_write_end > 16384))
        s->settle_frames = (int64_t)s->sample_rate;
    const bool continuous = running && s->was_running && epoch == s->prev_ring_epoch;
    const int64_t advance = continuous ? end - s->prev_write_end : 0;
    if (!continuous) {
        s->awaiting_first_sample = running && !s->was_running && !(epoch & 1) && oldest < end;
        s->first_valid_sample = oldest;
    }
    s->prev_ring_epoch = epoch;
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
    /* A future first write is not a copy invalidated by an overwrite. */
    const bool invalidated = reset || (hi > lo && atomic_load((_Atomic int64_t *)&d->valid_start) > lo);
    uint32_t preroll = 0;
    if (s->awaiting_first_sample && !invalidated && settling && start < s->first_valid_sample)
        preroll = s->first_valid_sample >= stop ? frames : (uint32_t)(s->first_valid_sample - start);
    if (stop >= s->first_valid_sample || invalidated || !settling) s->awaiting_first_sample = false;
    if (invalidated) lo = hi = stop;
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
                /* One producer, one exchange-to-zero consumer. A pending HAL change
                 * must not charge the same deficit again at the new safety offset. */
                uint64_t prev = atomic_load(&s->shortfall);
                if (requested == applied && ((prev >> 32) != applied || (uint32_t)prev < deficit))
                    atomic_store(&s->shortfall, ((uint64_t)applied << 32) | deficit);
            }
        } else if (!settling && !missing && audible) atomic_fetch_add(&s->active_callbacks, 1);
    }
    /* A short gap may end before the fade reaches zero. Crossfade from the
     * actual last concealed sample, including across callback boundaries. */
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
                s->resume_l = s->sys_l[i];
                s->resume_r = s->sys_r[i];
            } else {
                s->fade_out = 0;
                if (s->fade_in) {
                    float gain = (33 - s->fade_in--) / 32.0f;
                    s->sys_l[i] = s->resume_l * (1.0f - gain) + s->sys_l[i] * gain;
                    s->sys_r[i] = s->resume_r * (1.0f - gain) + s->sys_r[i] * gain;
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
    return (sz_ca_incident_t){
        .valid_start = oldest, .write_end = end, .preroll_frames = preroll,
        .writer_advance_frames = advance, .writer_continuous = continuous,
        .output_sample = start, .frames = frames, .margin_frames = end - stop,
        .writer_frames = atomic_load((_Atomic uint32_t *)&d->last_cycle_frames),
        .missing_frames = running ? missing : 0, .ring_epoch = epoch,
        .running = running, .settling = settling, .invalidated = invalidated,
        .applied_safety = applied, .requested_safety = requested,
    };
}
