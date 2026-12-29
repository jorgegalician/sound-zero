/*
 * Sound Zero — Pure, RT-safe driver clock-following, visibility, ring-write, and volume logic.
 * Thread: Audio IO thread (`sz_clock_compute_zero_timestamp`, `sz_ring_write_mix`)
 *         and Watch thread (`sz_app_is_alive`). Zero allocations, zero locks.
 */

#include "driver_internal.h"

#include <math.h>
#include <stdatomic.h>
#include <string.h>

double sz_u64_to_f64(uint64_t bits) {
    double d = 0.0;
    memcpy(&d, &bits, sizeof(d));
    return d;
}

uint64_t sz_f64_to_u64(double val) {
    uint64_t b = 0;
    memcpy(&b, &val, sizeof(b));
    return b;
}

/* Volume control math: every value read from HAL clients or shared memory passes through here. */
float sz_volume_sanitize(float v) {
    return (v >= 0.0f) ? (v <= 1.0f ? v : 1.0f) : 0.0f; /* NaN and negatives -> 0 */
}

float sz_volume_from_bits(uint32_t bits) {
    float v = 0.0f;
    memcpy(&v, &bits, sizeof(v));
    return sz_volume_sanitize(v);
}

uint32_t sz_volume_to_bits(float v) {
    const float s = sz_volume_sanitize(v);
    uint32_t b = 0;
    memcpy(&b, &s, sizeof(b));
    return b;
}

float sz_volume_scalar_to_db(float v) {
    return SZ_VOLUME_MIN_DB * (1.0f - sqrtf(sz_volume_sanitize(v)));
}

float sz_volume_db_to_scalar(float db) {
    if (!(db > SZ_VOLUME_MIN_DB)) return 0.0f; /* NaN and below range -> 0 */
    const float x = db >= 0.0f ? 1.0f : 1.0f - db / SZ_VOLUME_MIN_DB;
    return x * x;
}

uint32_t sz_zero_period_for_rate(double rate) {
    return rate < 32000.0 ? 1024u : rate > 114000.0 ? 16384u : rate > 57000.0 ? 8192u : 4096u;
}

uint32_t sz_clamp_safety_frames(uint32_t requested) {
    if (requested < SZ_MIN_SAFETY_OFFSET_FRAMES) return SZ_MIN_SAFETY_OFFSET_FRAMES;
    if (requested > SZ_MAX_SAFETY_OFFSET_FRAMES) return SZ_MAX_SAFETY_OFFSET_FRAMES;
    return requested;
}

/* Returns true when `ts` is non-zero and within `max_age_ticks` behind `now_ticks`,
 * or up to `max_future_ticks` ahead (concurrent writer race between clock read and load). */
static bool sz_tick_within_window(uint64_t ts, uint64_t now_ticks, uint64_t max_age_ticks,
                                  uint64_t max_future_ticks, bool inclusive_age) {
    if (ts == 0) return false;
    if (ts > now_ticks) return (ts - now_ticks) <= max_future_ticks;
    const uint64_t age = now_ticks - ts;
    return inclusive_age ? (age <= max_age_ticks) : (age < max_age_ticks);
}

