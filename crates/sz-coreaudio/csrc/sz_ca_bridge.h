/*
 * Sound Zero — Narrow C11 CoreAudio + Mach IPC bridge for `crates/sz-coreaudio`.
 * Threading:
 *   - Control functions (`sz_ca_*`, `sz_link_*`): Main thread.
 *   - IOProc callback: Real-time Audio thread (zero allocs, zero locks).
 *   - CoreAudio property listeners: set atomic event flags only (zero locks).
 */

#ifndef SOUND_ZERO_CA_BRIDGE_H
#define SOUND_ZERO_CA_BRIDGE_H

#include "sz_ca_resample.h"
#include "sz_shared_layout.h"

#include <CoreAudio/CoreAudio.h>
#include <dispatch/dispatch.h>
#include <mach/mach.h>
#include <os/lock.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>

enum {
    SZ_MAX_OUT_CHANNELS = 32,
    SZ_MAX_IN_CHANNELS = 32,
    SZ_MAX_HW_INPUTS = 4,
    SZ_MAX_BLOCK_FRAMES = 4096,
    SZ_SEND_CHUNK = 512, /* resampled at most sixfold (8 to 48 kHz), so it fits a block */
};

enum {
    SZ_WORLD_EVT_DEVICES_CHANGED = 1u << 0,
    SZ_WORLD_EVT_DEVICE_DIED = 1u << 1,
    SZ_WORLD_EVT_RATE_CHANGED = 1u << 2,
    SZ_WORLD_EVT_DEFAULT_CHANGED = 1u << 3,
    SZ_WORLD_EVT_STREAM_CONFIG_CHANGED = 1u << 4,
    SZ_WORLD_EVT_TIMING_CHANGED = 1u << 5,
};

typedef void (*sz_rt_process_fn_t)(void *user_ctx,
                                   const float *sys_left,
                                   const float *sys_right,
                                   const float *const *hw_in_lefts,
                                   const float *const *hw_in_rights,
                                   uint32_t hw_in_count,
                                   float *const *out_channels,
                                   uint32_t out_channel_count,
                                   float *const *send_channels, /* Sound Zero input device */
                                   uint32_t send_channel_count,
                                   uint32_t frames);

typedef struct sz_ca_device_info {
    uint32_t device_id;
    uint32_t output_channels;
    uint32_t input_channels;
    double nominal_sample_rate;
    uint32_t is_default_output;
    uint32_t is_built_in;
    uint32_t transport;   /* kAudioDevicePropertyTransportType four-char code, 0 if unknown */
    uint32_t data_source; /* output kAudioDevicePropertyDataSource ('hdpn' = headphone jack), 0 if none */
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
    uint32_t requested_safety_frames;
    uint32_t driver_holding;
    uint32_t driver_io_running;
    uint32_t input_channel_count;
    uint32_t output_channel_count;
    uint32_t is_wireless;
    uint64_t active_callbacks;
    uint64_t startup_missing_frames;
    uint64_t invalid_blocks;
    uint64_t output_gaps;
    uint64_t overloads;
    uint64_t render_overruns;
    uint64_t max_render_us;
    uint64_t max_block_frames;
    uint64_t min_block_frames;
    uint64_t clock_retries;
    uint64_t clock_resets;
    uint64_t plugin_latency_frames;
    uint64_t deadline_misses;
    uint64_t min_slack_us;
    uint64_t margin_histogram[16];
    double driver_sample_rate;
    uint64_t hardware_safety_frames;
    /* Control-thread totals filled by Rust after the native snapshot. */
    uint64_t session_id, recovery_count, total_missing_frames, total_invalid_blocks;
    uint64_t total_deadline_misses, total_output_gaps, main_latency_frames;

} sz_ca_telemetry_t;

typedef struct sz_chan_map {
    uint32_t buffer_idx;
    uint32_t channel_in_buf;
    uint32_t stride;
} sz_chan_map_t;

typedef struct sz_ca_mic sz_ca_mic_t; /* `sz_ca_mic.h` */

