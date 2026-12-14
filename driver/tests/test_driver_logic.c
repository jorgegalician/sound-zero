/*
 * Standalone host-side C tests for `driver/src/driver_clock.c`:
 * Proves clock-following accuracy, NaN/Inf/garbage clock rejection (I3),
 * ring-buffer wraparound integrity, and hide-on-heartbeat-timeout (I1).
 */

#include "driver_internal.h"

#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void test_slaved_clock_and_garbage_rejection(void) {
    sz_shared_block_t *blk = calloc(1, sizeof(*blk));
    assert(blk != NULL);

    const double ticks_per_sec = 24000000.0; /* Apple Silicon 24 MHz mach clock */
    const double rate = 48000.0;
    const double nominal_tpf = ticks_per_sec / rate; /* 500 ticks/frame */

    sz_clock_state_t st = {.free_anchor_host = 1000000, .seed = 1};

    /* Publish valid slaved clock anchor: sample 8192 at host tick 5_000_000. */
    blk->app.anchor_seq = 2;
    blk->app.epoch = 1;
    blk->app.anchor_sample_bits = sz_f64_to_u64(8192.0);
    blk->app.anchor_host_ticks = 5000000ull;
    blk->app.ticks_per_frame_bits = sz_f64_to_u64(nominal_tpf);
    blk->app.clock_heartbeat_ticks = 5000000ull;

    /* At now = 5_000_000 + 100 * 500, sample is 8292 => zero timestamp must be 8192 @ 5_000_000. */
    sz_zero_timestamp_t ts = sz_clock_compute_zero_timestamp(
        blk, &st, 5050000ull, rate, 4096u, ticks_per_sec);
    assert(ts.slaved == true);
    assert(fabs(ts.sample_time - 8192.0) < 1e-6);
    assert(ts.host_time == 5000000ull);
    assert(ts.seed == 2); /* transitioned from free-running to slaved */

    /* Inject NaN / extreme garbage into shared block (Invariant I3): must fall back safely. */
    blk->app.anchor_sample_bits = sz_f64_to_u64(NAN);
    blk->app.ticks_per_frame_bits = sz_f64_to_u64(1e30);
    sz_zero_timestamp_t ts_bad = sz_clock_compute_zero_timestamp(
        blk, &st, 5100000ull, rate, 4096u, ticks_per_sec);
    assert(ts_bad.slaved == false);
    assert(isfinite(ts_bad.sample_time));
    assert(ts_bad.seed == 3); /* seed bumped on mode change */

    free(blk);
}

static void test_ring_wraparound_write(void) {
    sz_shared_block_t *blk = calloc(1, sizeof(*blk));
    assert(blk != NULL);

    float chunk[128 * SZ_CHANNELS];
    for (uint32_t i = 0; i < 128; ++i) {
        chunk[2 * i] = (float)i;
        chunk[2 * i + 1] = -(float)i;
    }

    /* Write across wrap boundary (SZ_RING_FRAMES - 32 .. SZ_RING_FRAMES + 96). */
    const int64_t start = (int64_t)SZ_RING_FRAMES - 32;
    sz_ring_write_mix(blk, start, chunk, 128);

    assert(blk->driver.write_end == start + 128);
    assert(blk->driver.io_running == 1u);
    assert(blk->driver.cycles_written == 1ull);
    assert(blk->driver.last_cycle_frames == 128u);

    /* Verify frame 0 landed at ring[SZ_RING_FRAMES - 32] and frame 32 wrapped to ring[0]. */
    assert(blk->ring[(size_t)(SZ_RING_FRAMES - 32) * SZ_CHANNELS] == 0.0f);
    assert(blk->ring[0] == 32.0f);
    assert(blk->ring[1] == -32.0f);
    assert(blk->ring[(size_t)95 * SZ_CHANNELS] == 127.0f);

    free(blk);
}

static void test_hide_on_crash_and_clean_detach(void) {
    sz_shared_block_t *blk = calloc(1, sizeof(*blk));
    assert(blk != NULL);
    const double tps = 1e9; /* 1 ns per tick */

    /* Startup grace applies ONLY before first pulse (pulse == 0) and is bounded by SZ_ATTACH_GRACE_MS (1.0 s). */
    const uint64_t attach = 1000000000ull; /* t = 1.0 s */
    assert(sz_app_is_alive(blk, 1500000000ull, attach, tps) == true);  /* +0.5 s < 1.0 s */
    assert(sz_app_is_alive(blk, 2000000000ull, attach, tps) == false); /* +1.0 s >= 1.0 s => hide */

    /* Once pulse != 0, attach grace MUST NOT keep a crashed app visible past SZ_HEARTBEAT_TIMEOUT_MS (1.2 s). */
    blk->app.app_pulse_ticks = 1050000000ull; /* t = 1.05 s */
    assert(sz_app_is_alive(blk, 2250000000ull, attach, tps) == true);  /* +1.20 s <= 1.2 s */
    assert(sz_app_is_alive(blk, 2250000001ull, attach, tps) == false); /* +1.200000001 s > 1.2 s => hide */

    /* RT hang: even if app_pulse_ticks stays fresh, a stalled clock_heartbeat_ticks hides within timeout. */
    blk->app.app_pulse_ticks = 5000000000ull;       /* t = 5.0 s (fresh) */
    blk->app.clock_heartbeat_ticks = 4500000000ull; /* t = 4.5 s (+0.5 s <= 1.2 s) */
    assert(sz_app_is_alive(blk, 5000000000ull, attach, tps) == true);
    blk->app.clock_heartbeat_ticks = 3700000000ull; /* t = 3.7 s (+1.3 s > 1.2 s => RT hung!) */
    assert(sz_app_is_alive(blk, 5000000000ull, attach, tps) == false);

    /* Clean detach hides immediately even with fresh pulse and clock heartbeat. */
    blk->app.clock_heartbeat_ticks = 5000000000ull;
    blk->app.clean_detach = 1u;
    assert(sz_app_is_alive(blk, 5000000001ull, attach, tps) == false);

    free(blk);
}

