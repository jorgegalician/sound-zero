/*
 * Host-side unit tests for `driver_clock.c`, `driver_volume.c`, `driver_props.c`,
 * `driver_security.c` and `driver_clients.c`, compiled with ASan + UBSan in `./tools/gate.sh`.
 */

#include "driver_internal.h"

#include <CoreFoundation/CoreFoundation.h>
#include <assert.h>
#include <mach/mach_time.h>
#include <math.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

/* Driver globals normally defined in `driver_plugin.c`. */
os_log_t g_log = NULL;
AudioServerPlugInHostRef g_host = NULL;
pthread_mutex_t g_mutex = PTHREAD_MUTEX_INITIALIZER;
double g_ticks_per_sec = 1e9;
sz_block_table_t g_blocks = {0};
_Atomic(double) g_rate = 48000.0;
_Atomic(uint32_t) g_safety = SZ_DEFAULT_SAFETY_OFFSET_FRAMES;
_Atomic(uint32_t) g_latency = 0;
_Atomic(bool) g_hidden = true, g_input_hidden = true;
_Atomic(double) g_input_rate = 48000.0;
_Atomic(uint64_t) g_input_io_count = 0;
_Atomic(bool) g_input_rate_pending = false;
_Atomic(uint32_t) g_zero_period = 4096;
_Atomic(uint64_t) g_io_count = 0;
dispatch_semaphore_t g_watch_wake = NULL;

/* Mock HAL host that records `PropertiesChanged` notifications. */
static AudioObjectID g_last_objs[16];
static AudioObjectPropertySelector g_last_sels[16];
static int g_notify_count = 0;

static void reset_notifications(void) {
    g_notify_count = 0;
    memset(g_last_objs, 0, sizeof(g_last_objs));
    memset(g_last_sels, 0, sizeof(g_last_sels));
}

static bool notified(AudioObjectID obj, AudioObjectPropertySelector sel) {
    for (int i = 0; i < g_notify_count; ++i) {
        if (g_last_objs[i] == obj && g_last_sels[i] == sel) return true;
    }
    return false;
}

static OSStatus mock_props_changed(AudioServerPlugInHostRef host, AudioObjectID obj, UInt32 count,
                                   const AudioObjectPropertyAddress *addrs) {
    (void)host;
    for (UInt32 i = 0; i < count && g_notify_count < 16; ++i) {
        g_last_objs[g_notify_count] = obj;
        g_last_sels[g_notify_count] = addrs[i].mSelector;
        g_notify_count += 1;
    }
    return kAudioHardwareNoError;
}

static OSStatus mock_req_cfg(AudioServerPlugInHostRef h, AudioObjectID d, UInt64 a, void *c) {
    (void)h; (void)d; (void)a; (void)c;
    return kAudioHardwareNoError;
}

static AudioServerPlugInHostInterface g_mock_host = {
    .PropertiesChanged = mock_props_changed,
    .RequestDeviceConfigurationChange = mock_req_cfg,
};