/* Internal app ABI only. The IOProc publishes completed records to one control reader. */
enum { SZ_INCIDENT_CAPACITY = 128 };
typedef struct sz_ca_incident {
    uint64_t host_ticks, callback, render_us, ring_epoch, clock_resets;
    uint64_t hardware_overloads, virtual_overloads;
    int64_t output_sample, output_gap_frames, margin_frames, slack_us;
    uint32_t frames, writer_frames, missing_frames, applied_safety, requested_safety;
    uint32_t running, settling, invalidated, invalid_output, render_overrun, deadline_miss;
    uint32_t clock_restarted;
    int64_t valid_start, write_end, writer_advance_frames;
    uint64_t entry_interval_us;
    uint32_t preroll_frames, writer_continuous;
} sz_ca_incident_t;
_Static_assert(sizeof(sz_ca_incident_t) == 176, "incident ABI");

typedef struct sz_ca_session {
    /* Shared memory link (`sz_mach_link.c`) */
    sz_shared_block_t *block;
    mach_vm_size_t block_size;
    mach_port_t mem_entry;
    pthread_t pulse_thread;
    _Atomic(bool) pulsing;
    bool attached, protect_clients;

    /* CoreAudio hardware I/O (`sz_ca_engine.c`) */
    AudioObjectID device_id;
    AudioDeviceIOProcID io_proc_id;
    AudioObjectID previous_default_output;
    AudioObjectID previous_default_system_output;
    bool claimed_default_output;
    bool listeners_installed;
    AudioObjectID virtual_device_id;
    dispatch_queue_t listener_queue;
    AudioObjectPropertyListenerBlock listener_block;
    AudioObjectPropertyListenerBlock volume_listener_block;
    AudioObjectPropertyListenerBlock mute_listener_block;
    AudioObjectPropertyListenerBlock virtual_overload_block;
    bool is_wireless;
    double sample_rate;
    uint32_t buffer_frames;
    uint32_t hw_latency_frames, hw_safety_frames;
    double ticks_per_sec;
    double nominal_tpf;
    uint64_t publish_interval_ticks;

    /* Channel maps & Rust RT callback */
    sz_chan_map_t out_map[SZ_MAX_OUT_CHANNELS];
    uint32_t out_map_count;
    bool mono_output; /* both sides of Main are mapped to the device's only channel */
    sz_chan_map_t in_map[SZ_MAX_IN_CHANNELS];
    uint32_t in_map_count;
    uint16_t hw_in_lefts[SZ_MAX_HW_INPUTS];
    uint32_t hw_in_count;
    _Atomic(bool) feeds_input_device; /* there is a hardware input to pass on (D56) */
    _Atomic(sz_ca_mic_t *) mics[SZ_MAX_HW_INPUTS]; /* inputs that come from another device (D58) */
    _Atomic(bool) reading_mics;
    sz_rt_process_fn_t rt_callback;
    void *rt_ctx;

    /* Pre-allocated RT scratch buffers (zero allocations on audio thread, I2) */
    bool have_first_clock;
    uint32_t clock_epoch; /* published in `app.epoch`; changes on every new clock timeline */
    double first_sample;
    uint64_t first_host;
    uint64_t last_publish_host, last_output_host;
    int64_t next_sample;
    bool had_sample;
    float last_l, last_r;
    float resume_l, resume_r;
    unsigned fade_in, fade_out;
    bool was_running;
    int64_t prev_write_end, first_valid_sample;
    uint64_t prev_ring_epoch, previous_entry;
    bool awaiting_first_sample;
    int64_t settle_frames;
    float sys_l[SZ_MAX_BLOCK_FRAMES];
    float sys_r[SZ_MAX_BLOCK_FRAMES];
    float hw_l[SZ_MAX_HW_INPUTS][SZ_MAX_BLOCK_FRAMES];
    float hw_r[SZ_MAX_HW_INPUTS][SZ_MAX_BLOCK_FRAMES];
    float out_planar[SZ_MAX_OUT_CHANNELS][SZ_MAX_BLOCK_FRAMES];
    float send_planar[SZ_INPUT_CHANNELS][SZ_MAX_BLOCK_FRAMES];
    /* The way to the input device's own rate, when it differs from this device's (D58). */
    double send_ratio; /* input device samples per sample here */
    int64_t send_next;
    sz_rs_kernel_t send_kernel;
    float send_line[SZ_INPUT_CHANNELS][SZ_RS_TAPS + SZ_SEND_CHUNK];
    float send_out[SZ_INPUT_CHANNELS][SZ_MAX_BLOCK_FRAMES];

    /* Atomic telemetry & lock-free hardware event flags */
    _Atomic(uint64_t) active_callbacks;
    _Atomic(uint64_t) startup_missing_frames;
    _Atomic(uint64_t) invalid_blocks;
    _Atomic(uint64_t) output_gaps;
    _Atomic(uint64_t) overloads;
    _Atomic(uint64_t) render_overruns;
    _Atomic(uint64_t) max_render_us;
    _Atomic(uint64_t) max_block_frames;
    _Atomic(uint64_t) min_block_frames;
    _Atomic(uint64_t) plugin_latency_frames;
    _Atomic(uint64_t) deadline_misses;
    _Atomic(uint64_t) min_slack_us;
    _Atomic(uint64_t) margin_histogram[16];
    _Atomic(uint64_t) shortfall; /* applied safety in high half, max deficit in low half */
    _Atomic(uint64_t) virtual_overloads;
    _Atomic(uint64_t) incident_write, incident_read, incident_drops;
    sz_ca_incident_t incidents[SZ_INCIDENT_CAPACITY];
    bool previous_fault;
    sz_ca_incident_t last_status; /* IOProc only */
    _Atomic(uint64_t) callbacks;
    _Atomic(uint64_t) late_callbacks;
    _Atomic(uint64_t) silent_frames;
    _Atomic(int64_t) min_margin_frames;
    _Atomic(uint32_t) world_event_flags;

    /* Volume keys <-> device volume mirror (`sz_ca_volume.c`).
     * `hw_vol_*`, `key_volume_*` are atomic so the high-priority CoreAudio listener queue can
     * forward volume keys to the physical output immediately without waiting for the 20 Hz UI
     * timer. `seen_applied_volume_seq` and `published_volume_*` remain Main thread only. */
    _Atomic(uint32_t) hw_vol_first;
    _Atomic(uint32_t) hw_vol_count;
    _Atomic(uint32_t) key_volume_seq;
    _Atomic(uint32_t) key_volume_applied_seq;
    _Atomic(uint32_t) key_volume_applied_bits;
    uint32_t seen_applied_volume_seq;
    uint32_t published_volume_bits;
    bool published_volume_settable;
    bool published_volume_valid;

    /* Mute key <-> device mute mirror (`sz_ca_volume.c`). */
    _Atomic(uint32_t) hw_mute_first;
    _Atomic(uint32_t) hw_mute_count;
    _Atomic(uint32_t) key_mute_seq;
    _Atomic(uint32_t) key_mute_applied_seq;
    _Atomic(uint32_t) key_mute_applied_val;
    uint32_t seen_applied_mute_seq;
    /* Owns `rt_mute_target` and hardware mute writes. Never taken on the Audio thread. */
    os_unfair_lock mute_lock;
    _Atomic(uint32_t) mute_inflight_val;
    uint32_t published_mute_val;
    bool published_mute_settable;
    bool published_mute_valid;

    /* Clickless RT mute ramp (`sz_ca_ring.h`, `sz_ca_volume.c`, `sz_ca_engine.c`).
     * `rt_mute_phase` is RT-thread-only (0 = muted, 1 = unity). */
    _Atomic(uint32_t) rt_mute_target;
    _Atomic(uint32_t) rt_mute_silent_blocks;
    float rt_mute_phase;
} sz_ca_session_t;

