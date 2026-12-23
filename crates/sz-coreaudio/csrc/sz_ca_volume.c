/*
 * Sound Zero — output device hardware volume (`kAudioDevicePropertyVolumeScalar`).
 * Reports raw facts only; which devices get a usable slider is decided in Rust
 * (`crates/sz-coreaudio/src/device/volume/mod.rs`, `HardwareVolume::resolve`).
 * Also the session side of the volume-keys mirror (`driver/src/driver_volume.c`).
 * Thread: Main thread.
 */

#include "sz_ca_bridge.h"

#include <string.h>
#include <unistd.h>

static bool prop_settable(AudioObjectID dev, AudioObjectPropertySelector sel,
                          AudioObjectPropertyElement el) {
    AudioObjectPropertyAddress a = {sel, kAudioObjectPropertyScopeOutput, el};
    if (!AudioObjectHasProperty(dev, &a)) return false;
    Boolean settable = false;
    return AudioObjectIsPropertySettable(dev, &a, &settable) == noErr && settable;
}

void sz_ca_volume_probe(uint32_t device_id, sz_ca_volume_probe_t *out) {
    if (!out) return;
    out->transport = 0;
    sz_ca_get_prop((AudioObjectID)device_id, kAudioDevicePropertyTransportType,
                   kAudioObjectPropertyScopeGlobal, &out->transport, sizeof(out->transport));
    out->main_settable =
        prop_settable(device_id, kAudioDevicePropertyVolumeScalar, kAudioObjectPropertyElementMain)
            ? 1u
            : 0u;
    out->stereo_settable =
        (prop_settable(device_id, kAudioDevicePropertyVolumeScalar, 1) &&
         prop_settable(device_id, kAudioDevicePropertyVolumeScalar, 2))
            ? 1u
            : 0u;
    out->mute_main_settable =
        prop_settable(device_id, kAudioDevicePropertyMute, kAudioObjectPropertyElementMain) ? 1u
                                                                                            : 0u;
    out->mute_stereo_settable =
        (prop_settable(device_id, kAudioDevicePropertyMute, 1) &&
         prop_settable(device_id, kAudioDevicePropertyMute, 2))
            ? 1u
            : 0u;
}

bool sz_ca_volume_get(uint32_t device_id, uint32_t first_element, uint32_t element_count,
                      float *out_scalar) {
    if (!out_scalar || element_count == 0) return false;
    float loudest = 0.0f;
    for (uint32_t i = 0; i < element_count; ++i) {
        AudioObjectPropertyAddress a = {kAudioDevicePropertyVolumeScalar,
                                        kAudioObjectPropertyScopeOutput, first_element + i};
        Float32 v = 0.0f;
        UInt32 sz = sizeof(v);
        if (AudioObjectGetPropertyData((AudioObjectID)device_id, &a, 0, NULL, &sz, &v) != noErr) {
            return false;
        }
        if (v > loudest) loudest = v;
    }
    *out_scalar = loudest;
    return true;
}

bool sz_ca_volume_set(uint32_t device_id, uint32_t first_element, uint32_t element_count,
                      float scalar) {
    if (element_count == 0 || !(scalar >= 0.0f && scalar <= 1.0f)) return false;
    /* Preserve L/R balance on stereo writes when a non-zero balance exists. */
    float ratios[2] = {1.0f, 1.0f};
    if (element_count == 2) {
        float cur[2] = {0.0f, 0.0f};
        bool both_ok = true;
        for (uint32_t i = 0; i < 2; ++i) {
            AudioObjectPropertyAddress a = {kAudioDevicePropertyVolumeScalar,
                                            kAudioObjectPropertyScopeOutput, first_element + i};
            UInt32 sz = sizeof(cur[i]);
            if (AudioObjectGetPropertyData((AudioObjectID)device_id, &a, 0, NULL, &sz, &cur[i]) !=
                noErr) {
                both_ok = false;
                break;
            }
        }
        const float loudest = cur[0] > cur[1] ? cur[0] : cur[1];
        if (both_ok && loudest > 1e-4f) {
            ratios[0] = cur[0] / loudest;
            ratios[1] = cur[1] / loudest;
            if (ratios[0] < 0.0f) ratios[0] = 0.0f;
            if (ratios[0] > 1.0f) ratios[0] = 1.0f;
            if (ratios[1] < 0.0f) ratios[1] = 0.0f;
            if (ratios[1] > 1.0f) ratios[1] = 1.0f;
        }
    }
    bool ok = true;
    for (uint32_t i = 0; i < element_count; ++i) {
        AudioObjectPropertyAddress a = {kAudioDevicePropertyVolumeScalar,
                                        kAudioObjectPropertyScopeOutput, first_element + i};
        Float32 v = (element_count == 2) ? (scalar * ratios[i]) : scalar;
        ok = (AudioObjectSetPropertyData((AudioObjectID)device_id, &a, 0, NULL, sizeof(v), &v) ==
              noErr) && ok;
    }
    return ok;
}