bool sz_app_is_alive(const sz_shared_block_t *block,
                     uint64_t now_ticks,
                     uint64_t attach_ticks,
                     double ticks_per_sec) {
    if (!block || !(ticks_per_sec >= 1e6 && ticks_per_sec <= 1e12)) return false;
    const _Atomic uint32_t *clean_ptr = (const _Atomic uint32_t *)&block->app.clean_detach;
    if (atomic_load_explicit(clean_ptr, memory_order_acquire) != 0) return false;

    const uint64_t skew_ticks = (uint64_t)ticks_per_sec;
    const uint64_t timeout_ticks =
        (uint64_t)((double)SZ_HEARTBEAT_TIMEOUT_MS * 1e-3 * ticks_per_sec);
    const _Atomic uint64_t *pulse_ptr = (const _Atomic uint64_t *)&block->app.app_pulse_ticks;
    const uint64_t pulse = atomic_load_explicit(pulse_ptr, memory_order_acquire);
    if (pulse != 0) {
        if (!sz_tick_within_window(pulse, now_ticks, timeout_ticks, skew_ticks, true)) return false;
        const _Atomic uint64_t *hb_ptr =
            (const _Atomic uint64_t *)&block->app.clock_heartbeat_ticks;
        const uint64_t hb = atomic_load_explicit(hb_ptr, memory_order_acquire);
        if (hb != 0) return sz_tick_within_window(hb, now_ticks, timeout_ticks, skew_ticks, true);
        const uint64_t pre_io_ticks =
            (uint64_t)((double)SZ_MAX_SILENCE_RECOVERY_MS * 1e-3 * ticks_per_sec);
        return sz_tick_within_window(attach_ticks, now_ticks, pre_io_ticks, skew_ticks, false);
    }

    const uint64_t grace_ticks = (uint64_t)((double)SZ_ATTACH_GRACE_MS * 1e-3 * ticks_per_sec);
    return sz_tick_within_window(attach_ticks, now_ticks, grace_ticks, skew_ticks, false);
}

