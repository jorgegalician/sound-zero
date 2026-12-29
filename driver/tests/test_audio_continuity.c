/* Exercise both sides of the actual shared ring without attaching to CoreAudio. */
#include "driver_internal.h"
#include "sz_ca_bridge.h"
#include <string.h>
#include "sz_ca_ring.h"
#include "sz_ca_incidents.h"
#include "sz_ca_inputs.h"
#include "sz_plugin_abi.h"
#include <assert.h>
#include <math.h>
#include <stdlib.h>

static sz_shared_block_t block;
static sz_ca_session_t session;
#include "mic_tests.h"

static void test_incidents(void) {
    sz_ca_session_t *s = &session;
    s->ticks_per_sec = 24000000;
    sz_ca_incident_t event = read_system_ring(s, 1024, 64);
    assert(event.missing_frames == 64 && event.margin_frames == -64 && event.writer_frames == 512);
    assert(event.running && !event.settling && !event.invalidated);
    uint64_t entry = mach_absolute_time();
    record_incident(s, event, entry);
    record_incident(s, event, entry + 100);
    uint64_t drops = 0;
    sz_ca_incident_t out[2];
    assert(sz_ca_session_incidents(s, out, 2, false, &drops) == 1 && drops == 0);
    assert(out[0].margin_frames == -64 && out[0].missing_frames == 64);
    assert(sz_ca_session_incidents(s, out, 2, true, &drops) == 1);
    assert(sz_ca_session_incidents(s, out, 2, true, &drops) == 0);
    event = read_system_ring(s, 960, 64);
    record_incident(s, event, entry + 200);
    assert(sz_ca_session_incidents(s, out, 2, true, &drops) == 0);
    ++s->virtual_overloads;
    record_incident(s, event, entry + 300);
    invalid_output(s, entry + 400);
    assert(sz_ca_session_incidents(s, out, 2, true, &drops) == 2);
    assert(out[0].virtual_overloads == 1 && !out[0].hardware_overloads && out[1].invalid_output);
    for (unsigned i = 0; i <= SZ_INCIDENT_CAPACITY; ++i) {
        ++s->overloads;
        record_incident(s, event, entry + 500 + i);
    }
    assert(sz_ca_session_incidents(s, out, 2, true, &drops) == 2 && drops == 1);
    assert(out[0].hardware_overloads == 1 && out[1].hardware_overloads == 2);
    assert(sz_ca_session_incidents(s, out, 2, false, &drops) == 2 && out[0].hardware_overloads == 3);
}

/* The app writes hardware inputs and the driver reads them for other apps (D56). */
static float planar[SZ_INPUT_CHANNELS][SZ_MAX_BLOCK_FRAMES];
static void write_inputs(int64_t start, uint32_t frames) {
    for (uint32_t c = 0; c < SZ_INPUT_CHANNELS; ++c)
        for (uint32_t f = 0; f < frames; ++f) planar[c][f] = (float)((start + f) % 1000 + 1 + (int64_t)c * 1000);
    write_input_ring(&block, planar, start, frames);
}
static void expect_inputs(int64_t start, uint32_t frames, int64_t lo, int64_t end) {
    static float got[4096 * SZ_INPUT_CHANNELS];
    sz_ring_read_input(&block, start, got, frames);
    for (uint32_t f = 0; f < frames; ++f)
        for (uint32_t c = 0; c < SZ_INPUT_CHANNELS; ++c) {
            const int64_t s = start + f;
            const float want = s >= lo && s < end ? (float)(s % 1000 + 1 + (int64_t)c * 1000) : 0.0f;
            assert(got[f * SZ_INPUT_CHANNELS + c] == want);
        }
}
/* Interleaved device channels land in the input that asked for them; missing ones are silent. */
static void test_capture(void) {
    static sz_ca_session_t s;
    float hw[4 * 3] = {1, 2, 3, 4, 1, 2, 3, 4, 1, 2, 3, 4};
    AudioBufferList in = {.mNumberBuffers = 1, .mBuffers = {{4, sizeof(hw), hw}}};
    s.in_map_count = 4;
    for (uint32_t c = 0; c < 4; ++c) s.in_map[c] = (sz_chan_map_t){0, c, 4};
    s.hw_in_count = 2;
    s.hw_in_lefts[0] = 2;
    s.hw_in_lefts[1] = 4;
    capture_hardware_inputs(&s, &in, 3);
    assert(s.hw_l[0][2] == 3 && s.hw_r[0][2] == 4 && s.hw_l[1][0] == 0 && s.hw_r[1][0] == 0);
    capture_hardware_inputs(&s, NULL, 3);
    assert(s.hw_l[0][2] == 0);
}

