/*
 * Sound Zero — Shared Memory ABI & Mach IPC Protocol (C11)
 * Must match `crates/sz-protocol/src/shm/mod.rs` byte-for-byte.
 * Verified on every gate run by `tools/verify/gate/check_c_abi.c` + `clang -Werror`.
 */

#ifndef SOUND_ZERO_SHARED_LAYOUT_H
#define SOUND_ZERO_SHARED_LAYOUT_H

#include <stdalign.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __APPLE__
#include <mach/mach.h>
#endif

#define SZ_SERVICE_NAME "com.soundzero.driver"
#define SZ_DEVICE_UID "com.soundzero.device"
#define SZ_DEVICE_MODEL_UID "com.soundzero.device.model"
#define SZ_DEVICE_NAME "Sound Zero"
#define SZ_INPUT_DEVICE_UID "com.soundzero.input" /* what other apps record from (D56) */
#define SZ_DRIVER_BUNDLE_ID "com.soundzero.driver"

#define SZ_SHARED_MAGIC 0x4F525A53u /* "SZRO" little-endian */
#define SZ_PROTOCOL_VERSION 5u

#define SZ_RING_FRAMES 32768u /* 1 << 15 (~682 ms at 48 kHz) */
#define SZ_CHANNELS 2u
#define SZ_INPUT_RING_FRAMES 16384u
#define SZ_INPUT_CHANNELS 16u
#define SZ_MAX_CLIENTS 128u /* HAL clients (app audio connections) with per-app level and gain */

#define SZ_MIN_SAMPLE_RATE_HZ 8000u
#define SZ_MAX_SAMPLE_RATE_HZ 192000u
#define SZ_MIN_BUFFER_FRAMES 16u
#define SZ_MAX_BUFFER_FRAMES 4096u
#define SZ_MIN_SAFETY_OFFSET_FRAMES 16u
#define SZ_MAX_SAFETY_OFFSET_FRAMES 8192u
#define SZ_DEFAULT_SAFETY_OFFSET_FRAMES 96u

#define SZ_HEARTBEAT_TIMEOUT_MS 1200ull
#define SZ_MAX_SILENCE_RECOVERY_MS 2000ull
#define SZ_ATTACH_GRACE_MS 1000ull

/* Written once by the app before the Mach attach. */
typedef struct sz_shared_header {
    uint32_t magic;
    uint32_t version;
    uint32_t ring_frames;
    uint32_t channels;
    uint8_t _pad[112];
} sz_shared_header_t;

/* App-written: seqlock clock model and heartbeats. */
typedef struct sz_app_state {
    uint32_t anchor_seq; /* odd while app is updating anchor fields */
    uint32_t epoch;
    uint64_t anchor_sample_bits; /* IEEE-754 double bit pattern */
    uint64_t anchor_host_ticks;
    uint64_t ticks_per_frame_bits; /* IEEE-754 double bit pattern */
    uint64_t clock_heartbeat_ticks;
    uint64_t app_pulse_ticks; /* updated by independent pulse thread */
    uint32_t requested_safety_frames;
    uint32_t clean_detach; /* 1 when app is cleanly quitting */
    /* Output device volume mirrored into the driver's volume control (what the keys move).
     * `volume_seq` is bumped after `volume_scalar_bits` (f32 bits, 0..1) changes. */
    uint32_t volume_seq;
    uint32_t volume_scalar_bits;
    uint32_t volume_settable; /* 1 when the output device has its own volume */
    uint32_t reported_latency_frames; /* hardware device + safety + plugin latency from app */
    uint64_t hardware_sample_rate_bits; /* IEEE-754 double bit pattern of active hardware rate */
    uint32_t protect_clients;
    /* Output device mute mirrored into the driver's mute control (Mute key, Control Center).
     * `mute_seq` is bumped after `mute_value` (0 or 1) or `mute_settable` (0 or 1) changes. */
    uint32_t mute_seq;
    uint32_t mute_value;
    uint32_t mute_settable;
    /* `input_ring` holds samples [input_valid_start, input_write_end) on the output timeline. */
    int64_t input_write_end;
    int64_t input_valid_start;
    uint32_t input_active; /* 1 while the app captures hardware inputs: shows the input device */
    uint32_t input_sample_rate; /* Hz; may differ from the hardware's (D58) */
    uint8_t _pad[8];
} sz_app_state_t;