sz_zero_timestamp_t sz_clock_compute_zero_timestamp(const sz_shared_block_t *block,
                                                    sz_clock_state_t *st,
                                                    uint64_t now_ticks,
                                                    double rate,
                                                    uint32_t period,
                                                    double ticks_per_sec) {
    sz_zero_timestamp_t out = {0};
    if (!(rate >= (double)SZ_MIN_SAMPLE_RATE_HZ && rate <= (double)SZ_MAX_SAMPLE_RATE_HZ)) {
        rate = 48000.0;
    }
    if (period == 0) {
        period = 4096u;
    }
    if (!(ticks_per_sec >= 1e6 && ticks_per_sec <= 1e12)) { /* NaN, Inf, absurd timebases */
        ticks_per_sec = 1e9;
    }

    const double nominal_tpf = ticks_per_sec / rate;
    const uint64_t one_sec_ticks = (uint64_t)ticks_per_sec;

    bool slaved = false;
    double a_sample = 0.0;
    double tpf = 0.0;
    uint64_t a_host = 0;
    uint32_t epoch = 0;

    if (block) {
        const _Atomic uint64_t *hb_ptr =
            (const _Atomic uint64_t *)&block->app.clock_heartbeat_ticks;
        const uint64_t hb = atomic_load_explicit(hb_ptr, memory_order_acquire);
        const bool fresh_hb =
            sz_tick_within_window(hb, now_ticks, one_sec_ticks, one_sec_ticks, false);

        if (fresh_hb) {
            const sz_app_state_t *a = &block->app;
            const _Atomic uint32_t *seq_ptr = (const _Atomic uint32_t *)&a->anchor_seq;
            bool busy = true;
            for (int tries = 0; tries < 4 && !slaved; ++tries) {
                const uint32_t s1 = atomic_load_explicit(seq_ptr, memory_order_acquire);
                if ((s1 & 1u) != 0u) continue;
                a_sample = sz_u64_to_f64(atomic_load_explicit((const _Atomic uint64_t *)&a->anchor_sample_bits, memory_order_relaxed));
                a_host = atomic_load_explicit((const _Atomic uint64_t *)&a->anchor_host_ticks, memory_order_relaxed);
                tpf = sz_u64_to_f64(atomic_load_explicit((const _Atomic uint64_t *)&a->ticks_per_frame_bits, memory_order_relaxed));
                epoch = atomic_load_explicit((const _Atomic uint32_t *)&a->epoch, memory_order_relaxed);
                const double hw = sz_u64_to_f64(atomic_load((const _Atomic uint64_t *)&a->hardware_sample_rate_bits));
                if (st->scaled && hw >= (double)SZ_MIN_SAMPLE_RATE_HZ && hw <= (double)SZ_MAX_SAMPLE_RATE_HZ) {
                    a_sample *= rate / hw;
                    tpf *= hw / rate;
                }
                atomic_thread_fence(memory_order_acquire);
                const uint32_t s2 = atomic_load_explicit(seq_ptr, memory_order_relaxed);

                /* Invariant I3: reject NaN, Inf, out-of-range samples, wild rate ratios, or stale anchors. */
                const bool host_ok = sz_tick_within_window(
                    a_host, now_ticks, one_sec_ticks * 5ull, one_sec_ticks, false);
                const bool sample_ok = isfinite(a_sample) && a_sample >= -4.5e15 && a_sample <= 4.5e15;
                const bool sane = sample_ok && isfinite(tpf) &&
                                  (tpf > nominal_tpf * 0.995) && (tpf < nominal_tpf * 1.005) && host_ok;
                busy = s1 != s2;
                slaved = !busy && sane;
                if (!busy) break;
            }
            if (slaved) {
                st->anchor_sample = a_sample;
                st->anchor_host = a_host;
                st->anchor_tpf = tpf;
            } else if (busy && st->was_slaved && st->anchor_host &&
                       sz_tick_within_window(st->anchor_host, now_ticks, one_sec_ticks, one_sec_ticks, false)) {
                ++st->retries;
                a_sample = st->anchor_sample;
                a_host = st->anchor_host;
                tpf = st->anchor_tpf;
                epoch = st->last_epoch;
                slaved = true;
            }
        }
    }

    if (slaved) {
        const double dt = now_ticks >= a_host ? (double)(now_ticks - a_host) : -(double)(a_host - now_ticks);
        const double zero_sample = floor((a_sample + dt / tpf) / (double)period) * (double)period;
        const double delta = round((zero_sample - a_sample) * tpf);
        const bool ok = isfinite(zero_sample) && zero_sample >= -4.5e15 && zero_sample <= 4.5e15 &&
                        isfinite(delta) && delta > -4.5e18 && delta < 4.5e18;
        const uint64_t mag = ok ? (uint64_t)fabs(delta) : 0ull;
        const bool ok_h = ok && (delta >= 0.0 ? mag <= UINT64_MAX - a_host : a_host > mag);
        const uint64_t host = ok_h ? (delta >= 0.0 ? a_host + mag : a_host - mag) : 0ull;
        if (ok_h && host > 0 && host < 9000000000000000000ull) {
            out.sample_time = zero_sample;
            out.host_time = host;
            out.slaved = true;
        } else slaved = false;
    }

    if (!slaved) {
        const double ticks_per_period = nominal_tpf * (double)period;
        const uint64_t elapsed =
            now_ticks >= st->free_anchor_host ? (now_ticks - st->free_anchor_host) : 0ull;
        const uint64_t count = (uint64_t)((double)elapsed / ticks_per_period);
        if (count > st->free_zero_count) {
            st->free_zero_count = count;
        }
        out.sample_time = (double)(st->free_zero_count * (uint64_t)period);
        out.host_time = st->free_anchor_host + (uint64_t)((double)st->free_zero_count * ticks_per_period);
        out.slaved = false;
    }

    /* Decide discontinuity only after the host_d fallback so `was_slaved` reflects the output. */
    if (slaved && st->was_slaved && epoch == st->last_epoch && st->last_host &&
        (out.sample_time <= st->last_sample || out.host_time < st->last_host)) {
        if (st->last_sample - out.sample_time <= period && out.host_time <= st->last_host + one_sec_ticks) {
            out.sample_time = st->last_sample;
            out.host_time = st->last_host;
        } else {
            ++st->seed;
            ++st->resets;
        }
    }
    if (slaved != st->was_slaved || (slaved && epoch != st->last_epoch)) {
        st->seed += 1;
        ++st->resets;
        st->was_slaved = slaved;
        st->last_epoch = epoch;
    }
    if (slaved) {
        st->last_sample = out.sample_time;
        st->last_host = out.host_time;
    }
    out.seed = st->seed;
    return out;
}

void sz_clock_reanchor(sz_clock_state_t *st, uint64_t now_ticks) {
    st->last_host = st->anchor_host = 0;
    st->free_anchor_host = now_ticks;
    st->free_zero_count = 0;
    st->seed += 1;
}