/* Internal Mach link helpers (`sz_mach_link.c`). */
int32_t sz_link_attach_block(sz_ca_session_t *s, uint32_t *out_owner_uid);
void sz_link_detach_block(sz_ca_session_t *s);

/* Internal CoreAudio device & listener helpers (`sz_ca_devices.c`). */
bool sz_ca_get_prop(AudioObjectID obj, AudioObjectPropertySelector sel,
                    AudioObjectPropertyScope scope, void *out, UInt32 size);
uint32_t sz_ca_count_stream_channels(AudioObjectID dev, AudioObjectPropertyScope scope,
                                     sz_chan_map_t *map_out, uint32_t map_cap);
void sz_ca_map_outputs(sz_ca_session_t *s);
AudioObjectID sz_ca_find_device_by_uid(const char *uid);
void sz_ca_install_listeners(sz_ca_session_t *s);
void sz_ca_remove_listeners(sz_ca_session_t *s);

/* Output hardware volume (`sz_ca_volume.c`), consumed by `crates/sz-coreaudio/src/device/volume/mod.rs`. */
typedef struct sz_ca_volume_probe {
    uint32_t transport;
    uint32_t main_settable;
    uint32_t stereo_settable;
    uint32_t mute_main_settable;
    uint32_t mute_stereo_settable;
} sz_ca_volume_probe_t;