static void test_clock_p0_p1_hardening(void) {
    sz_shared_block_t *blk = calloc(1, sizeof(*blk));
    assert(blk != NULL);
    const double tps = 24000000.0;
    sz_clock_state_t st = {.free_anchor_host = 1000000, .seed = 1};

    /* A NaN rate falls back to 48000 Hz without a NaN sample_time. */
    sz_zero_timestamp_t ts_nan = sz_clock_compute_zero_timestamp(NULL, &st, 2000000ull, NAN, 4096u, tps);
    assert(isfinite(ts_nan.sample_time) && !ts_nan.slaved);
    /* A NaN, tiny or huge timebase falls back to 1 GHz instead of overflowing a cast (fuzz find). */
    const double bad_tps[] = {NAN, INFINITY, 1e-300, 1e300};
    for (int i = 0; i < 4; ++i) {
        const sz_zero_timestamp_t t = sz_clock_compute_zero_timestamp(NULL, &st, 3000000ull, 48000.0, 4096u, bad_tps[i]);
        assert(isfinite(t.sample_time) && !t.slaved);
        assert(!sz_app_is_alive(blk, 3000000ull, 2000000ull, bad_tps[i]));
    }

    /* An out-of-range a_sample (> 4.5e15) is rejected from slaving. */
    blk->app.anchor_seq = 2;
    blk->app.epoch = 1;
    blk->app.anchor_sample_bits = sz_f64_to_u64(1e20);
    blk->app.anchor_host_ticks = 5000000ull;
    blk->app.ticks_per_frame_bits = sz_f64_to_u64(tps / 48000.0);
    blk->app.clock_heartbeat_ticks = 5000000ull;
    sz_zero_timestamp_t ts_oob = sz_clock_compute_zero_timestamp(blk, &st, 5050000ull, 48000.0, 4096u, tps);
    assert(!ts_oob.slaved);

    /* The 0.5% tolerance rejects a 44.1 kHz anchor when the virtual device is at 48 kHz. */
    blk->app.anchor_sample_bits = sz_f64_to_u64(8192.0);
    blk->app.ticks_per_frame_bits = sz_f64_to_u64(tps / 44100.0);
    sz_zero_timestamp_t ts_441 = sz_clock_compute_zero_timestamp(blk, &st, 5050000ull, 48000.0, 4096u, tps);
    assert(!ts_441.slaved);

    /* Before IO starts: alive within 2000 ms of attach, hidden from 2000 ms on. */
    blk->app.clock_heartbeat_ticks = 0;
    blk->app.app_pulse_ticks = 2500000000ull; /* fresh pulse at t = 2.5 s */
    assert(sz_app_is_alive(blk, 2500000000ull, 1000000000ull, 1e9) == true);  /* +1.5 s < 2.0 s */
    blk->app.app_pulse_ticks = 3000000000ull; /* fresh pulse at t = 3.0 s */
    assert(sz_app_is_alive(blk, 3000000000ull, 1000000000ull, 1e9) == false); /* +2.0 s >= 2.0 s */

    /* Small forward skew (concurrent write between mach_absolute_time and load) stays alive/slaved,
     * while wildly future garbage timestamps (> 1 s ahead) are rejected (Invariant I3). */
    const uint64_t now_skew = 5000000000ull;
    blk->app.app_pulse_ticks = now_skew + 5000000ull;       /* +5 ms ahead */
    blk->app.clock_heartbeat_ticks = now_skew + 5000000ull; /* +5 ms ahead */
    assert(sz_app_is_alive(blk, now_skew, 1000000000ull, 1e9) == true);
    blk->app.app_pulse_ticks = now_skew + 2000000000ull; /* +2 s ahead (bogus) */
    assert(sz_app_is_alive(blk, now_skew, 1000000000ull, 1e9) == false);

    /* Clock slaving tolerates small forward skew in clock_heartbeat_ticks without bumping seed. */
    blk->app.anchor_seq = 4;
    blk->app.epoch = 2;
    blk->app.anchor_sample_bits = sz_f64_to_u64(8192.0);
    blk->app.anchor_host_ticks = 5050000ull;
    blk->app.ticks_per_frame_bits = sz_f64_to_u64(tps / 48000.0);
    blk->app.clock_heartbeat_ticks = 5050000ull;
    sz_zero_timestamp_t ts_ok =
        sz_clock_compute_zero_timestamp(blk, &st, 5050000ull, 48000.0, 4096u, tps);
    assert(ts_ok.slaved);
    const uint64_t slaved_seed = ts_ok.seed;
    blk->app.clock_heartbeat_ticks = 5050000ull + 120000ull; /* +5 ms ahead at 24 MHz */
    blk->app.anchor_host_ticks = 5050000ull + 120000ull;
    sz_zero_timestamp_t ts_fwd =
        sz_clock_compute_zero_timestamp(blk, &st, 5050000ull, 48000.0, 4096u, tps);
    assert(ts_fwd.slaved && ts_fwd.seed == slaved_seed);
    blk->app.clock_heartbeat_ticks = 5050000ull + (uint64_t)(tps * 2.0); /* +2 s ahead (bogus) */
    sz_zero_timestamp_t ts_bogus =
        sz_clock_compute_zero_timestamp(blk, &st, 5050000ull, 48000.0, 4096u, tps);
    assert(!ts_bogus.slaved);

    free(blk);
}

