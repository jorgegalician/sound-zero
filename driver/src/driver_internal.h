/*
 * Sound Zero — Internal C11 HAL Driver declarations.
 * Threading:
 *   - IO thread: `sz_clock_compute_zero_timestamp`, `sz_ring_write_mix` (lock-free, no alloc).
 *   - Attach / Watch threads: `sz_attach_thread`, `sz_watch_thread`.
 *   - HAL property threads: guarded by `g_mutex` or atomics.
 */

#ifndef SOUND_ZERO_DRIVER_INTERNAL_H
#define SOUND_ZERO_DRIVER_INTERNAL_H

#include "sz_shared_layout.h"

#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>

#ifdef __APPLE__
#include <CoreAudio/AudioServerPlugIn.h>
#include <dispatch/dispatch.h>
#include <os/log.h>
#include <pthread.h>
#endif

enum {
    SZ_OBJ_PLUGIN = 1,
    SZ_OBJ_DEVICE = 2,
    SZ_OBJ_STREAM = 3,
    SZ_OBJ_VOLUME = 4,
    SZ_OBJ_MUTE = 5,
    SZ_OBJ_INPUT_DEVICE = 6, /* the hardware inputs for other apps to record (D56) */
    SZ_OBJ_INPUT_STREAM = 7,
    SZ_INPUT_SAFETY_FRAMES = 128, /* the app writes each block before its time; this absorbs a late one */
    SZ_CHANGE_RATE = 0,
    SZ_CHANGE_SAFETY = 1,
};

typedef struct sz_clock_state {
    uint64_t free_anchor_host;
    uint64_t free_zero_count;
    uint64_t seed;
    uint32_t last_epoch;
    bool was_slaved;
    bool scaled; /* runs at its own rate, in step with the hardware's (D58) */
    double last_sample, anchor_sample, anchor_tpf;
    uint64_t last_host, anchor_host, retries, resets;
} sz_clock_state_t;

typedef struct sz_zero_timestamp {
    double sample_time;
    uint64_t host_time;
    uint64_t seed;
    bool slaved;
} sz_zero_timestamp_t;

typedef struct sz_block_slot {
    _Atomic(sz_shared_block_t *) ptr;
    _Atomic(uint32_t) refs;
} sz_block_slot_t;

typedef struct sz_block_table {
    sz_block_slot_t slots[2];
    _Atomic(uint32_t) active;
} sz_block_table_t;

sz_shared_block_t *sz_block_acquire(sz_block_table_t *tbl, uint32_t *out_slot);
void sz_block_release(sz_block_table_t *tbl, uint32_t slot);
sz_shared_block_t *sz_block_swap_begin(sz_block_table_t *tbl, sz_shared_block_t *fresh, uint32_t *out_old_slot);
bool sz_block_slot_drained(const sz_block_table_t *tbl, uint32_t slot);

/* Pure, testable driver clock & ring functions (`driver_clock.c`). */
uint32_t sz_zero_period_for_rate(double rate);
uint32_t sz_clamp_safety_frames(uint32_t requested);
bool sz_app_is_alive(const sz_shared_block_t *block, uint64_t now_ticks, uint64_t attach_ticks, double ticks_per_sec);
sz_zero_timestamp_t sz_clock_compute_zero_timestamp(const sz_shared_block_t *block, sz_clock_state_t *clock_state,
                                                    uint64_t now_ticks, double rate, uint32_t period,
                                                    double ticks_per_sec);
void sz_clock_reanchor(sz_clock_state_t *clock_state, uint64_t now_ticks);
void sz_ring_write_mix(sz_shared_block_t *block, int64_t start_sample, const float *interleaved_stereo, uint32_t frames);
/* Fills `out` (SZ_INPUT_CHANNELS interleaved) with silence wherever the app has no valid audio. */
void sz_ring_read_input(const sz_shared_block_t *block, int64_t start_sample, float *out, uint32_t frames);

/* Per-app gain & peaks for one HAL client's interleaved stereo buffer (IO thread, lock-free).
 * The gain (clamped to 0..1, so a client is never amplified) applies only while the app set it
 * for this `generation`; otherwise the client waits muted. Peaks are the client's own level,
 * before the gain (D18). */
void sz_client_apply(sz_client_slot_t *slot, uint32_t generation, float *interleaved_stereo,
                     uint32_t frames, bool protect);

/* Volume control: scalar 0..1 <-> dB on a square-root taper over -64..0 dB. Never applied to audio. */
#define SZ_VOLUME_MIN_DB (-64.0f)
float sz_volume_sanitize(float v);
float sz_volume_from_bits(uint32_t bits);
uint32_t sz_volume_to_bits(float v);
float sz_volume_scalar_to_db(float v);
float sz_volume_db_to_scalar(float db);

/* Bit-casting helpers for atomic double storage. */
double sz_u64_to_f64(uint64_t bits);
uint64_t sz_f64_to_u64(double val);

#ifdef __APPLE__
/* Shared driver globals defined in `driver_plugin.c`, used by `driver_security.c`. */
extern os_log_t g_log;
extern AudioServerPlugInHostRef g_host;
extern pthread_mutex_t g_mutex;
extern double g_ticks_per_sec;
extern sz_block_table_t g_blocks;
extern _Atomic(double) g_rate;
extern _Atomic(uint32_t) g_safety;
extern _Atomic(bool) g_safety_pending;
extern _Atomic(uint32_t) g_latency;
extern _Atomic(bool) g_hidden, g_input_hidden;
extern _Atomic(double) g_input_rate; /* set in its own configuration change */
double sz_wanted_input_rate(void);
extern _Atomic(bool) g_input_rate_pending;
extern _Atomic(uint64_t) g_input_io_count;
extern _Atomic(uint32_t) g_zero_period;
extern _Atomic(uint64_t) g_io_count;
extern dispatch_semaphore_t g_watch_wake;

extern const Float64 kSzRates[];
extern const UInt32 kSzRateCount;

typedef struct sz_prop_out {
    UInt32 capacity;
    void *data;
    UInt32 *size;
} sz_prop_out_t;

OSStatus sz_get_property(AudioObjectID obj,
                         const AudioObjectPropertyAddress *a,
                         UInt32 qual_size,
                         const void *qual,
                         sz_prop_out_t out);
void sz_load_app_requirement(void);
void sz_update_visibility(void);
void *sz_attach_thread(void *arg);
void *sz_watch_thread(void *arg);

/* Volume & mute control objects (`driver_volume.c`). */
extern _Atomic(uint32_t) g_volume_bits;
extern _Atomic(bool) g_volume_settable;
extern _Atomic(uint32_t) g_app_volume_seq;
extern _Atomic(uint32_t) g_mute_value;
extern _Atomic(bool) g_mute_settable;
extern _Atomic(uint32_t) g_app_mute_seq;
OSStatus sz_volume_set_prop(const AudioObjectPropertyAddress *a, UInt32 size, const void *data);
OSStatus sz_mute_set_prop(const AudioObjectPropertyAddress *a, UInt32 size, const void *data);
void sz_volume_poll_app(const sz_shared_block_t *blk);

/* Per-app client table (`driver_clients.c`). */
OSStatus sz_clients_add(AudioObjectID dev, const AudioServerPlugInClientInfo *ci);
OSStatus sz_clients_remove(AudioObjectID dev, const AudioServerPlugInClientInfo *ci);
void sz_clients_publish_all(sz_shared_block_t *blk);
void sz_clients_process_output(UInt32 client_id, float *interleaved_stereo, UInt32 frames);
#endif

#endif /* SOUND_ZERO_DRIVER_INTERNAL_H */
