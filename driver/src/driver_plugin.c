/*
 * Sound Zero — CoreAudio AudioServerPlugIn entry points, IO callbacks, and factory.
 * Thread: HAL lifecycle & IO threads (`GetZeroTimeStamp`, `DoIOOperation` are lock-free).
 */

#include "driver_internal.h"

#include <CoreFoundation/CoreFoundation.h>
#include <mach/mach_time.h>
#include <math.h>
#include <stdatomic.h>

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

static _Atomic(uint32_t) g_ref_count = 1;
static double g_pending_rate = 0.0;
/* One clock per device, each owned by that device's IO thread (sz_get_zero_ts). */
static sz_clock_state_t g_clock_state = {.seed = 1}, g_input_clock = {.seed = 1, .scaled = true};
static _Atomic(uint64_t) g_clock_reanchor = 0, g_input_reanchor = 0; /* HAL threads -> IO thread */

static HRESULT sz_query_interface(void *driver, REFIID uuid, LPVOID *out) {
    CFUUIDRef req = CFUUIDCreateFromUUIDBytes(NULL, uuid);
    HRESULT res = E_NOINTERFACE;
    if (CFEqual(req, IUnknownUUID) || CFEqual(req, kAudioServerPlugInDriverInterfaceUUID)) {
        atomic_fetch_add(&g_ref_count, 1);
        *out = driver;
        res = S_OK;
    }
    CFRelease(req);
    return res;
}
static ULONG sz_add_ref(void *d) { (void)d; return atomic_fetch_add(&g_ref_count, 1) + 1; }
static ULONG sz_release(void *d) { (void)d; return atomic_fetch_sub(&g_ref_count, 1) - 1; }

static OSStatus sz_initialize(AudioServerPlugInDriverRef d, AudioServerPlugInHostRef host) {
    (void)d;
    g_log = os_log_create(SZ_DRIVER_BUNDLE_ID, "driver");
    g_watch_wake = dispatch_semaphore_create(0);
    g_host = host;
    sz_load_app_requirement();
    mach_timebase_info_data_t tb = {0};
    mach_timebase_info(&tb);
    g_ticks_per_sec = 1e9 * (double)tb.denom / (double)tb.numer;

    pthread_t t = 0;
    pthread_attr_t attr;
    pthread_attr_init(&attr);
    pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
    pthread_create(&t, &attr, sz_attach_thread, NULL);
    pthread_create(&t, &attr, sz_watch_thread, NULL);
    pthread_attr_destroy(&attr);
    return kAudioHardwareNoError;
}

static OSStatus sz_create_device(AudioServerPlugInDriverRef d, CFDictionaryRef desc,
                                 const AudioServerPlugInClientInfo *ci, AudioObjectID *out) {
    (void)d; (void)desc; (void)ci; (void)out;
    return kAudioHardwareUnsupportedOperationError;
}
static OSStatus sz_destroy_device(AudioServerPlugInDriverRef d, AudioObjectID dev) {
    (void)d; (void)dev;
    return kAudioHardwareUnsupportedOperationError;
}
static OSStatus sz_add_client(AudioServerPlugInDriverRef d, AudioObjectID dev,
                              const AudioServerPlugInClientInfo *ci) {
    (void)d;
    if (dev == SZ_OBJ_INPUT_DEVICE) return kAudioHardwareNoError; /* recording has no level or gain */
    return sz_clients_add(dev, ci);
}
static OSStatus sz_remove_client(AudioServerPlugInDriverRef d, AudioObjectID dev,
                                 const AudioServerPlugInClientInfo *ci) {
    (void)d;
    if (dev == SZ_OBJ_INPUT_DEVICE) return kAudioHardwareNoError;
    return sz_clients_remove(dev, ci);
}