/* Configures the active hardware volume elements so the listener queue can forward keys directly. */
void sz_ca_session_configure_volume(sz_ca_session_t *s, uint32_t first_element,
                                    uint32_t element_count) {
    if (!s) return;
    atomic_store_explicit(&s->hw_vol_first, first_element, memory_order_relaxed);
    atomic_store_explicit(&s->hw_vol_count, element_count, memory_order_release);
}

static bool claim_key_volume(sz_ca_session_t *s, uint32_t *out_bits, float *out_scalar) {
    if (!s || !s->block) return false;
    uint32_t prev = atomic_load_explicit(&s->key_volume_seq, memory_order_relaxed);
    for (;;) {
        const uint32_t seq = atomic_load_explicit(
            (const _Atomic uint32_t *)&s->block->driver.volume_seq, memory_order_acquire);
        if (seq == prev) return false;
        if (atomic_compare_exchange_weak_explicit(
                &s->key_volume_seq, &prev, seq, memory_order_acq_rel, memory_order_relaxed)) {
            break;
        }
    }
    const uint32_t bits = atomic_load_explicit(
        (const _Atomic uint32_t *)&s->block->driver.volume_scalar_bits, memory_order_relaxed);
    float v = 0.0f;
    memcpy(&v, &bits, sizeof(v));
    if (!(v >= 0.0f && v <= 1.0f)) return false;
    if (out_bits) *out_bits = bits;
    if (out_scalar) *out_scalar = v;
    return true;
}

/* CoreAudio listener queue: forwards volume-key changes to the output device immediately (< 1 ms). */
void sz_ca_forward_key_volume_now(sz_ca_session_t *s) {
    if (!s || !s->block) return;
    const uint32_t count = atomic_load_explicit(&s->hw_vol_count, memory_order_acquire);
    if (count == 0) return;
    const uint32_t first = atomic_load_explicit(&s->hw_vol_first, memory_order_relaxed);
    uint32_t bits = 0;
    float v = 0.0f;
    if (!claim_key_volume(s, &bits, &v)) return;
    if (sz_ca_volume_set(s->device_id, first, count, v)) {
        atomic_store_explicit(&s->key_volume_applied_bits, bits, memory_order_relaxed);
        atomic_fetch_add_explicit(&s->key_volume_applied_seq, 1u, memory_order_release);
    }
}

/* Returns true once per volume-key (or Control Center) change of the `Sound Zero` device. */
bool sz_ca_session_take_key_volume(sz_ca_session_t *s, float *out_scalar) {
    if (!s || !s->block || !out_scalar) return false;
    if (!claim_key_volume(s, NULL, out_scalar)) return false;
    /* Force the next publish so quantized or rejected hardware writes snap the HUD back. */
    s->published_volume_valid = false;
    return true;
}

/* Returns true once when the listener queue already forwarded a key press to the hardware device. */
bool sz_ca_session_take_applied_key_volume(sz_ca_session_t *s, float *out_scalar) {
    if (!s || !out_scalar) return false;
    const uint32_t seq = atomic_load_explicit(&s->key_volume_applied_seq, memory_order_acquire);
    if (seq == s->seen_applied_volume_seq) return false;
    s->seen_applied_volume_seq = seq;
    s->published_volume_valid = false;
    const uint32_t bits = atomic_load_explicit(&s->key_volume_applied_bits, memory_order_relaxed);
    float v = 0.0f;
    memcpy(&v, &bits, sizeof(v));
    if (!(v >= 0.0f && v <= 1.0f)) return false;
    *out_scalar = v;
    return true;
}

/* Mirrors the output device's volume (or its absence) into the driver's volume control. */
void sz_ca_session_publish_volume(sz_ca_session_t *s, bool settable, float scalar) {
    if (!s || !s->block) return;
    uint32_t bits = 0;
    memcpy(&bits, &scalar, sizeof(bits));
    if (s->published_volume_valid && s->published_volume_bits == bits &&
        s->published_volume_settable == settable) {
        return;
    }
    atomic_store_explicit((_Atomic uint32_t *)&s->block->app.volume_scalar_bits, bits,
                          memory_order_relaxed);
    atomic_store_explicit((_Atomic uint32_t *)&s->block->app.volume_settable, settable ? 1u : 0u,
                          memory_order_relaxed);
    atomic_fetch_add_explicit((_Atomic uint32_t *)&s->block->app.volume_seq, 1u,
                              memory_order_release);
    s->published_volume_bits = bits;
    s->published_volume_settable = settable;
    s->published_volume_valid = true;
}