void sz_ca_volume_probe(uint32_t device_id, sz_ca_volume_probe_t *out);
bool sz_ca_volume_get(uint32_t device_id, uint32_t first_element, uint32_t element_count,
                      float *out_scalar);
bool sz_ca_volume_set(uint32_t device_id, uint32_t first_element, uint32_t element_count,
                      float scalar);
void sz_ca_session_configure_volume(sz_ca_session_t *session, uint32_t first_element,
                                    uint32_t element_count);
void sz_ca_forward_key_volume_now(sz_ca_session_t *session);
bool sz_ca_session_take_key_volume(sz_ca_session_t *session, float *out_scalar);
bool sz_ca_session_take_applied_key_volume(sz_ca_session_t *session, float *out_scalar);
void sz_ca_session_publish_volume(sz_ca_session_t *session, bool settable, float scalar);
bool sz_ca_mute_get(uint32_t device_id, uint32_t first_element, uint32_t element_count,
                    bool *out_muted);
bool sz_ca_mute_set(uint32_t device_id, uint32_t first_element, uint32_t element_count,
                    bool muted);
void sz_ca_session_configure_mute(sz_ca_session_t *session, uint32_t first_element,
                                  uint32_t element_count);
void sz_ca_forward_key_mute_now(sz_ca_session_t *session);
/* Mirrored by `MuteSync` codes in `crates/sz-coreaudio/src/device/volume/mute.rs`. */
typedef enum {
    SZ_MUTE_NONE = 0,     /* no mute control, or it cannot be read */
    SZ_MUTE_WRITTEN = 1,  /* a Mute-key press reached the hardware */
    SZ_MUTE_MIRRORED = 2, /* hardware state read back */
    SZ_MUTE_SETTLING = 3, /* a recent write is still settling; `out_muted` untouched */
    SZ_MUTE_BUSY = 4,     /* the listener queue is mid-transition; `out_muted` is its target */
} sz_ca_mute_sync_t;
sz_ca_mute_sync_t sz_ca_session_sync_mute(sz_ca_session_t *session, uint32_t first_element,
                                          uint32_t element_count, bool settling, bool *out_muted);
void sz_ca_session_publish_mute(sz_ca_session_t *session, bool settable, bool muted);
bool sz_ca_session_apply_mute(sz_ca_session_t *session, uint32_t first_element,
                              uint32_t element_count, bool muted);

/* Public C ABI consumed by `crates/sz-coreaudio/src/lib.rs`. */
uint32_t sz_ca_list_devices(sz_ca_device_info_t *out_list, uint32_t max_count);
uint64_t sz_ca_device_list_generation(void);
uint64_t sz_ca_device_details_generation(void);
bool sz_ca_get_channel_name(uint32_t device_id, bool is_input, uint32_t one_based_channel,
                            char *out_buf, uint32_t cap);
