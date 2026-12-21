/*
 * Sound Zero — CoreAudio AudioServerPlugIn property handlers (`kObjPlugIn`, `kObjDevice`,
 * `kObjStream`).
 * Thread: HAL property threads (lock-free atomics).
 */

#include "driver_internal.h"

#include <CoreFoundation/CoreFoundation.h>
#include <stdatomic.h>
#include <string.h>

const Float64 kSzRates[] = {
    8000.0,  16000.0, 22050.0, 24000.0, 32000.0, 44100.0,
    48000.0, 88200.0, 96000.0, 176400.0, 192000.0,
};
const UInt32 kSzRateCount = sizeof(kSzRates) / sizeof(kSzRates[0]);

static OSStatus out_bytes(sz_prop_out_t out, const void *src, UInt32 bytes) {
    *out.size = bytes;
    if (!out.data) return kAudioHardwareNoError;
    if (out.capacity < bytes) return kAudioHardwareBadPropertySizeError;
    memcpy(out.data, src, bytes);
    return kAudioHardwareNoError;
}

static OSStatus out_u32(sz_prop_out_t out, UInt32 v) { return out_bytes(out, &v, sizeof(v)); }
static OSStatus out_cfstr(sz_prop_out_t out, CFStringRef s) { return out_bytes(out, &s, sizeof(s)); }

static OSStatus out_array(sz_prop_out_t out, const void *src, UInt32 elem_size, UInt32 count) {
    UInt32 fit = count;
    if (out.data) {
        const UInt32 cap_elems = out.capacity / elem_size;
        if (cap_elems < fit) fit = cap_elems;
    }
    *out.size = fit * elem_size;
    if (out.data && fit > 0) memcpy(out.data, src, *out.size);
    return kAudioHardwareNoError;
}

static AudioStreamBasicDescription make_stream_format(Float64 rate) {
    AudioStreamBasicDescription f = {0};
    f.mSampleRate = rate;
    f.mFormatID = kAudioFormatLinearPCM;
    f.mFormatFlags =
        kAudioFormatFlagIsFloat | kAudioFormatFlagsNativeEndian | kAudioFormatFlagIsPacked;
    f.mBytesPerPacket = SZ_CHANNELS * (UInt32)sizeof(float);
    f.mFramesPerPacket = 1;
    f.mBytesPerFrame = SZ_CHANNELS * (UInt32)sizeof(float);
    f.mChannelsPerFrame = SZ_CHANNELS;
    f.mBitsPerChannel = 32;
    return f;
}

static OSStatus get_plugin_prop(AudioObjectPropertySelector sel, UInt32 qual_size,
                                const void *qual, sz_prop_out_t out) {
    switch (sel) {
    case kAudioObjectPropertyBaseClass: return out_u32(out, kAudioObjectClassID);
    case kAudioObjectPropertyClass: return out_u32(out, kAudioPlugInClassID);
    case kAudioObjectPropertyOwner: return out_u32(out, kAudioObjectUnknown);
    case kAudioObjectPropertyManufacturer: return out_cfstr(out, CFSTR(SZ_DEVICE_NAME));
    case kAudioObjectPropertyOwnedObjects:
    case kAudioPlugInPropertyDeviceList: {
        AudioObjectID d = SZ_OBJ_DEVICE;
        return out_array(out, &d, sizeof(d), 1);
    }
    case kAudioPlugInPropertyTranslateUIDToDevice: {
        if (qual_size != sizeof(CFStringRef) || !qual) return kAudioHardwareBadPropertySizeError;
        CFStringRef uid = *(const CFStringRef *)qual;
        AudioObjectID d = (uid && CFStringCompare(uid, CFSTR(SZ_DEVICE_UID), 0) == kCFCompareEqualTo)
                              ? (AudioObjectID)SZ_OBJ_DEVICE
                              : kAudioObjectUnknown;
        return out_bytes(out, &d, sizeof(d));
    }
    case kAudioPlugInPropertyResourceBundle: return out_cfstr(out, CFSTR(""));
    default: return kAudioHardwareUnknownPropertyError;
    }
}