static void test_volume_and_props(void) {
    sz_shared_block_t *blk = calloc(1, sizeof(*blk));
    assert(blk != NULL);
    uint32_t old_slot = 0;
    (void)sz_block_swap_begin(&g_blocks, blk, &old_slot);

    /* Unsettable volume rejects writes. */
    atomic_store(&g_volume_settable, false);
    atomic_store(&g_volume_bits, sz_volume_to_bits(1.0f));
    atomic_store(&g_app_volume_seq, 0u);
    AudioObjectPropertyAddress scalar_addr = {
        kAudioLevelControlPropertyScalarValue, kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain};
    Float32 half = 0.5f;
    assert(sz_volume_set_prop(&scalar_addr, sizeof(half), &half) == kAudioHardwareIllegalOperationError);
    assert(sz_volume_set_prop(&scalar_addr, sizeof(half), NULL) == kAudioHardwareBadPropertySizeError);

    /* Flipping volume_settable false -> true while keeping scalar 1.0f MUST notify HAL
     * on the volume control (without emitting a spurious static ControlList change). */
    reset_notifications();
    blk->app.volume_scalar_bits = sz_volume_to_bits(1.0f);
    blk->app.volume_settable = 1u;
    blk->app.volume_seq = 1u;
    sz_volume_poll_app(blk);
    assert(atomic_load(&g_volume_settable) == true);
    assert(!notified(SZ_OBJ_DEVICE, kAudioObjectPropertyControlList));
    assert(notified(SZ_OBJ_VOLUME, kAudioLevelControlPropertyScalarValue));

    /* Settable volume writes into shared memory and bumps volume_seq. */
    reset_notifications();
    assert(sz_volume_set_prop(&scalar_addr, sizeof(half), &half) == kAudioHardwareNoError);
    assert(blk->driver.volume_seq == 1u);
    assert(fabsf(sz_volume_from_bits(blk->driver.volume_scalar_bits) - 0.5f) < 1e-6f);
    assert(notified(SZ_OBJ_VOLUME, kAudioLevelControlPropertyScalarValue));

    /* No controls on Input scope, 2 (volume + mute) on Output/Global. */
    AudioObjectPropertyAddress cl_in = {
        kAudioObjectPropertyControlList, kAudioObjectPropertyScopeInput,
        kAudioObjectPropertyElementMain};
    UInt32 sz = 99;
    assert(sz_get_property(SZ_OBJ_DEVICE, &cl_in, 0, NULL, (sz_prop_out_t){0, NULL, &sz}) ==
           kAudioHardwareNoError);
    assert(sz == 0u);
    AudioObjectPropertyAddress cl_out = {
        kAudioObjectPropertyControlList, kAudioObjectPropertyScopeOutput,
        kAudioObjectPropertyElementMain};
    assert(sz_get_property(SZ_OBJ_DEVICE, &cl_out, 0, NULL, (sz_prop_out_t){0, NULL, &sz}) ==
           kAudioHardwareNoError);
    assert(sz == 2u * sizeof(AudioObjectID));

    /* Mute control: unsettable rejects, app publish notifies + sanitizes non-0/1, HAL write bumps seq. */
    atomic_store(&g_mute_settable, false);
    atomic_store(&g_mute_value, 0u);
    atomic_store(&g_app_mute_seq, 0u);
    AudioObjectPropertyAddress mute_addr = {
        kAudioBooleanControlPropertyValue, kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain};
    UInt32 one = 1u, mv = 99u;
    assert(sz_mute_set_prop(&mute_addr, sizeof(one), &one) == kAudioHardwareIllegalOperationError);
    reset_notifications();
    blk->app.mute_settable = 1u;
    blk->app.mute_value = 42u;
    blk->app.mute_seq = 1u;
    sz_volume_poll_app(blk);
    assert(atomic_load(&g_mute_settable) && atomic_load(&g_mute_value) == 1u);
    assert(notified(SZ_OBJ_MUTE, kAudioBooleanControlPropertyValue));
    sz = sizeof(mv);
    assert(sz_get_property(SZ_OBJ_MUTE, &mute_addr, 0, NULL, (sz_prop_out_t){sizeof(mv), &mv, &sz}) ==
           kAudioHardwareNoError && mv == 1u);
    reset_notifications();
    UInt32 zero = 0u;
    assert(sz_mute_set_prop(&mute_addr, sizeof(zero), &zero) == kAudioHardwareNoError);
    assert(blk->driver.mute_seq == 1u && blk->driver.mute_value == 0u);
    assert(notified(SZ_OBJ_MUTE, kAudioBooleanControlPropertyValue));

    atomic_store(&g_latency, 512u);
    UInt32 lat = 0;
    sz = sizeof(lat);
    AudioObjectPropertyAddress lat_out = {
        kAudioDevicePropertyLatency, kAudioObjectPropertyScopeOutput,
        kAudioObjectPropertyElementMain};
    assert(sz_get_property(SZ_OBJ_DEVICE, &lat_out, 0, NULL, (sz_prop_out_t){sizeof(lat), &lat, &sz}) ==
           kAudioHardwareNoError);
    assert(lat == 512u);

    assert(sz_get_property(999, &lat_out, 0, NULL, (sz_prop_out_t){0, NULL, &sz}) ==
           kAudioHardwareBadObjectError);

    (void)sz_block_swap_begin(&g_blocks, NULL, &old_slot);
    free(blk);
}