/* The Mac's default input (microphone). */
bool sz_ca_default_input_uid(char *out_buf, uint32_t cap);
bool sz_ca_set_default_input(const char *uid);
/* Apple's Bluetooth ear-detection properties (sz_ca_ears.c). They are not in a public header. */
#define SZ_PROP_EAR_PRIMARY 'iesp'
#define SZ_PROP_EAR_SECONDARY 'iess'
int32_t sz_ca_probe_attach(uint32_t *out_owner_uid);
int32_t sz_ca_session_start(const char *device_uid,
                            uint32_t requested_buffer_frames, bool protect_clients,
                            const uint16_t *hw_in_left_channels,
                            uint32_t hw_in_count,
                            sz_rt_process_fn_t rt_callback,
                            void *rt_ctx,
                            sz_ca_session_t **out_session);
void sz_ca_session_protect_clients(sz_ca_session_t *s, bool enabled);
void sz_ca_session_stop(sz_ca_session_t *session);
bool sz_ca_session_claim_system_output(sz_ca_session_t *session, const uint32_t *saved);
void sz_ca_session_restore_system_output(sz_ca_session_t *session);
void sz_ca_session_disarm_restore(sz_ca_session_t *session, uint32_t *saved);
bool sz_ca_is_default_output_sound_zero(void);
bool sz_ca_is_virtual_device_visible(void);
void sz_ca_session_set_requested_safety(sz_ca_session_t *session, uint32_t safety_frames);
void sz_ca_session_set_plugin_latency(sz_ca_session_t *session, uint32_t plugin_latency_frames);
uint32_t sz_ca_session_take_shortfall(sz_ca_session_t *s);
uint32_t sz_ca_session_take_world_events(sz_ca_session_t *session);
void sz_ca_session_snapshot_telemetry(const sz_ca_session_t *session, sz_ca_telemetry_t *out);
uint32_t sz_ca_session_incidents(sz_ca_session_t *s, sz_ca_incident_t *out, uint32_t capacity,
                                 bool consume, uint64_t *drops);
void sz_ca_install_stop_signals(void);
bool sz_ca_stop_requested(void);

/* Microphones on another device than the playing one (`sz_ca_mic.c`, Main thread). */
typedef struct sz_ca_mic_status {
    double rate;
    uint64_t callbacks, misses;
    uint32_t latency_us;
} sz_ca_mic_status_t;
int32_t sz_ca_mic_start(const char *device_uid, uint16_t left, sz_ca_mic_t **out_mic);
void sz_ca_mic_stop(sz_ca_mic_t *mic);
void sz_ca_mic_status(const sz_ca_mic_t *mic, sz_ca_mic_status_t *out);
void sz_ca_session_set_mic(sz_ca_session_t *session, uint32_t index, sz_ca_mic_t *mic);
void sz_ca_session_set_input_active(sz_ca_session_t *session, bool active);
/* True while any app records from the Sound Zero input device. */
bool sz_ca_input_device_in_use(void);

/* Per-app levels and gains (`sz_ca_clients.c`, Main thread). */
typedef struct sz_ca_client {
    uint32_t slot;
    uint32_t generation;
    int32_t pid;
    float peak_left;
    float peak_right;
    uint32_t gain_generation; /* what the app last wrote, read back so a fresh block is rewritten */
    float gain;
} sz_ca_client_t;

typedef struct sz_ca_app_identity {
    char bundle_id[256];
    char name[128];
    char bundle_path[1024];
} sz_ca_app_identity_t;

/* Calls `changed` on a CoreAudio thread whenever a process starts or stops using audio. Main thread;
 * one process-wide callback, never removed. */
void sz_ca_watch_audio_processes(void (*changed)(void));

/* Connected clients with their peaks since the previous call (peaks reset on read). */
uint32_t sz_ca_session_take_clients(sz_ca_session_t *session, sz_ca_client_t *out, uint32_t max, bool peaks);
/* Gain for the client in `slot`; ignored by the driver once that slot's generation moves on. */
void sz_ca_session_set_client_gain(sz_ca_session_t *session, uint32_t slot, uint32_t generation,
                                   float gain);
bool sz_ca_app_identity(int32_t pid, sz_ca_app_identity_t *out);
/* The installed app with `bundle_id` (Launch Services), for a favourite that has not played yet. */
bool sz_ca_app_identity_for_bundle_id(const char *bundle_id, sz_ca_app_identity_t *out);

#endif /* SOUND_ZERO_CA_BRIDGE_H */