static void test_block_table_reclamation(void) {
    sz_block_table_t tbl = {0};
    sz_shared_block_t *b1 = calloc(1, sizeof(*b1));
    sz_shared_block_t *b2 = calloc(1, sizeof(*b2));
    assert(b1 != NULL && b2 != NULL);

    uint32_t slot = 0;
    assert(sz_block_acquire(&tbl, &slot) == NULL);

    uint32_t old_slot = 0;
    assert(sz_block_swap_begin(&tbl, b1, &old_slot) == NULL);

    uint32_t r1_slot = 0;
    sz_shared_block_t *r1 = sz_block_acquire(&tbl, &r1_slot);
    assert(r1 == b1);

    /* Swap b1 -> b2 while reader r1 still holds b1: old_slot MUST NOT report drained yet. */
    sz_shared_block_t *old = sz_block_swap_begin(&tbl, b2, &old_slot);
    assert(old == b1);
    assert(old_slot == r1_slot);
    assert(sz_block_slot_drained(&tbl, old_slot) == false);

    /* New readers immediately see b2 while r1 finishes with b1. */
    uint32_t r2_slot = 0;
    sz_shared_block_t *r2 = sz_block_acquire(&tbl, &r2_slot);
    assert(r2 == b2);

    /* Releasing r1 drains old_slot so b1 can be safely unmapped. */
    sz_block_release(&tbl, r1_slot);
    assert(sz_block_slot_drained(&tbl, old_slot) == true);
    sz_block_release(&tbl, r2_slot);

    /* Detach swaps to NULL and drains cleanly. */
    assert(sz_block_swap_begin(&tbl, NULL, &old_slot) == b2);
    assert(sz_block_slot_drained(&tbl, old_slot) == true);
    assert(sz_block_acquire(&tbl, &slot) == NULL);

    free(b1);
    free(b2);
}

/* Finding: `was_slaved` must track the *emitted* mode, so a host_d range fallback followed by a
 * genuinely slaved timestamp still bumps the seed (HAL must see every timeline discontinuity). */
static void test_host_range_fallback_tracks_emitted_mode(void) {
    sz_shared_block_t *blk = calloc(1, sizeof(*blk));
    assert(blk != NULL);
    const double ticks_per_sec = 24000000.0;
    const double rate = 48000.0;
    sz_clock_state_t st = {.free_anchor_host = 0, .seed = 1};

    /* Sane anchor whose previous zero-crossing lands before host tick 0 => host_d < 0 fallback. */
    blk->app.anchor_seq = 2;
    blk->app.epoch = 7;
    blk->app.anchor_sample_bits = sz_f64_to_u64(1000000.0);
    blk->app.anchor_host_ticks = 1000ull;
    blk->app.ticks_per_frame_bits = sz_f64_to_u64(ticks_per_sec / rate);
    blk->app.clock_heartbeat_ticks = 51000ull;
    const sz_zero_timestamp_t fallback =
        sz_clock_compute_zero_timestamp(blk, &st, 51000ull, rate, 4096u, ticks_per_sec);
    assert(fallback.slaved == false);
    assert(fallback.seed == 1); /* still free-running: no discontinuity announced */
    assert(st.was_slaved == false);

    /* Same epoch, now a valid anchor: output switches to slaved => seed MUST change. */
    blk->app.anchor_sample_bits = sz_f64_to_u64(8192.0);
    blk->app.anchor_host_ticks = 5000000ull;
    blk->app.clock_heartbeat_ticks = 5000000ull;
    const sz_zero_timestamp_t good =
        sz_clock_compute_zero_timestamp(blk, &st, 5050000ull, rate, 4096u, ticks_per_sec);
    assert(good.slaved == true);
    assert(good.seed != fallback.seed);

    /* A different app epoch (new session / device switch) with the same anchors bumps again. */
    blk->app.epoch = 8;
    const sz_zero_timestamp_t next =
        sz_clock_compute_zero_timestamp(blk, &st, 5060000ull, rate, 4096u, ticks_per_sec);
    assert(next.slaved == true && next.seed == good.seed + 1);

    /* HAL-thread re-anchor requests are applied by the IO thread: reset count, bump seed. */
    st.free_zero_count = 99;
    sz_clock_reanchor(&st, 123456ull);
    assert(st.free_anchor_host == 123456ull && st.free_zero_count == 0 && st.seed == next.seed + 1);
    free(blk);
}