static void test_input_device_ring(void) {
    expect_inputs(0, 512, 0, 0); /* nothing written yet */
    int64_t at = 100000;
    for (unsigned i = 0; i < 1000; ++i, at += 64) write_inputs(at, 64); /* wraps several times */
    expect_inputs(at - 512, 512, at - 512, at);
    expect_inputs(at - 100, 512, at - 100, at); /* a reader ahead of the app hears silence, not old audio */
    expect_inputs(at - SZ_INPUT_RING_FRAMES - 256, 512, at - SZ_INPUT_RING_FRAMES, at); /* overwritten */
    write_inputs(at + 640, 64); /* the app skipped ten blocks */
    expect_inputs(at, 1024, at + 640, at + 704);
    write_inputs(5000, 64); /* another device, an earlier timeline */
    expect_inputs(4900, 512, 5000, 5064);
    expect_inputs(at + 640, 64, 0, 0);
    planar[3][0] = NAN;
    write_input_ring(&block, planar, 5064, 1);
    float one[SZ_INPUT_CHANNELS];
    sz_ring_read_input(&block, 5064, one, 1);
    assert(one[3] == 0.0f && one[4] != 0.0f);
    sz_ring_read_input(NULL, 5064, one, 1);
    assert(one[4] == 0.0f);
}

static void test_short_gap(void) {
    sz_ca_session_t *s = &session;
    float stereo[128];
    for (unsigned i = 0; i < 128; ++i) stereo[i] = (i & 1) ? -0.5f : 0.5f;
    for (unsigned gap = 1; gap <= 32; ++gap) {
        sz_ring_write_mix(&block, 1024, stereo, 64);
        read_system_ring(s, 1024, 64);
        sz_ring_write_mix(&block, 1088 + gap, stereo, 64);
        read_system_ring(s, 1088, 64);
        for (unsigned i = 1; i < 64; ++i) {
            assert(fabsf(s->sys_l[i] - s->sys_l[i-1]) <= 0.5f / 32);
            assert(s->sys_r[i] == -s->sys_l[i]);
        }
        assert(s->sys_l[63] == 0.5f);
    }
    /* A short tail miss, then a 32-frame recovery spanning two 16-frame callbacks. */
    sz_ring_write_mix(&block, 2048, stereo, 63);
    read_system_ring(s, 2048, 64);
    float last = s->sys_l[63];
    assert(last == 0.5f * 31 / 32);
    sz_ring_write_mix(&block, 2111, stereo, 64);
    for (unsigned part = 0; part < 2; ++part) {
        read_system_ring(s, 2112 + part * 16, 16);
        for (unsigned i = 0; i < 16; ++i) {
            assert(s->sys_l[i] >= last && s->sys_l[i] - last <= 0.5f / 32);
            last = s->sys_l[i];
        }
    }
    assert(last == 0.5f);
}

