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
    SZ_CHANGE_RATE = 0,
    SZ_CHANGE_SAFETY = 1,
};

typedef struct sz_clock_state {
    uint64_t free_anchor_host;
    uint64_t free_zero_count;
    uint64_t seed;
    uint32_t last_epoch;
    bool was_slaved;
} sz_clock_state_t;

typedef struct sz_zero_timestamp {
    double sample_time;
    uint64_t host_time;
    uint64_t seed;
    bool slaved;
} sz_zero_timestamp_t;

/* Pure, testable driver clock & ring functions (`driver_clock.c`). */
uint32_t sz_zero_period_for_rate(double rate);
uint32_t sz_clamp_safety_frames(uint32_t requested);
bool sz_app_is_alive(const sz_shared_block_t *block,
                     uint64_t now_ticks,
                     uint64_t attach_ticks,
                     double ticks_per_sec);
sz_zero_timestamp_t sz_clock_compute_zero_timestamp(const sz_shared_block_t *block,
                                                    sz_clock_state_t *clock_state,
                                                    uint64_t now_ticks,
                                                    double rate,
                                                    uint32_t period,
                                                    double ticks_per_sec);
void sz_ring_write_mix(sz_shared_block_t *block,
                       int64_t start_sample,
                       const float *interleaved_stereo,
                       uint32_t frames);

/* Bit-casting helpers for atomic double storage. */
double sz_u64_to_f64(uint64_t bits);
uint64_t sz_f64_to_u64(double val);

#ifdef __APPLE__
/* Shared driver globals defined in `driver_plugin.c`, used by `driver_security.c`. */
extern os_log_t g_log;
extern AudioServerPlugInHostRef g_host;
extern pthread_mutex_t g_mutex;
extern double g_ticks_per_sec;
extern _Atomic(sz_shared_block_t *) g_block;
extern _Atomic(double) g_rate;
extern _Atomic(uint32_t) g_safety;
extern _Atomic(bool) g_hidden;
extern _Atomic(uint32_t) g_zero_period;
extern uint64_t g_io_count;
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
#endif

#endif /* SOUND_ZERO_DRIVER_INTERNAL_H */