static OSStatus sz_perform_config_change(AudioServerPlugInDriverRef d, AudioObjectID dev,
                                         UInt64 action, void *ctx) {
    (void)d; (void)ctx;
    if (dev == SZ_OBJ_INPUT_DEVICE) {
        atomic_store(&g_input_rate, sz_wanted_input_rate());
        atomic_store(&g_input_reanchor, mach_absolute_time());
        atomic_store(&g_input_rate_pending, false);
        return kAudioHardwareNoError;
    }
    if (dev != SZ_OBJ_DEVICE) return kAudioHardwareBadObjectError;
    uint32_t slot = 0;
    sz_shared_block_t *blk = sz_block_acquire(&g_blocks, &slot);
    if (blk) {
        const uint32_t want = atomic_load_explicit(
            (const _Atomic uint32_t *)&blk->app.requested_safety_frames, memory_order_acquire);
        if (want >= SZ_MIN_SAFETY_OFFSET_FRAMES && want <= SZ_MAX_SAFETY_OFFSET_FRAMES) {
            atomic_store(&g_safety, want);
        }
        atomic_store_explicit((_Atomic uint32_t *)&blk->driver.applied_safety_frames,
                              atomic_load(&g_safety), memory_order_release);
        sz_block_release(&g_blocks, slot);
    }
    if (action == SZ_CHANGE_SAFETY) { atomic_store(&g_safety_pending, false); return noErr; }
    pthread_mutex_lock(&g_mutex);
    if (g_pending_rate > 0.0) atomic_store(&g_rate, g_pending_rate);
    g_pending_rate = 0.0;
    const double r = atomic_load(&g_rate);
    atomic_store(&g_zero_period, sz_zero_period_for_rate(r));
    atomic_store(&g_clock_reanchor, mach_absolute_time());
    pthread_mutex_unlock(&g_mutex);
    blk = sz_block_acquire(&g_blocks, &slot);
    if (blk) {
        atomic_store_explicit((_Atomic uint64_t *)&blk->driver.sample_rate_bits,
                              sz_f64_to_u64(r), memory_order_release);
        sz_block_release(&g_blocks, slot);
    }
    return kAudioHardwareNoError;
}

static OSStatus sz_abort_config_change(AudioServerPlugInDriverRef d, AudioObjectID dev,
                                       UInt64 action, void *ctx) {
    (void)d; (void)ctx;
    if (dev == SZ_OBJ_INPUT_DEVICE) { atomic_store(&g_input_rate_pending, false); return noErr; }
    if (action == SZ_CHANGE_SAFETY) { atomic_store(&g_safety_pending, false); return noErr; }
    pthread_mutex_lock(&g_mutex);
    g_pending_rate = 0.0;
    pthread_mutex_unlock(&g_mutex);
    return kAudioHardwareNoError;
}