static OSStatus get_device_prop(const AudioObjectPropertyAddress *a, sz_prop_out_t out) {
    switch (a->mSelector) {
    case kAudioObjectPropertyBaseClass: return out_u32(out, kAudioObjectClassID);
    case kAudioObjectPropertyClass: return out_u32(out, kAudioDeviceClassID);
    case kAudioObjectPropertyOwner: return out_u32(out, SZ_OBJ_PLUGIN);
    case kAudioObjectPropertyName:
    case kAudioObjectPropertyManufacturer: return out_cfstr(out, CFSTR(SZ_DEVICE_NAME));
    case kAudioObjectPropertyOwnedObjects:
    case kAudioDevicePropertyStreams: {
        if (a->mScope == kAudioObjectPropertyScopeInput) {
            return out_array(out, NULL, sizeof(AudioObjectID), 0);
        }
        const AudioObjectID owned[3] = {SZ_OBJ_STREAM, SZ_OBJ_VOLUME, SZ_OBJ_MUTE};
        return out_array(out, owned, sizeof(AudioObjectID),
                         a->mSelector == kAudioObjectPropertyOwnedObjects ? 3u : 1u);
    }
    case kAudioObjectPropertyControlList: {
        if (a->mScope == kAudioObjectPropertyScopeInput) {
            return out_array(out, NULL, sizeof(AudioObjectID), 0);
        }
        const AudioObjectID ctrls[2] = {SZ_OBJ_VOLUME, SZ_OBJ_MUTE};
        return out_array(out, ctrls, sizeof(AudioObjectID), 2u);
    }
    case kAudioDevicePropertyDeviceUID: return out_cfstr(out, CFSTR(SZ_DEVICE_UID));
    case kAudioDevicePropertyModelUID: return out_cfstr(out, CFSTR(SZ_DEVICE_MODEL_UID));
    case kAudioDevicePropertyTransportType: return out_u32(out, kAudioDeviceTransportTypeVirtual);
    case kAudioDevicePropertyRelatedDevices: {
        AudioObjectID d = SZ_OBJ_DEVICE;
        return out_array(out, &d, sizeof(d), 1);
    }
    case kAudioDevicePropertyClockDomain: return out_u32(out, 0u);
    case kAudioDevicePropertyLatency:
        return out_u32(out, (a->mScope == kAudioObjectPropertyScopeInput) ? 0u : atomic_load(&g_latency));
    case kAudioDevicePropertyDeviceIsAlive:
    case kAudioDevicePropertyDeviceCanBeDefaultDevice:
    case kAudioDevicePropertyDeviceCanBeDefaultSystemDevice: return out_u32(out, 1u);
    case kAudioDevicePropertyDeviceIsRunning:
        return out_u32(out, atomic_load_explicit(&g_io_count, memory_order_acquire) > 0 ? 1u : 0u);
    case kAudioDevicePropertySafetyOffset:
        return out_u32(out, (a->mScope == kAudioObjectPropertyScopeInput) ? 0u : atomic_load(&g_safety));
    case kAudioDevicePropertyNominalSampleRate: {
        Float64 r = atomic_load(&g_rate);
        return out_bytes(out, &r, sizeof(r));
    }
    case kAudioDevicePropertyAvailableNominalSampleRates: {
        AudioValueRange ranges[11];
        for (UInt32 i = 0; i < kSzRateCount; ++i) ranges[i] = (AudioValueRange){kSzRates[i], kSzRates[i]};
        return out_array(out, ranges, sizeof(AudioValueRange), kSzRateCount);
    }
    case kAudioDevicePropertyIsHidden: return out_u32(out, atomic_load(&g_hidden) ? 1u : 0u);
    case kAudioDevicePropertyZeroTimeStampPeriod: return out_u32(out, atomic_load(&g_zero_period));
    case kAudioDevicePropertyPreferredChannelsForStereo: {
        UInt32 ch[2] = {1, 2};
        return out_array(out, ch, sizeof(UInt32), 2);
    }
    default: return kAudioHardwareUnknownPropertyError;
    }
}

static OSStatus get_stream_prop(AudioObjectPropertySelector sel, sz_prop_out_t out) {
    switch (sel) {
    case kAudioObjectPropertyBaseClass: {
        AudioClassID v = kAudioObjectClassID;
        return out_bytes(out, &v, sizeof(v));
    }
    case kAudioObjectPropertyClass: {
        AudioClassID v = kAudioStreamClassID;
        return out_bytes(out, &v, sizeof(v));
    }
    case kAudioObjectPropertyOwner: {
        AudioObjectID v = SZ_OBJ_DEVICE;
        return out_bytes(out, &v, sizeof(v));
    }
    case kAudioObjectPropertyOwnedObjects:
        return out_array(out, NULL, sizeof(AudioObjectID), 0);
    case kAudioStreamPropertyIsActive:
    case kAudioStreamPropertyStartingChannel: {
        UInt32 v = 1;
        return out_bytes(out, &v, sizeof(v));
    }
    case kAudioStreamPropertyDirection:
    case kAudioStreamPropertyLatency: {
        UInt32 v = 0;
        return out_bytes(out, &v, sizeof(v));
    }
    case kAudioStreamPropertyTerminalType: {
        UInt32 v = kAudioStreamTerminalTypeLine;
        return out_bytes(out, &v, sizeof(v));
    }
    case kAudioStreamPropertyVirtualFormat:
    case kAudioStreamPropertyPhysicalFormat: {
        AudioStreamBasicDescription f = make_stream_format(atomic_load(&g_rate));
        return out_bytes(out, &f, sizeof(f));
    }
    case kAudioStreamPropertyAvailableVirtualFormats:
    case kAudioStreamPropertyAvailablePhysicalFormats: {
        AudioStreamRangedDescription f[11];
        for (UInt32 i = 0; i < kSzRateCount; ++i) {
            f[i] = (AudioStreamRangedDescription){
                make_stream_format(kSzRates[i]),
                (AudioValueRange){kSzRates[i], kSzRates[i]},
            };
        }
        return out_array(out, f, sizeof(AudioStreamRangedDescription), kSzRateCount);
    }
    default:
        return kAudioHardwareUnknownPropertyError;
    }
}

