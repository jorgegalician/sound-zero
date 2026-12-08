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

    blk->app.app_pulse_ticks = 1000000000ull; /* t = 1.0 s */
    assert(sz_app_is_alive(blk, 2000000000ull, 0, tps) == true);  /* +1.0 s <= 1.5 s */
    assert(sz_app_is_alive(blk, 2600000000ull, 0, tps) == false); /* +1.6 s > 1.5 s => hide! */

    /* Clean detach hides immediately even with a fresh heartbeat. */
    blk->app.clean_detach = 1u;
    assert(sz_app_is_alive(blk, 1000000001ull, 0, tps) == false);

    free(blk);
}

int main(void) {
    test_slaved_clock_and_garbage_rejection();
    test_ring_wraparound_write();
    test_hide_on_crash_and_clean_detach();
    printf("driver_clock & ring C tests passed.\n");
    return 0;
}