/* Driver-written. */
typedef struct sz_driver_state {
    int64_t write_end; /* first unwritten monotonic sample index */
    uint64_t sample_rate_bits; /* IEEE-754 double bit pattern */
    uint64_t cycles_written;
    uint64_t driver_pulse_ticks;
    uint32_t io_running;
    uint32_t driver_attached;
    uint32_t last_cycle_frames;
    uint32_t applied_safety_frames;
    /* Volume set by HAL clients (volume keys, Control Center); `volume_seq` bumped after. */
    uint32_t volume_seq;
    uint32_t volume_scalar_bits;
    int64_t valid_start;
    uint64_t ring_epoch;
    uint64_t clock_retries;
    uint64_t clock_resets;
    /* Mute set by HAL clients (Mute key, Control Center); `mute_seq` bumped after. */
    uint32_t mute_seq;
    uint32_t mute_value;
    uint8_t _pad[32];
} sz_driver_state_t;

/* One HAL client: an app's audio connection to the Sound Zero device (32 bytes).
 * Driver-written: `client_id` (0 = free), `pid`, `generation` (bumped on every assign/free) and
 * the per-side peaks of the client's own signal, before its gain (raised by the IO thread,
 * swapped to 0 by the app when it reads them).
 * App-written: `gain_bits` (f32, clamped to 0..1 by the driver) and the `gain_generation` it was
 * set for. The driver applies the gain only while `gain_generation == generation`, so a gain
 * never outlives the client it was meant for. */
typedef struct sz_client_slot {
    uint32_t client_id;
    int32_t pid;
    uint32_t generation;
    uint32_t peak_left_bits;
    uint32_t peak_right_bits;
    uint32_t gain_generation;
    uint32_t gain_bits;
    uint32_t current_gain_bits;
} sz_client_slot_t;

/* Full shared memory block mapped by both `SoundZero.driver` and `Sound Zero`. */
typedef struct sz_shared_block {
    sz_shared_header_t header;
    sz_app_state_t app;
    sz_driver_state_t driver;
    float ring[SZ_RING_FRAMES * SZ_CHANNELS];
    sz_client_slot_t clients[SZ_MAX_CLIENTS];
    float input_ring[SZ_INPUT_RING_FRAMES * SZ_INPUT_CHANNELS]; /* app-written, interleaved */
} sz_shared_block_t;

_Static_assert(sizeof(sz_shared_header_t) == 128, "sz_shared_header_t size mismatch");
_Static_assert(sizeof(sz_app_state_t) == 128, "sz_app_state_t size mismatch");
_Static_assert(sizeof(sz_driver_state_t) == 128, "sz_driver_state_t size mismatch");
_Static_assert(offsetof(sz_shared_block_t, app) == 128, "app offset mismatch");
_Static_assert(offsetof(sz_shared_block_t, driver) == 256, "driver offset mismatch");
_Static_assert(offsetof(sz_shared_block_t, ring) == 384, "ring offset mismatch");
_Static_assert(sizeof(sz_client_slot_t) == 32, "sz_client_slot_t size mismatch");
_Static_assert(offsetof(sz_shared_block_t, clients) == 384 + (SZ_RING_FRAMES * SZ_CHANNELS * sizeof(float)),
               "clients offset mismatch");
_Static_assert(sizeof(sz_shared_block_t) ==
                   384 + (SZ_RING_FRAMES * SZ_CHANNELS * sizeof(float)) + SZ_MAX_CLIENTS * 32 +
                       SZ_INPUT_RING_FRAMES * SZ_INPUT_CHANNELS * sizeof(float),
               "sz_shared_block_t total size mismatch");

typedef enum sz_attach_status {
    SZ_ATTACH_OK = 0,
    SZ_ATTACH_REFUSED = 1,
    SZ_ATTACH_BUSY = 2,
    SZ_ATTACH_BAD_VERSION = 3,
    SZ_ATTACH_BAD_MESSAGE = 4,
} sz_attach_status_t;

#ifdef __APPLE__
typedef struct sz_attach_msg {
    mach_msg_header_t header;
    mach_msg_body_t body;
    mach_msg_port_descriptor_t memory;
    uint32_t magic;
    uint32_t size;
    uint32_t app_version;
} sz_attach_msg_t;

typedef struct sz_attach_receive {
    sz_attach_msg_t msg;
    mach_msg_audit_trailer_t trailer;
} sz_attach_receive_t;

typedef struct sz_attach_reply {
    mach_msg_header_t header;
    uint32_t magic;
    uint32_t status;
    uint32_t driver_version;
    uint32_t owner_uid;
} sz_attach_reply_t;

typedef struct sz_attach_reply_receive {
    sz_attach_reply_t msg;
    mach_msg_trailer_t trailer;
} sz_attach_reply_receive_t;
#endif

#endif /* SOUND_ZERO_SHARED_LAYOUT_H */