bool sz_ca_mute_get(uint32_t device_id, uint32_t first_element, uint32_t element_count,
                    bool *out_muted) {
    if (!out_muted || element_count == 0) return false;
    bool muted = false;
    for (uint32_t i = 0; i < element_count; ++i) {
        AudioObjectPropertyAddress a = {kAudioDevicePropertyMute,
                                        kAudioObjectPropertyScopeOutput, first_element + i};
        UInt32 v = 0;
        UInt32 sz = sizeof(v);
        if (AudioObjectGetPropertyData((AudioObjectID)device_id, &a, 0, NULL, &sz, &v) != noErr) {
            return false;
        }
        if (v != 0) muted = true;
    }
    *out_muted = muted;
    return true;
}

bool sz_ca_mute_set(uint32_t device_id, uint32_t first_element, uint32_t element_count,
                    bool muted) {
    if (element_count == 0) return false;
    bool ok = true;
    for (uint32_t i = 0; i < element_count; ++i) {
        AudioObjectPropertyAddress a = {kAudioDevicePropertyMute,
                                        kAudioObjectPropertyScopeOutput, first_element + i};
        UInt32 v = muted ? 1u : 0u;
        ok = (AudioObjectSetPropertyData((AudioObjectID)device_id, &a, 0, NULL, sizeof(v), &v) ==
              noErr) &&
             ok;
    }
    return ok;
}

void sz_ca_session_configure_mute(sz_ca_session_t *s, uint32_t first_element,
                                  uint32_t element_count) {
    if (!s) return;
    atomic_store_explicit(&s->hw_mute_first, first_element, memory_order_relaxed);
    atomic_store_explicit(&s->hw_mute_count, element_count, memory_order_release);
}

static bool claim_key_mute(sz_ca_session_t *s, uint32_t *out_val) {
    if (!s || !s->block) return false;
    uint32_t prev = atomic_load_explicit(&s->key_mute_seq, memory_order_relaxed);
    for (;;) {
        const uint32_t seq = atomic_load_explicit(
            (const _Atomic uint32_t *)&s->block->driver.mute_seq, memory_order_acquire);
        if (seq == prev) return false;
        if (atomic_compare_exchange_weak_explicit(
                &s->key_mute_seq, &prev, seq, memory_order_acq_rel, memory_order_relaxed)) {
            break;
        }
    }
    const uint32_t val = atomic_load_explicit(
        (const _Atomic uint32_t *)&s->block->driver.mute_value, memory_order_relaxed);
    if (out_val) *out_val = val != 0u ? 1u : 0u;
    return true;
}

/* Clickless hardware mute transition. Caller holds `mute_lock`.
 * - Muting: ramp RT audio smoothly to 0.0 and wait for silent block(s) before muting hardware.
 * - Unmuting: unmute hardware while RT audio is 0.0, wait for IO to turn over, then ramp to 1.0. */
static bool apply_mute_locked(sz_ca_session_t *s, uint32_t first_element, uint32_t element_count,
                              bool muted) {
    const uint32_t settle_blocks = s->is_wireless ? 2u : 1u;
    atomic_store_explicit(&s->mute_inflight_val, muted ? 1u : 0u, memory_order_release);
    if (muted) {
        atomic_store_explicit(&s->rt_mute_target, 1u, memory_order_release);
        for (int i = 0; i < 40; ++i) {
            if (atomic_load_explicit(&s->rt_mute_silent_blocks, memory_order_acquire) >=
                settle_blocks) {
                break;
            }
            usleep(2000);
        }
        return sz_ca_mute_set(s->device_id, first_element, element_count, true);
    }
    const bool ok = sz_ca_mute_set(s->device_id, first_element, element_count, false);
    if (atomic_load_explicit(&s->rt_mute_target, memory_order_acquire) != 0u) {
        const uint64_t cb0 = atomic_load_explicit(&s->callbacks, memory_order_acquire);
        for (int i = 0; i < 20; ++i) {
            if (atomic_load_explicit(&s->callbacks, memory_order_acquire) >= cb0 + settle_blocks) {
                break;
            }
            usleep(2000);
        }
        atomic_store_explicit(&s->rt_mute_target, 0u, memory_order_release);
    }
    return ok;
}

