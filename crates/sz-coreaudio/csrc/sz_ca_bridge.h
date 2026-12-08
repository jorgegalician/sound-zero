/*
 * Sound Zero — Narrow C11 CoreAudio + Mach IPC bridge for `crates/sz-coreaudio`.
 * Threading:
 *   - Control functions (`sz_ca_*`, `sz_link_*`): Main thread.
 *   - IOProc callback: Real-time Audio thread (zero allocs, zero locks).
 */

#ifndef SOUND_ZERO_CA_BRIDGE_H
#define SOUND_ZERO_CA_BRIDGE_H

#include "sz_shared_layout.h"

#include <CoreAudio/CoreAudio.h>
#include <mach/mach.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>

enum { SZ_MAX_OUT_CHANNELS = 64, SZ_MAX_BLOCK_FRAMES = 4096 };

typedef struct sz_ca_device_info {
    uint32_t device_id;
    uint32_t output_channels;
    uint32_t input_channels;
    double nominal_sample_rate;
    uint32_t is_default_output;
    uint32_t is_built_in;
    char uid[256];
    char name[256];
} sz_ca_device_info_t;

typedef struct sz_ca_telemetry {
    uint64_t callbacks;
    uint64_t late_callbacks;
    uint64_t silent_frames;
    int64_t min_margin_frames;
    double sample_rate;
    uint32_t buffer_frames;
    uint32_t applied_safety_frames;
    float peak_left;
    float peak_right;
    uint32_t driver_holding;
    uint32_t driver_io_running;
} sz_ca_telemetry_t;

typedef struct sz_out_chan_map {
    uint32_t buffer_idx;
    uint32_t channel_in_buf;
    uint32_t stride;
} sz_out_chan_map_t;

typedef struct sz_ca_session {
    /* Shared memory link (`sz_mach_link.c`) */
    sz_shared_block_t *block;
    mach_vm_size_t block_size;
    mach_port_t mem_entry;
    pthread_t pulse_thread;
    _Atomic(bool) pulsing;

    /* CoreAudio hardware output (`sz_ca_engine.c`) */
    AudioObjectID device_id;
    AudioDeviceIOProcID io_proc_id;
    AudioObjectID previous_default_output;
    bool claimed_default_output;
    double sample_rate;
    uint32_t buffer_frames;
    double ticks_per_sec;
    double nominal_tpf;
    uint64_t publish_interval_ticks;

    /* Output channel routing */
    sz_out_chan_map_t out_map[SZ_MAX_OUT_CHANNELS];
    uint32_t out_map_count;
    uint16_t primary_left;
    bool has_secondary;
    uint16_t secondary_left;
    _Atomic(uint32_t) global_bypass;

    /* RT-only state (touched exclusively on CoreAudio IOProc thread) */
    bool have_first_clock;
    double first_sample;
    uint64_t first_host;
    uint64_t last_publish_host;
    bool was_running;
    int64_t prev_write_end;
    int64_t settle_frames;
    float scratch_l[SZ_MAX_BLOCK_FRAMES];
    float scratch_r[SZ_MAX_BLOCK_FRAMES];

    /* Atomic telemetry */
    _Atomic(uint64_t) callbacks;
    _Atomic(uint64_t) late_callbacks;
    _Atomic(uint64_t) silent_frames;
    _Atomic(int64_t) min_margin_frames;
    _Atomic(uint32_t) peak_left_bits;
    _Atomic(uint32_t) peak_right_bits;
} sz_ca_session_t;

/* Internal Mach link helpers (`sz_mach_link.c`). */
int32_t sz_link_attach_block(sz_ca_session_t *s, uint32_t *out_owner_uid);
void sz_link_detach_block(sz_ca_session_t *s);

/* Internal CoreAudio device helpers (`sz_ca_devices.c`). */
bool sz_ca_get_prop(AudioObjectID obj, AudioObjectPropertySelector sel,
                    AudioObjectPropertyScope scope, void *out, UInt32 size);
uint32_t sz_ca_count_stream_channels(AudioObjectID dev, AudioObjectPropertyScope scope,
                                     sz_out_chan_map_t *map_out, uint32_t map_cap);
AudioObjectID sz_ca_find_device_by_uid(const char *uid);

/* Public C ABI consumed by `crates/sz-coreaudio/src/lib.rs`. */
uint32_t sz_ca_list_devices(sz_ca_device_info_t *out_list, uint32_t max_count);
int32_t sz_ca_probe_attach(uint32_t *out_owner_uid);
int32_t sz_ca_session_start(const char *device_uid,
                            uint32_t requested_buffer_frames,
                            uint16_t primary_left_ch,
                            uint32_t has_secondary,
                            uint16_t secondary_left_ch,
                            sz_ca_session_t **out_session);
void sz_ca_session_stop(sz_ca_session_t *session);
bool sz_ca_session_claim_system_output(sz_ca_session_t *session);
void sz_ca_session_restore_system_output(sz_ca_session_t *session);
void sz_ca_session_set_bypass(sz_ca_session_t *session, uint32_t global_bypass);
void sz_ca_session_snapshot_telemetry(const sz_ca_session_t *session, sz_ca_telemetry_t *out);
void sz_ca_install_stop_signals(void);
bool sz_ca_stop_requested(void);

#endif /* SOUND_ZERO_CA_BRIDGE_H */