static void test_mute_ramp(void) {
    static sz_ca_session_t s;
    memset(&s, 0, sizeof(s));
    s.sample_rate = 48000.0;
    s.out_map_count = 2;
    s.rt_mute_phase = 1.0f;

    /* Fade out over 12 ms (576 samples): bounded sample-to-sample step, then silent blocks count. */
    atomic_store(&s.rt_mute_target, 1u);
    float prev = 1.0f;
    for (unsigned blk = 0; blk < 3; ++blk) {
        for (unsigned i = 0; i < 480; ++i) s.out_planar[0][i] = s.out_planar[1][i] = 1.0f;
        apply_mute_ramp(&s, 480);
        for (unsigned i = 0; i < 480; ++i) {
            assert(s.out_planar[0][i] == s.out_planar[1][i]);
            assert(s.out_planar[0][i] <= prev && prev - s.out_planar[0][i] <= 0.004f);
            prev = s.out_planar[0][i];
        }
        if (blk < 2) assert(atomic_load(&s.rt_mute_silent_blocks) == 0u);
    }
    assert(prev == 0.0f && atomic_load(&s.rt_mute_silent_blocks) == 1u);

    /* Fade back in smoothly to 1.0, clearing silent-block count immediately. */
    atomic_store(&s.rt_mute_target, 0u);
    for (unsigned blk = 0; blk < 2; ++blk) {
        for (unsigned i = 0; i < 480; ++i) s.out_planar[0][i] = s.out_planar[1][i] = 1.0f;
        apply_mute_ramp(&s, 480);
        for (unsigned i = 0; i < 480; ++i) {
            assert(s.out_planar[0][i] >= prev && s.out_planar[0][i] - prev <= 0.004f);
            prev = s.out_planar[0][i];
        }
    }
    assert(prev == 1.0f && atomic_load(&s.rt_mute_silent_blocks) == 0u);
}

static void test_mono_output(void) {
    static sz_ca_session_t s;
    const float in[3][2] = {{1.0f, 1.0f}, {0.5f, 0.0f}, {0.0f, -0.5f}};
    const float want[3] = {1.0f, 0.25f, -0.25f};
    for (unsigned i = 0; i < 3; ++i) {
        s.out_planar[0][i] = in[i][0];
        s.out_planar[1][i] = in[i][1];
    }
    mix_to_mono(&s, 3);
    for (unsigned i = 0; i < 3; ++i) assert(s.out_planar[0][i] == want[i] && s.out_planar[1][i] == want[i]);
}

static void test_future_start(void) {
    static sz_shared_block_t b;
    static sz_ca_session_t s;
    s.block = &b;
    s.sample_rate = 48000;
    s.ticks_per_sec = 24000000;
    float samples[1024] = {0};
    sz_ring_write_mix(&b, 476, samples, 512);
    uint64_t entry = mach_absolute_time();
    for (unsigned i = 0; i < 8; ++i) {
        sz_ca_incident_t e = read_system_ring(&s, i * 64, 64);
        assert(e.valid_start == 476 && e.write_end == 988 && !e.invalidated);
        assert(e.preroll_frames == (i == 7 ? 28 : 64) && e.missing_frames == e.preroll_frames);
        record_incident(&s, e, entry + i * 32000);
    }
    assert(s.startup_missing_frames == 476 && s.invalid_blocks == 8);
    /* A new hole during settling is not pre-roll, even at a positive margin. */
    sz_ring_write_mix(&b, 1100, samples, 64);
    sz_ca_incident_t hole = read_system_ring(&s, 1024, 64);
    assert(!hole.preroll_frames && !hole.invalidated && hole.missing_frames == 64);
    record_incident(&s, hole, entry + 8 * 32000);
    assert(s.last_status.entry_interval_us == 1333 && s.last_status.valid_start == 1100);
    sz_ring_write_mix(&b, 1164, samples, 64);
    sz_ca_incident_t next = read_system_ring(&s, 1164, 64);
    assert(next.writer_continuous && next.writer_advance_frames == 64 && !next.missing_frames);
    sz_ca_incident_t late = read_system_ring(&s, 1228, 64);
    assert(late.writer_continuous && late.writer_advance_frames == 0 && late.margin_frames == -64);
    assert(!late.preroll_frames && late.missing_frames == 64);
}