static Boolean sz_has_property(AudioServerPlugInDriverRef d, AudioObjectID obj, pid_t pid,
                               const AudioObjectPropertyAddress *a) {
    (void)d; (void)pid;
    UInt32 sz = 0;
    const OSStatus st = sz_get_property(obj, a, 0, NULL, (sz_prop_out_t){0, NULL, &sz});
    return st != kAudioHardwareUnknownPropertyError && st != kAudioHardwareBadObjectError;
}
static OSStatus sz_is_settable(AudioServerPlugInDriverRef d, AudioObjectID obj, pid_t pid,
                               const AudioObjectPropertyAddress *a, Boolean *settable) {
    (void)d; (void)pid;
    UInt32 sz = 0;
    const OSStatus st = sz_get_property(obj, a, 0, NULL, (sz_prop_out_t){0, NULL, &sz});
    if (st == kAudioHardwareUnknownPropertyError || st == kAudioHardwareBadObjectError) return st;
    if (obj == SZ_OBJ_VOLUME) {
        *settable = atomic_load(&g_volume_settable) &&
                    (a->mSelector == kAudioLevelControlPropertyScalarValue ||
                     a->mSelector == kAudioLevelControlPropertyDecibelValue);
        return kAudioHardwareNoError;
    }
    if (obj == SZ_OBJ_MUTE) {
        *settable = atomic_load(&g_mute_settable) &&
                    a->mSelector == kAudioBooleanControlPropertyValue;
        return kAudioHardwareNoError;
    }
    *settable = (obj == SZ_OBJ_DEVICE || obj == SZ_OBJ_STREAM) &&
                (a->mSelector == kAudioDevicePropertyNominalSampleRate ||
                 a->mSelector == kAudioStreamPropertyVirtualFormat ||
                 a->mSelector == kAudioStreamPropertyPhysicalFormat);
    return kAudioHardwareNoError;
}
static OSStatus sz_get_prop_size(AudioServerPlugInDriverRef d, AudioObjectID obj, pid_t pid,
                                 const AudioObjectPropertyAddress *a, UInt32 qs, const void *q,
                                 UInt32 *sz) {
    (void)d; (void)pid;
    return sz_get_property(obj, a, qs, q, (sz_prop_out_t){0, NULL, sz});
}
static OSStatus sz_get_prop(AudioServerPlugInDriverRef d, AudioObjectID obj, pid_t pid,
                            const AudioObjectPropertyAddress *a, UInt32 qs, const void *q,
                            UInt32 cap, UInt32 *sz, void *data) {
    (void)d; (void)pid;
    return sz_get_property(obj, a, qs, q, (sz_prop_out_t){cap, data, sz});
}
static OSStatus sz_set_prop(AudioServerPlugInDriverRef d, AudioObjectID obj, pid_t pid,
                            const AudioObjectPropertyAddress *a, UInt32 qs, const void *q,
                            UInt32 sz, const void *data) {
    (void)d; (void)pid; (void)qs; (void)q;
    if (!data) return kAudioHardwareIllegalOperationError;
    if (obj == SZ_OBJ_VOLUME) return sz_volume_set_prop(a, sz, data);
    if (obj == SZ_OBJ_MUTE) return sz_mute_set_prop(a, sz, data);
    Float64 want = 0.0;
    if (obj == SZ_OBJ_DEVICE && a->mSelector == kAudioDevicePropertyNominalSampleRate) {
        if (sz != sizeof(Float64)) return kAudioHardwareBadPropertySizeError;
        want = *(const Float64 *)data;
    } else if (obj == SZ_OBJ_STREAM && (a->mSelector == kAudioStreamPropertyVirtualFormat ||
                                        a->mSelector == kAudioStreamPropertyPhysicalFormat)) {
        if (sz != sizeof(AudioStreamBasicDescription)) return kAudioHardwareBadPropertySizeError;
        const AudioStreamBasicDescription *f = (const AudioStreamBasicDescription *)data;
        if (f->mFormatID != kAudioFormatLinearPCM || f->mChannelsPerFrame != SZ_CHANNELS ||
            f->mBitsPerChannel != 32 || !(f->mFormatFlags & kAudioFormatFlagIsFloat) ||
            (f->mFormatFlags & (kAudioFormatFlagIsNonInterleaved | kAudioFormatFlagIsBigEndian))) {
            return kAudioDeviceUnsupportedFormatError;
        }
        want = f->mSampleRate;
    } else {
        return kAudioHardwareUnknownPropertyError;
    }
    bool supported = false;
    for (UInt32 i = 0; i < kSzRateCount; ++i) {
        if (kSzRates[i] == want) supported = true;
    }
    if (!supported) return kAudioDeviceUnsupportedFormatError;
    uint32_t slot = 0;
    sz_shared_block_t *blk = sz_block_acquire(&g_blocks, &slot);
    if (blk) {
        const double hw_r = sz_u64_to_f64(atomic_load_explicit(
            (const _Atomic uint64_t *)&blk->app.hardware_sample_rate_bits, memory_order_acquire));
        sz_block_release(&g_blocks, slot);
        if (hw_r >= (double)SZ_MIN_SAMPLE_RATE_HZ && hw_r <= (double)SZ_MAX_SAMPLE_RATE_HZ &&
            want != hw_r) {
            return kAudioDeviceUnsupportedFormatError;
        }
    }
    pthread_mutex_lock(&g_mutex);
    g_pending_rate = want;
    const bool changed = (want != atomic_load(&g_rate));
    pthread_mutex_unlock(&g_mutex);
    if (changed && g_host) {
        g_host->RequestDeviceConfigurationChange(g_host, SZ_OBJ_DEVICE, SZ_CHANGE_RATE, NULL);
    }
    return kAudioHardwareNoError;
}