#include "input_device_tests.h"

static void test_security_visibility(void) {
    sz_shared_block_t *blk = calloc(1, sizeof(*blk));
    assert(blk != NULL);
    mach_timebase_info_data_t tb = {0};
    mach_timebase_info(&tb);
    g_ticks_per_sec = 1e9 * (double)tb.denom / (double)tb.numer;

    const uint64_t now = mach_absolute_time();
    blk->app.app_pulse_ticks = now;
    blk->app.clock_heartbeat_ticks = now;
    uint32_t old_slot = 0;
    (void)sz_block_swap_begin(&g_blocks, blk, &old_slot);

    atomic_store(&g_hidden, true);
    reset_notifications();
    sz_update_visibility();
    assert(atomic_load(&g_hidden) == false);
    assert(notified(SZ_OBJ_DEVICE, kAudioDevicePropertyIsHidden));

    /* Clean detach flips back to hidden and notifies HAL. */
    reset_notifications();
    blk->app.clean_detach = 1u;
    sz_update_visibility();
    assert(atomic_load(&g_hidden) == true);
    assert(notified(SZ_OBJ_DEVICE, kAudioDevicePropertyIsHidden));

    (void)sz_block_swap_begin(&g_blocks, NULL, &old_slot);
    free(blk);
}

static float f32_of(uint32_t bits) {
    float v = 0.0f;
    memcpy(&v, &bits, sizeof(v));
    return v;
}

static void set_gain(sz_client_slot_t *s, float gain) {
    uint32_t bits = 0;
    memcpy(&bits, &gain, sizeof(bits));
    s->gain_bits = bits;
    s->gain_generation = s->generation;
}

static void fill(float *buf, uint32_t frames, float l, float r) {
    for (uint32_t f = 0; f < frames; ++f) {
        buf[2u * f] = l;
        buf[2u * f + 1u] = r;
    }
}