void sz_ring_write_mix(sz_shared_block_t *block, int64_t start_sample,
                       const float *interleaved_stereo, uint32_t frames) {
    if (!block || !interleaved_stereo || frames == 0) return;
    const float *src = interleaved_stereo;
    int64_t start = start_sample;
    uint32_t count = frames;
    if (count > SZ_RING_FRAMES) {
        const uint32_t skip = count - SZ_RING_FRAMES;
        src += (size_t)skip * SZ_CHANNELS;
        start += (int64_t)skip;
        count = SZ_RING_FRAMES;
    }

    sz_driver_state_t *d = &block->driver;
    _Atomic uint64_t *epoch = (_Atomic uint64_t *)&d->ring_epoch;
    _Atomic int64_t *lo = (_Atomic int64_t *)&d->valid_start;
    const bool reset = !atomic_load((_Atomic uint32_t *)&d->io_running) ||
                       start != atomic_load((_Atomic int64_t *)&d->write_end);
    if (reset) atomic_fetch_add(epoch, 1);
    const int64_t oldest = start + count - (int64_t)SZ_RING_FRAMES;
    if (reset || atomic_load(lo) < oldest) atomic_store(lo, reset ? start : oldest);
    atomic_thread_fence(memory_order_release);
    for (uint32_t f = 0; f < count; ++f) {
        size_t i = ((uint32_t)(start + f) & (SZ_RING_FRAMES - 1u)) * SZ_CHANNELS;
        for (size_t c = 0; c < SZ_CHANNELS; ++c)
            atomic_store_explicit((_Atomic float *)&block->ring[i+c], src[2*f+c], memory_order_relaxed);
    }
    _Atomic uint32_t *last_frames = (_Atomic uint32_t *)&block->driver.last_cycle_frames;
    _Atomic uint64_t *cycles = (_Atomic uint64_t *)&block->driver.cycles_written;
    _Atomic int64_t *write_end = (_Atomic int64_t *)&block->driver.write_end;
    _Atomic uint32_t *io_running = (_Atomic uint32_t *)&block->driver.io_running;

    atomic_store_explicit(last_frames, count, memory_order_relaxed);
    atomic_fetch_add_explicit(cycles, 1ull, memory_order_relaxed);
    atomic_store_explicit(write_end, start + (int64_t)count, memory_order_release);
    atomic_store_explicit(io_running, 1u, memory_order_release);
    if (reset) atomic_fetch_add(epoch, 1);
}

static void read_input_bounds(const sz_shared_block_t *b, int64_t *lo, int64_t *end) {
    *end = atomic_load((const _Atomic int64_t *)&b->app.input_write_end);
    *lo = atomic_load((const _Atomic int64_t *)&b->app.input_valid_start);
}

void sz_ring_read_input(const sz_shared_block_t *block, int64_t start_sample, float *out, uint32_t frames) {
    memset(out, 0, (size_t)frames * SZ_INPUT_CHANNELS * sizeof(float));
    if (!block) return;
    int64_t lo = 0, end = 0;
    read_input_bounds(block, &lo, &end);
    for (uint32_t f = 0; f < frames; ++f) {
        const int64_t s = start_sample + f;
        if (s < lo || s >= end) continue;
        const float *src = &block->input_ring[((uint32_t)s & (SZ_INPUT_RING_FRAMES - 1u)) * SZ_INPUT_CHANNELS];
        for (size_t c = 0; c < SZ_INPUT_CHANNELS; ++c) {
            const float v = atomic_load_explicit((const _Atomic float *)&src[c], memory_order_relaxed);
            out[f * SZ_INPUT_CHANNELS + c] = isfinite(v) ? v : 0.0f;
        }
    }
    /* Drop what the app replaced while it was being copied. */
    atomic_thread_fence(memory_order_acquire);
    read_input_bounds(block, &lo, &end);
    for (uint32_t f = 0; f < frames; ++f) {
        if (start_sample + f < lo || start_sample + f >= end)
            memset(&out[(size_t)f * SZ_INPUT_CHANNELS], 0, SZ_INPUT_CHANNELS * sizeof(float));
    }
}