int main(void) {
    test_future_start();
    test_mono_output();
    test_microphone_clock();
    test_microphone_alias();
    test_input_device_keeps_its_rate();
    sz_ca_session_t *s = &session;
    s->block = &block;
    s->sample_rate = 48000;
    float samples[1024];
    for (unsigned i = 0; i < 1024; ++i) samples[i] = 0.75f;
    sz_ring_write_mix(&block, 512, samples, 512);
    for (unsigned i = 0; i < 1024; ++i) samples[i] = 0.25f;
    sz_ring_write_mix(&block, 32768, samples, 512);
    sz_ring_write_mix(&block, 33792, samples, 512);
    read_system_ring(s, 33280, 512);
    for (unsigned i = 0; i < 512; ++i) assert(!s->sys_l[i] && !s->sys_r[i]);
    assert(s->silent_frames == 512 && s->invalid_blocks == 1 && s->late_callbacks == 0);
    read_system_ring(s, 33792, 512);
    assert(s->sys_r[0] > 0 && s->sys_r[0] < 0.25f && s->sys_r[511] == 0.25f);
    read_system_ring(s, 34304, 512);
    assert(s->sys_l[0] < 0.25f && s->sys_l[31] == 0);
    assert(s->startup_missing_frames == 1024 && s->late_callbacks == 1 && !s->shortfall);
    s->settle_frames = 0;
    read_system_ring(s, 34304, 512);
    assert(s->shortfall == 512 && s->late_callbacks == 2 && s->silent_frames == 1536);
    /* Rewind, wrap, partial overlap, busy writer and stop. */
    sz_ring_write_mix(&block, -256, samples, 512);
    read_system_ring(s, -256, 512);
    assert(s->sys_l[255] == 0.25f && s->sys_r[256] == 0.25f);
    read_system_ring(s, 0, 512);
    assert(s->sys_l[255] == 0.25f && s->sys_r[511] == 0);
    ++block.driver.ring_epoch;
    read_system_ring(s, -256, 512);
    assert(s->sys_l[511] == 0);
    ++block.driver.ring_epoch;
    block.driver.io_running = 0;
    read_system_ring(s, -256, 512);
    assert(s->sys_r[511] == 0);

    memset(samples, 0, sizeof(samples));
    sz_ring_write_mix(&block, 0, samples, 512);
    read_system_ring(s, 0, 512);
    s->settle_frames = 0;
    uint64_t clean = s->active_callbacks;
    read_system_ring(s, 0, 512);
    assert(s->active_callbacks == clean);
    samples[0] = 0.25f;
    sz_ring_write_mix(&block, 512, samples, 512);
    read_system_ring(s, 512, 512);
    assert(s->active_callbacks == clean + 1);

    test_incidents();
    /* A delayed acknowledgement must not charge the same late block twice. */
    block.app.requested_safety_frames = block.driver.applied_safety_frames = 96;
    read_system_ring(s, 1024, 64);
    block.app.requested_safety_frames = 176;
    read_system_ring(s, 1088, 64);
    block.driver.applied_safety_frames = 176;
    assert(take_current_shortfall(s) == 0);
    read_system_ring(s, 1024, 64);
    read_system_ring(s, 1088, 64);
    read_system_ring(s, 1024, 64);
    assert(take_current_shortfall(s) == 128 && !take_current_shortfall(s));
    test_short_gap();
    test_mute_ramp();
    test_capture();
    test_input_device_ring();

    sz_clock_state_t clock = {0};
    block.app.clock_heartbeat_ticks = 10000000;
    block.app.epoch = 1;
    block.app.ticks_per_frame_bits = sz_f64_to_u64(1000000.0 / 48000);
    sz_zero_timestamp_t prev = {0};
    for (unsigned i = 0; i < 4; ++i) {
        block.app.anchor_sample_bits = sz_f64_to_u64(i ? 49152 : 38912);
        block.app.anchor_host_ticks = i ? 10000040 : 9786640;
        block.app.anchor_seq = i == 2 ? 5 : 2*i+2;
        sz_zero_timestamp_t t = sz_clock_compute_zero_timestamp(
            &block, &clock, 10000000+i, 48000, 4096, 1000000);
        assert(t.slaved && t.seed == 1);
        assert(t.sample_time >= prev.sample_time && t.host_time >= prev.host_time);
        prev = t;
    }
    assert(clock.retries == 1);
    block.app.anchor_seq |= 1;
    assert(!sz_clock_compute_zero_timestamp(&block,&clock,12000000,48000,4096,1000000).slaved);
    assert(sz_valid_audio(samples,samples,512));
    samples[511] = NAN;
    assert(!sz_valid_audio(samples,samples,512));
    samples[511] = 1e20f;
    assert(!sz_valid_audio(samples,samples,512));
}