static void test_clients(void) {
    sz_shared_block_t *blk = calloc(1, sizeof(*blk));
    assert(blk != NULL);
    uint32_t old_slot = 0;
    (void)sz_block_swap_begin(&g_blocks, blk, &old_slot);
    float buf[2 * 64];
    sz_client_slot_t *s0 = &blk->clients[0];

    /* A new client is published with its pid and plays at unity until the app sets a gain. */
    AudioServerPlugInClientInfo music = {.mClientID = 7, .mProcessID = 123};
    assert(sz_clients_add(SZ_OBJ_DEVICE, &music) == kAudioHardwareNoError);
    assert(s0->client_id == 7 && s0->pid == 123 && s0->generation != 0);
    fill(buf, 64, 0.5f, -0.25f);
    sz_clients_process_output(7, buf, 64);
    assert(buf[0] == 0.5f && buf[1] == -0.25f);
    assert(f32_of(s0->peak_left_bits) == 0.5f && f32_of(s0->peak_right_bits) == 0.25f);

    /* The app's gain applies; peaks are the app's own level, measured before it (D18), so a
     * muted app still reads as playing. */
    s0->peak_left_bits = s0->peak_right_bits = 0;
    set_gain(s0, 0.5f);
    fill(buf, 64, 0.5f, -0.25f);
    sz_clients_process_output(7, buf, 64);
    assert(buf[126] == 0.25f && buf[127] == -0.125f);
    assert(f32_of(s0->peak_left_bits) == 0.5f && f32_of(s0->peak_right_bits) == 0.25f);
    s0->peak_left_bits = s0->peak_right_bits = 0;
    set_gain(s0, 0.0f);
    fill(buf, 64, 0.5f, -0.25f);
    sz_clients_process_output(7, buf, 64);
    assert(buf[0] == 0.0f && buf[127] == 0.0f);
    assert(f32_of(s0->peak_left_bits) == 0.5f && f32_of(s0->peak_right_bits) == 0.25f);

    /* Garbage gains are clamped to 0..1: never amplified, NaN mutes, NaN samples never peak. */
    set_gain(s0, 4.0f);
    fill(buf, 64, 0.5f, 0.5f);
    sz_clients_process_output(7, buf, 64);
    assert(buf[0] < 0.5f && buf[126] == 0.5f);
    set_gain(s0, NAN);
    sz_clients_process_output(7, buf, 64);
    assert(buf[0] == 0.0f);
    set_gain(s0, 1.0f);
    s0->peak_left_bits = 0;
    buf[0] = NAN;
    sz_clients_process_output(7, buf, 64);
    assert(f32_of(s0->peak_left_bits) == 0.0f);
    const uint32_t snan_bits = 0x7F85E34Au; /* signalling NaN: fmaxf would return NaN (fuzz find) */
    memcpy(&buf[1], &snan_bits, sizeof(float));
    s0->peak_right_bits = 0;
    sz_clients_process_output(7, buf, 64);
    assert(f32_of(s0->peak_left_bits) == 0.0f && f32_of(s0->peak_right_bits) == 0.0f);

    /* A gain set for a client never applies to the next client in the same slot. */
    set_gain(s0, 0.0f);
    const uint32_t old_gen = s0->generation;
    assert(sz_clients_remove(SZ_OBJ_DEVICE, &music) == kAudioHardwareNoError);
    assert(s0->client_id == 0 && s0->generation != old_gen);
    AudioServerPlugInClientInfo safari = {.mClientID = 9, .mProcessID = 456};
    assert(sz_clients_add(SZ_OBJ_DEVICE, &safari) == kAudioHardwareNoError);
    assert(s0->client_id == 9 && s0->gain_generation == old_gen);
    fill(buf, 64, 0.5f, 0.5f);
    sz_clients_process_output(9, buf, 64);
    assert(buf[0] == 0.5f);

    blk->app.protect_clients = 1;
    sz_clients_process_output(9, buf, 64);
    assert(buf[0] == 0 && buf[127] == 0);
    set_gain(s0, 0);
    fill(buf, 64, 0.5f, 0.5f);
    sz_clients_process_output(9, buf, 64);
    assert(buf[0] == 0 && buf[127] == 0);

    /* Unknown clients, wrong objects and a full table are harmless. */
    sz_clients_process_output(4242, buf, 64);
    assert(sz_clients_add(SZ_OBJ_STREAM, &safari) == kAudioHardwareBadObjectError);
    for (UInt32 id = 100; id < 100 + SZ_MAX_CLIENTS; ++id) {
        AudioServerPlugInClientInfo c = {.mClientID = id, .mProcessID = 1};
        assert(sz_clients_add(SZ_OBJ_DEVICE, &c) == kAudioHardwareNoError);
    }
    sz_clients_process_output(100 + SZ_MAX_CLIENTS - 1, buf, 64);

    /* A fresh attach republishes every connected client. */
    sz_shared_block_t *fresh = calloc(1, sizeof(*fresh));
    assert(fresh != NULL);
    sz_clients_publish_all(fresh);
    assert(fresh->clients[0].client_id == 9 && fresh->clients[0].pid == 456);
    free(fresh);

    (void)sz_block_swap_begin(&g_blocks, NULL, &old_slot);
    free(blk);
}

int main(void) {
    g_log = os_log_create(SZ_DRIVER_BUNDLE_ID, "test");
    g_host = &g_mock_host;
    test_clock_p0_p1_hardening();
    test_volume_and_props();
    test_security_visibility();
    test_input_device_props();
    test_input_device_visibility();
    test_clients();
    printf("driver_volume, driver_props, driver_security, driver_clients & clock unit tests passed.\n");
    return 0;
}