sz_shared_block_t *sz_block_acquire(sz_block_table_t *tbl, uint32_t *out_slot) {
    for (int tries = 0; tries < 2; ++tries) {
        const uint32_t idx = atomic_load_explicit(&tbl->active, memory_order_acquire) & 1u;
        atomic_fetch_add_explicit(&tbl->slots[idx].refs, 1u, memory_order_seq_cst);
        sz_shared_block_t *blk = atomic_load_explicit(&tbl->slots[idx].ptr, memory_order_seq_cst);
        if (blk) {
            *out_slot = idx;
            return blk;
        }
        atomic_fetch_sub_explicit(&tbl->slots[idx].refs, 1u, memory_order_release);
        if ((atomic_load_explicit(&tbl->active, memory_order_acquire) & 1u) == idx) return NULL;
    }
    return NULL;
}

void sz_block_release(sz_block_table_t *tbl, uint32_t slot) {
    atomic_fetch_sub_explicit(&tbl->slots[slot & 1u].refs, 1u, memory_order_release);
}

sz_shared_block_t *sz_block_swap_begin(sz_block_table_t *tbl, sz_shared_block_t *fresh, uint32_t *out_old_slot) {
    const uint32_t cur = atomic_load_explicit(&tbl->active, memory_order_relaxed) & 1u;
    const uint32_t next = cur ^ 1u;
    atomic_store_explicit(&tbl->slots[next].ptr, fresh, memory_order_release);
    atomic_store_explicit(&tbl->active, next, memory_order_release);
    *out_old_slot = cur;
    return atomic_exchange_explicit(&tbl->slots[cur].ptr, NULL, memory_order_seq_cst);
}

bool sz_block_slot_drained(const sz_block_table_t *tbl, uint32_t slot) {
    return atomic_load_explicit(&tbl->slots[slot & 1u].refs, memory_order_seq_cst) == 0u;
}

/* Raises a non-negative f32 peak stored as bits (non-negative floats order like their bits).
 * Bounded retries keep the IO thread wait-free if the app is swapping the peak at the same time. */
static void raise_peak_bits(uint32_t *bits, float peak) {
    uint32_t want = 0;
    memcpy(&want, &peak, sizeof(want));
    uint32_t cur = atomic_load_explicit((_Atomic uint32_t *)bits, memory_order_relaxed);
    for (int tries = 0; tries < 4 && want > cur; ++tries) {
        if (atomic_compare_exchange_weak_explicit((_Atomic uint32_t *)bits, &cur, want,
                                                  memory_order_relaxed, memory_order_relaxed)) {
            return;
        }
    }
}

void sz_client_apply(sz_client_slot_t *slot, uint32_t generation, float *buf, uint32_t frames, bool protect) {
    const bool mine = atomic_load_explicit((const _Atomic uint32_t *)&slot->gain_generation,
                                           memory_order_acquire) == generation;
    const float gain = mine ? sz_volume_from_bits(atomic_load_explicit(
                                  (const _Atomic uint32_t *)&slot->gain_bits, memory_order_relaxed))
                            : (protect ? 0.0f : 1.0f);
    _Atomic uint32_t *current = (_Atomic uint32_t *)&slot->current_gain_bits;
    float level = mine ? sz_volume_from_bits(atomic_load_explicit(current, memory_order_relaxed)) : gain;
    float peak_l = 0.0f;
    float peak_r = 0.0f;
    for (uint32_t f = 0; f < frames; ++f) {
        const float l = buf[2u * f];
        const float r = buf[2u * f + 1u];
        level = gain == 0 ? 0 : level + fminf(1.0f/32, fmaxf(-1.0f/32, gain - level));
        if (level != 1.0f) {
            buf[2u * f] = l * level;
            buf[2u * f + 1u] = r * level;
        }
        if (fabsf(l) > peak_l) peak_l = fabsf(l); /* the app's own level; `>` skips every NaN */
        if (fabsf(r) > peak_r) peak_r = fabsf(r); /* (fmaxf returns NaN for signalling NaNs) */
    }
    atomic_store_explicit(current, sz_volume_to_bits(level), memory_order_relaxed);
    raise_peak_bits(&slot->peak_left_bits, peak_l);
    raise_peak_bits(&slot->peak_right_bits, peak_r);
}