/* The volume keys' control. It mirrors the output device's own volume; never applied to audio. */
static OSStatus get_volume_prop(AudioObjectPropertySelector sel, sz_prop_out_t out) {
    const Float32 v = sz_volume_from_bits(atomic_load(&g_volume_bits));
    switch (sel) {
    case kAudioObjectPropertyBaseClass: {
        AudioClassID c = kAudioLevelControlClassID;
        return out_bytes(out, &c, sizeof(c));
    }
    case kAudioObjectPropertyClass: {
        AudioClassID c = kAudioVolumeControlClassID;
        return out_bytes(out, &c, sizeof(c));
    }
    case kAudioObjectPropertyOwner: {
        AudioObjectID o = SZ_OBJ_DEVICE;
        return out_bytes(out, &o, sizeof(o));
    }
    case kAudioObjectPropertyOwnedObjects:
        return out_array(out, NULL, sizeof(AudioObjectID), 0);
    case kAudioControlPropertyScope: {
        AudioObjectPropertyScope s = kAudioObjectPropertyScopeOutput;
        return out_bytes(out, &s, sizeof(s));
    }
    case kAudioControlPropertyElement: {
        AudioObjectPropertyElement e = kAudioObjectPropertyElementMain;
        return out_bytes(out, &e, sizeof(e));
    }
    case kAudioLevelControlPropertyScalarValue:
        return out_bytes(out, &v, sizeof(v));
    case kAudioLevelControlPropertyDecibelValue: {
        const Float32 db = sz_volume_scalar_to_db(v);
        return out_bytes(out, &db, sizeof(db));
    }
    case kAudioLevelControlPropertyDecibelRange: {
        AudioValueRange r = {SZ_VOLUME_MIN_DB, 0.0};
        return out_bytes(out, &r, sizeof(r));
    }
    case kAudioLevelControlPropertyConvertScalarToDecibels:
    case kAudioLevelControlPropertyConvertDecibelsToScalar: {
        Float32 x = 0.0f; /* in/out: the HAL passes the value to convert in the data buffer */
        if (out.data && out.capacity >= sizeof(x)) memcpy(&x, out.data, sizeof(x));
        x = sel == kAudioLevelControlPropertyConvertScalarToDecibels ? sz_volume_scalar_to_db(x)
                                                                     : sz_volume_db_to_scalar(x);
        return out_bytes(out, &x, sizeof(x));
    }
    default:
        return kAudioHardwareUnknownPropertyError;
    }
}

/* The Mute key's control. Mirrors the output device's own mute; never applied to audio. */
static OSStatus get_mute_prop(AudioObjectPropertySelector sel, sz_prop_out_t out) {
    switch (sel) {
    case kAudioObjectPropertyBaseClass: return out_u32(out, kAudioBooleanControlClassID);
    case kAudioObjectPropertyClass: return out_u32(out, kAudioMuteControlClassID);
    case kAudioObjectPropertyOwner: return out_u32(out, SZ_OBJ_DEVICE);
    case kAudioObjectPropertyOwnedObjects: return out_array(out, NULL, sizeof(AudioObjectID), 0);
    case kAudioControlPropertyScope: return out_u32(out, kAudioObjectPropertyScopeOutput);
    case kAudioControlPropertyElement: return out_u32(out, kAudioObjectPropertyElementMain);
    case kAudioBooleanControlPropertyValue:
        return out_u32(out, atomic_load(&g_mute_value) ? 1u : 0u);
    default: return kAudioHardwareUnknownPropertyError;
    }
}

OSStatus sz_get_property(AudioObjectID obj, const AudioObjectPropertyAddress *a, UInt32 qual_size,
                         const void *qual, sz_prop_out_t out) {
    if (obj == SZ_OBJ_PLUGIN) return get_plugin_prop(a->mSelector, qual_size, qual, out);
    if (obj == SZ_OBJ_DEVICE) return get_device_prop(a, out);
    if (obj == SZ_OBJ_STREAM) return get_stream_prop(a->mSelector, out);
    if (obj == SZ_OBJ_VOLUME) return get_volume_prop(a->mSelector, out);
    if (obj == SZ_OBJ_MUTE) return get_mute_prop(a->mSelector, out);
    return kAudioHardwareBadObjectError;
}