/* Reads the hardware mute and points the RT ramp at it. Caller holds `mute_lock`. */
static bool mirror_hw_mute_locked(sz_ca_session_t *s, uint32_t first, uint32_t count, bool *out) {
    if (!sz_ca_mute_get(s->device_id, first, count, out)) return false;
    atomic_store_explicit(&s->rt_mute_target, *out ? 1u : 0u, memory_order_release);
    return true;
}

bool sz_ca_session_apply_mute(sz_ca_session_t *s, uint32_t first_element, uint32_t element_count,
                              bool muted) {
    if (!s || element_count == 0) return false;
    os_unfair_lock_lock(&s->mute_lock);
    const bool ok = apply_mute_locked(s, first_element, element_count, muted);
    os_unfair_lock_unlock(&s->mute_lock);
    return ok;
}

/* CoreAudio listener queue: forwards Mute-key changes to the output device immediately. */
void sz_ca_forward_key_mute_now(sz_ca_session_t *s) {
    if (!s || !s->block) return;
    const uint32_t count = atomic_load_explicit(&s->hw_mute_count, memory_order_acquire);
    if (count == 0) return;
    const uint32_t first = atomic_load_explicit(&s->hw_mute_first, memory_order_relaxed);
    os_unfair_lock_lock(&s->mute_lock);
    uint32_t val = 0;
    if (claim_key_mute(s, &val)) {
        bool now = val != 0u;
        /* A rejected write reports what the hardware really does, so the HUD snaps back. */
        if (apply_mute_locked(s, first, count, now) || mirror_hw_mute_locked(s, first, count, &now)) {
            atomic_store_explicit(&s->key_mute_applied_val, now ? 1u : 0u, memory_order_relaxed);
            atomic_fetch_add_explicit(&s->key_mute_applied_seq, 1u, memory_order_release);
        }
    }
    os_unfair_lock_unlock(&s->mute_lock);
}

/* Main thread, once per tick. Never touches the RT ramp while the listener queue owns a transition:
 * hardware still reads "unmuted" during the fade, and mirroring that would cancel it (D31). */
sz_ca_mute_sync_t sz_ca_session_sync_mute(sz_ca_session_t *s, uint32_t first, uint32_t count,
                                          bool settling, bool *out_muted) {
    if (!s || !s->block || !out_muted) return SZ_MUTE_NONE;
    if (!os_unfair_lock_trylock(&s->mute_lock)) {
        *out_muted = atomic_load_explicit(&s->mute_inflight_val, memory_order_acquire) != 0u;
        return SZ_MUTE_BUSY;
    }
    sz_ca_mute_sync_t result = SZ_MUTE_NONE;
    uint32_t val = 0;
    const bool key = claim_key_mute(s, &val);
    const uint32_t applied = atomic_load_explicit(&s->key_mute_applied_seq, memory_order_acquire);
    const bool forwarded = applied != s->seen_applied_mute_seq;
    s->seen_applied_mute_seq = applied;
    /* Force the next publish so quantized or rejected hardware writes snap the HUD back. */
    if (key || forwarded) s->published_mute_valid = false;
    if (count == 0) {
        result = SZ_MUTE_NONE;
    } else if (key && apply_mute_locked(s, first, count, val != 0u)) {
        *out_muted = val != 0u;
        result = SZ_MUTE_WRITTEN;
    } else if (!key && forwarded) {
        *out_muted = atomic_load_explicit(&s->key_mute_applied_val, memory_order_relaxed) != 0u;
        result = SZ_MUTE_WRITTEN;
    } else if (!key && settling) {
        result = SZ_MUTE_SETTLING;
    } else if (mirror_hw_mute_locked(s, first, count, out_muted)) {
        result = SZ_MUTE_MIRRORED;
    }
    os_unfair_lock_unlock(&s->mute_lock);
    return result;
}

void sz_ca_session_publish_mute(sz_ca_session_t *s, bool settable, bool muted) {
    if (!s || !s->block) return;
    const uint32_t val = muted ? 1u : 0u;
    if (s->published_mute_valid && s->published_mute_val == val &&
        s->published_mute_settable == settable) {
        return;
    }
    atomic_store_explicit((_Atomic uint32_t *)&s->block->app.mute_value, val, memory_order_relaxed);
    atomic_store_explicit((_Atomic uint32_t *)&s->block->app.mute_settable, settable ? 1u : 0u,
                          memory_order_relaxed);
    atomic_fetch_add_explicit((_Atomic uint32_t *)&s->block->app.mute_seq, 1u,
                              memory_order_release);
    s->published_mute_val = val;
    s->published_mute_settable = settable;
    s->published_mute_valid = true;
}
