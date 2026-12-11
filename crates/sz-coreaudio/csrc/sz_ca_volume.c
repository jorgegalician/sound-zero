/*
 * Sound Zero — output device hardware volume (`kAudioDevicePropertyVolumeScalar`).
 * Reports raw facts only; which devices get a usable slider is decided in Rust
 * (`crates/sz-coreaudio/src/volume.rs`, `HardwareVolume::resolve`).
 * Also the session side of the volume-keys mirror (`driver/src/driver_volume.c`).
 * Thread: Main thread.
 */

#include "sz_ca_bridge.h"

#include <string.h>

static bool volume_settable(AudioObjectID dev, AudioObjectPropertyElement el) {
    AudioObjectPropertyAddress a = {kAudioDevicePropertyVolumeScalar, kAudioObjectPropertyScopeOutput, el};
    if (!AudioObjectHasProperty(dev, &a)) return false;
    Boolean settable = false;
    return AudioObjectIsPropertySettable(dev, &a, &settable) == noErr && settable;
}

void sz_ca_volume_probe(uint32_t device_id, sz_ca_volume_probe_t *out) {
    if (!out) return;
    out->transport = 0;
    sz_ca_get_prop((AudioObjectID)device_id, kAudioDevicePropertyTransportType,
                   kAudioObjectPropertyScopeGlobal, &out->transport, sizeof(out->transport));
    out->main_settable = volume_settable(device_id, kAudioObjectPropertyElementMain) ? 1u : 0u;
    out->stereo_settable =
        (volume_settable(device_id, 1) && volume_settable(device_id, 2)) ? 1u : 0u;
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

/* Returns true once per volume-key (or Control Center) change of the `Sound Zero` device. */
bool sz_ca_session_take_key_volume(sz_ca_session_t *s, float *out_scalar) {
    if (!s || !s->block || !out_scalar) return false;
    const uint32_t seq = atomic_load_explicit((_Atomic uint32_t *)&s->block->driver.volume_seq,
                                              memory_order_acquire);
    if (seq == s->key_volume_seq) return false;
    s->key_volume_seq = seq;
    /* Force the next publish so quantized or rejected hardware writes snap the HUD back. */
    s->published_volume_valid = false;
    const uint32_t bits = atomic_load_explicit(
        (_Atomic uint32_t *)&s->block->driver.volume_scalar_bits, memory_order_relaxed);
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