/* Invariant I3: volume values from HAL clients or shared memory are clamped to 0..1, NaN -> 0. */
static void test_volume_math_clamps_garbage(void) {
    const float nan = nanf("");
    assert(sz_volume_sanitize(nan) == 0.0f && sz_volume_sanitize(-1.0f) == 0.0f);
    assert(sz_volume_sanitize(2.0f) == 1.0f && sz_volume_sanitize(0.25f) == 0.25f);
    assert(sz_volume_from_bits(0x7FC00000u) == 0.0f);       /* NaN bits */
    assert(sz_volume_from_bits(0x7F800000u) == 1.0f);       /* +inf bits */
    assert(sz_volume_from_bits(sz_volume_to_bits(0.5f)) == 0.5f);
    assert(sz_volume_scalar_to_db(1.0f) == 0.0f && sz_volume_scalar_to_db(0.0f) == SZ_VOLUME_MIN_DB);
    assert(sz_volume_scalar_to_db(nan) == SZ_VOLUME_MIN_DB);
    assert(sz_volume_db_to_scalar(nan) == 0.0f && sz_volume_db_to_scalar(-100.0f) == 0.0f);
    assert(sz_volume_db_to_scalar(6.0f) == 1.0f && sz_volume_db_to_scalar(0.0f) == 1.0f);
    for (int i = 0; i <= 100; ++i) { /* round trip stays within float error */
        const float v = (float)i / 100.0f;
        assert(fabsf(sz_volume_db_to_scalar(sz_volume_scalar_to_db(v)) - v) < 1e-5f);
    }
}

static void test_zero_ts_high_host_precision_and_rate_periods(void) {
    assert(sz_zero_period_for_rate(16000.0) == 1024u);
    assert(sz_zero_period_for_rate(48000.0) == 4096u);
    assert(sz_zero_period_for_rate(96000.0) == 8192u);
    assert(sz_zero_period_for_rate(192000.0) == 16384u);
    assert(sz_zero_period_for_rate(NAN) == 4096u);

    sz_shared_block_t *blk = calloc(1, sizeof(*blk));
    assert(blk != NULL);
    const double tps = 1e9;
    const double rate = 48000.0;
    const double tpf = tps / rate; /* 20833.3333... ticks/frame */
    sz_clock_state_t st = {.free_anchor_host = 1000000, .seed = 1};

    /* Host timestamp > 2^54 where `(double)a_host` would lose the low bits. */
    const uint64_t base = (1ull << 55) + 12345ull;
    blk->app.anchor_seq = 2;
    blk->app.epoch = 1;
    blk->app.anchor_sample_bits = sz_f64_to_u64(8192.0);
    blk->app.anchor_host_ticks = base;
    blk->app.ticks_per_frame_bits = sz_f64_to_u64(tpf);
    blk->app.clock_heartbeat_ticks = base;
    const sz_zero_timestamp_t ts1 = sz_clock_compute_zero_timestamp(
        blk, &st, base + 100000ull, rate, 4096u, tps);
    assert(ts1.slaved == true);
    assert(ts1.sample_time == 8192.0);
    assert(ts1.host_time == base); /* exact 64-bit preservation */

    /* Fractional tick delta rounds to nearest tick instead of truncating toward zero:
     * anchor at sample 8192 - 1 => zero_sample 8192 is +1 frame = +20833.333... -> +20833;
     * anchor at sample 8192 - 2 => zero_sample 8192 is +2 frames = +41666.666... -> +41667. */
    sz_clock_state_t st2 = {.free_anchor_host = 1000000, .seed = 1};
    blk->app.anchor_sample_bits = sz_f64_to_u64(8190.0);
    blk->app.anchor_host_ticks = base;
    blk->app.clock_heartbeat_ticks = base + 50000ull;
    const sz_zero_timestamp_t ts2 = sz_clock_compute_zero_timestamp(
        blk, &st2, base + 50000ull, rate, 4096u, tps);
    assert(ts2.slaved == true);
    assert(ts2.sample_time == 8192.0);
    assert(ts2.host_time == base + 41667ull);

    free(blk);
}

int main(void) {
    test_volume_math_clamps_garbage();
    test_slaved_clock_and_garbage_rejection();
    test_host_range_fallback_tracks_emitted_mode();
    test_zero_ts_high_host_precision_and_rate_periods();
    test_ring_wraparound_write();
    test_hide_on_crash_and_clean_detach();
    test_block_table_reclamation();
    printf("driver_clock & ring C tests passed.\n");
    return 0;
}
