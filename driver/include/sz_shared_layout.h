/*
 * Sound Zero — Shared Memory ABI Layout (C11)
 * Must match `crates/sz-protocol/src/lib.rs` byte-for-byte.
 * Verified on every gate run by `tools/verify/check_c_abi.c` + `clang`.
 */

#ifndef SOUND_ZERO_SHARED_LAYOUT_H
#define SOUND_ZERO_SHARED_LAYOUT_H

#include <stdalign.h>
#include <stddef.h>
#include <stdint.h>

#define SZ_SHARED_MAGIC 0x4F525A53u /* "SZRO" little-endian */
#define SZ_PROTOCOL_VERSION 1u

#define SZ_MIN_SAMPLE_RATE_HZ 8000u
#define SZ_MAX_SAMPLE_RATE_HZ 192000u
#define SZ_MIN_BUFFER_FRAMES 16u
#define SZ_MAX_BUFFER_FRAMES 4096u
#define SZ_MAX_SAFETY_OFFSET_FRAMES 2048u
#define SZ_DEFAULT_RING_CAPACITY_FRAMES 16384u

#define SZ_HEARTBEAT_TIMEOUT_MS 1500ull
#define SZ_MAX_SILENCE_RECOVERY_MS 2000ull

#define SZ_FLAG_APP_ATTACHED (1u << 0)
#define SZ_FLAG_DEVICE_VISIBLE (1u << 1)
#define SZ_FLAG_CLEAN_DETACH (1u << 2)

typedef struct sz_clock_model {
    uint64_t host_time_ns;
    uint64_t sample_time;
    uint64_t rate_scalar_q32;
    uint64_t generation;
} sz_clock_model_t;

typedef struct sz_shared_control {
    uint32_t magic;
    uint32_t version;
    uint32_t sample_rate_hz;
    uint32_t buffer_frames;
    uint32_t safety_offset_frames;
    uint32_t ring_capacity_frames;
    uint32_t flags;
    uint32_t reserved;
    uint64_t app_heartbeat_ms;
    uint64_t write_sample_pos;
    uint64_t read_sample_pos;
    uint64_t driver_xruns;
    sz_clock_model_t clock;
} sz_shared_control_t;

_Static_assert(sizeof(sz_clock_model_t) == 32, "sz_clock_model_t size mismatch with Rust");
_Static_assert(alignof(sz_clock_model_t) == 8, "sz_clock_model_t align mismatch with Rust");
_Static_assert(sizeof(sz_shared_control_t) == 96, "sz_shared_control_t size mismatch with Rust");
_Static_assert(alignof(sz_shared_control_t) == 8, "sz_shared_control_t align mismatch with Rust");
_Static_assert(offsetof(sz_shared_control_t, clock) == 64, "clock offset mismatch with Rust");

#endif /* SOUND_ZERO_SHARED_LAYOUT_H */