static OSStatus sz_start_io(AudioServerPlugInDriverRef d, AudioObjectID dev, UInt32 cid) {
    (void)d; (void)cid;
    if (dev == SZ_OBJ_INPUT_DEVICE) {
        if (atomic_fetch_add(&g_input_io_count, 1) == 0) atomic_store(&g_input_reanchor, mach_absolute_time());
        return kAudioHardwareNoError;
    }
    if (dev != SZ_OBJ_DEVICE) return kAudioHardwareBadObjectError;
    pthread_mutex_lock(&g_mutex);
    const bool first = (atomic_fetch_add_explicit(&g_io_count, 1, memory_order_release) == 0);
    if (first) atomic_store(&g_clock_reanchor, mach_absolute_time());
    pthread_mutex_unlock(&g_mutex);
    if (first) {
        uint32_t slot = 0;
        sz_shared_block_t *blk = sz_block_acquire(&g_blocks, &slot);
        if (blk) {
            atomic_store_explicit((_Atomic uint32_t *)&blk->driver.io_running, 0u, memory_order_release);
            sz_block_release(&g_blocks, slot);
        }
    }
    return kAudioHardwareNoError;
}
static OSStatus sz_stop_io(AudioServerPlugInDriverRef d, AudioObjectID dev, UInt32 cid) {
    (void)d; (void)cid;
    if (dev == SZ_OBJ_INPUT_DEVICE) {
        uint64_t n = atomic_load(&g_input_io_count);
        while (n > 0 && !atomic_compare_exchange_weak(&g_input_io_count, &n, n - 1)) {}
        return kAudioHardwareNoError;
    }
    if (dev != SZ_OBJ_DEVICE) return kAudioHardwareBadObjectError;
    pthread_mutex_lock(&g_mutex);
    const uint64_t cur = atomic_load_explicit(&g_io_count, memory_order_relaxed);
    const bool stopped = (cur == 1);
    if (cur > 0) atomic_store_explicit(&g_io_count, cur - 1, memory_order_release);
    pthread_mutex_unlock(&g_mutex);
    if (stopped) {
        uint32_t slot = 0;
        sz_shared_block_t *blk = sz_block_acquire(&g_blocks, &slot);
        if (blk) {
            atomic_store_explicit((_Atomic uint32_t *)&blk->driver.io_running, 0u, memory_order_release);
            sz_block_release(&g_blocks, slot);
        }
    }
    return kAudioHardwareNoError;
}
static OSStatus sz_get_zero_ts(AudioServerPlugInDriverRef d, AudioObjectID dev, UInt32 cid,
                               Float64 *out_s, UInt64 *out_h, UInt64 *out_seed) {
    (void)d; (void)cid;
    const bool input = dev == SZ_OBJ_INPUT_DEVICE;
    if (!input && dev != SZ_OBJ_DEVICE) return kAudioHardwareBadObjectError;
    sz_clock_state_t *clock = input ? &g_input_clock : &g_clock_state;
    const uint64_t reanchor = atomic_exchange(input ? &g_input_reanchor : &g_clock_reanchor, 0);
    if (reanchor) sz_clock_reanchor(clock, reanchor);
    const double rate = input ? atomic_load(&g_input_rate) : atomic_load(&g_rate);
    const uint32_t period = input ? sz_zero_period_for_rate(rate) : atomic_load(&g_zero_period);
    uint32_t slot = 0;
    sz_shared_block_t *blk = sz_block_acquire(&g_blocks, &slot);
    const sz_zero_timestamp_t ts = sz_clock_compute_zero_timestamp(
        blk, clock, mach_absolute_time(), rate, period, g_ticks_per_sec);
    if (blk && !input) {
        atomic_store((_Atomic uint64_t *)&blk->driver.clock_retries, g_clock_state.retries);
        atomic_store((_Atomic uint64_t *)&blk->driver.clock_resets, g_clock_state.resets);
    }
    if (blk) sz_block_release(&g_blocks, slot);
    *out_s = ts.sample_time;
    *out_h = ts.host_time;
    *out_seed = ts.seed;
    return kAudioHardwareNoError;
}
static OSStatus sz_will_do_io(AudioServerPlugInDriverRef d, AudioObjectID dev, UInt32 cid,
                              UInt32 op, Boolean *will_do, Boolean *in_place) {
    (void)d; (void)cid;
    *will_do = dev == SZ_OBJ_INPUT_DEVICE ? op == kAudioServerPlugInIOOperationReadInput
                                          : (op == kAudioServerPlugInIOOperationWriteMix ||
                                             op == kAudioServerPlugInIOOperationProcessOutput);
    *in_place = true;
    return kAudioHardwareNoError;
}
static OSStatus sz_io_noop(AudioServerPlugInDriverRef d, AudioObjectID dev, UInt32 cid,
                           UInt32 op, UInt32 frames, const AudioServerPlugInIOCycleInfo *info) {
    (void)d; (void)dev; (void)cid; (void)op; (void)frames; (void)info;
    return kAudioHardwareNoError;
}
static OSStatus sz_do_io(AudioServerPlugInDriverRef d, AudioObjectID dev, AudioObjectID stream,
                         UInt32 cid, UInt32 op, UInt32 frames,
                         const AudioServerPlugInIOCycleInfo *info, void *main_buf, void *sec_buf) {
    (void)d; (void)stream; (void)sec_buf;
    const bool input = dev == SZ_OBJ_INPUT_DEVICE;
    if (!input && op == kAudioServerPlugInIOOperationProcessOutput && main_buf) {
        sz_clients_process_output(cid, (float *)main_buf, frames);
        return kAudioHardwareNoError;
    }
    const double st = !info ? 0.0 : input ? info->mInputTime.mSampleTime : info->mOutputTime.mSampleTime;
    if (op != (input ? kAudioServerPlugInIOOperationReadInput : kAudioServerPlugInIOOperationWriteMix) || !main_buf || !info ||
        !isfinite(st) || st < -4.5e15 || st > 4.5e15) {
        return kAudioHardwareNoError;
    }
    uint32_t slot = 0;
    sz_shared_block_t *blk = sz_block_acquire(&g_blocks, &slot);
    if (input) {
        sz_ring_read_input(blk, (int64_t)st, (float *)main_buf, frames);
    } else if (blk) {
        sz_ring_write_mix(blk, (int64_t)st, (const float *)main_buf, frames);
    }
    if (blk) sz_block_release(&g_blocks, slot);
    return kAudioHardwareNoError;
}

static AudioServerPlugInDriverInterface g_iface = {
    NULL, sz_query_interface, sz_add_ref, sz_release, sz_initialize, sz_create_device,
    sz_destroy_device, sz_add_client, sz_remove_client, sz_perform_config_change,
    sz_abort_config_change, sz_has_property, sz_is_settable, sz_get_prop_size, sz_get_prop,
    sz_set_prop, sz_start_io, sz_stop_io, sz_get_zero_ts, sz_will_do_io, sz_io_noop, sz_do_io,
    sz_io_noop,
};
static AudioServerPlugInDriverInterface *g_iface_ptr = &g_iface;

__attribute__((visibility("default"))) void *SoundZeroDriverFactory(CFAllocatorRef alloc, CFUUIDRef type) {
    (void)alloc;
    if (!CFEqual(type, kAudioServerPlugInTypeUUID)) return NULL;
    return &g_iface_ptr;
}
