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

static AudioStreamBasicDescription make_stream_format(Float64 rate, UInt32 channels) {
    AudioStreamBasicDescription f = {0};
    f.mSampleRate = rate;
    f.mFormatID = kAudioFormatLinearPCM;
    f.mFormatFlags =
        kAudioFormatFlagIsFloat | kAudioFormatFlagsNativeEndian | kAudioFormatFlagIsPacked;
    f.mBytesPerPacket = channels * (UInt32)sizeof(float);
    f.mFramesPerPacket = 1;
    f.mBytesPerFrame = channels * (UInt32)sizeof(float);
    f.mChannelsPerFrame = channels;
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
        const AudioObjectID d[2] = {SZ_OBJ_DEVICE, SZ_OBJ_INPUT_DEVICE};
        return out_array(out, d, sizeof(d[0]), 2);
    }
    case kAudioPlugInPropertyTranslateUIDToDevice: {
        if (qual_size != sizeof(CFStringRef) || !qual) return kAudioHardwareBadPropertySizeError;
        CFStringRef uid = *(const CFStringRef *)qual;
        AudioObjectID d = kAudioObjectUnknown;
        if (uid && CFEqual(uid, CFSTR(SZ_DEVICE_UID))) d = SZ_OBJ_DEVICE;
        if (uid && CFEqual(uid, CFSTR(SZ_INPUT_DEVICE_UID))) d = SZ_OBJ_INPUT_DEVICE;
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

/* The input device: no controls, never the system's alert device, and only the hardware's rate. */
static OSStatus get_input_device_prop(const AudioObjectPropertyAddress *a, sz_prop_out_t out) {
    const AudioObjectID dev = SZ_OBJ_INPUT_DEVICE, stream = SZ_OBJ_INPUT_STREAM;
    const bool input = a->mScope != kAudioObjectPropertyScopeOutput;
    const Float64 r = atomic_load(&g_input_rate);
    switch (a->mSelector) {
    case kAudioObjectPropertyOwnedObjects:
    case kAudioDevicePropertyStreams: return out_array(out, &stream, sizeof(stream), input ? 1u : 0u);
    case kAudioObjectPropertyControlList: return out_array(out, NULL, sizeof(AudioObjectID), 0);
    case kAudioDevicePropertyDeviceUID: return out_cfstr(out, CFSTR(SZ_INPUT_DEVICE_UID));
    case kAudioDevicePropertyModelUID: return out_cfstr(out, CFSTR(SZ_INPUT_DEVICE_UID ".model"));
    case kAudioDevicePropertyRelatedDevices: return out_array(out, &dev, sizeof(dev), 1);
    case kAudioDevicePropertyLatency:
    case kAudioDevicePropertyDeviceCanBeDefaultSystemDevice: return out_u32(out, 0u);
    case kAudioDevicePropertyDeviceCanBeDefaultDevice:
        return out_u32(out, input && !atomic_load(&g_input_hidden) ? 1u : 0u);
    case kAudioDevicePropertyDeviceIsRunning: return out_u32(out, atomic_load(&g_input_io_count) > 0 ? 1u : 0u);
    case kAudioDevicePropertySafetyOffset: return out_u32(out, input ? SZ_INPUT_SAFETY_FRAMES : 0u);
    case kAudioDevicePropertyNominalSampleRate: return out_bytes(out, &r, sizeof(r));
    case kAudioDevicePropertyAvailableNominalSampleRates:
        return out_array(out, &(AudioValueRange){r, r}, sizeof(AudioValueRange), 1);
    case kAudioDevicePropertyIsHidden: return out_u32(out, atomic_load(&g_input_hidden) ? 1u : 0u);
    case kAudioDevicePropertyZeroTimeStampPeriod: return out_u32(out, sz_zero_period_for_rate(r));
    default: return get_device_prop(a, out);
    }
}

static OSStatus get_stream_prop(AudioObjectPropertySelector sel, bool input, sz_prop_out_t out) {
    const UInt32 channels = input ? SZ_INPUT_CHANNELS : SZ_CHANNELS;
    const Float64 rate = input ? atomic_load(&g_input_rate) : atomic_load(&g_rate);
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
        AudioObjectID v = input ? SZ_OBJ_INPUT_DEVICE : SZ_OBJ_DEVICE;
        return out_bytes(out, &v, sizeof(v));
    }
    case kAudioObjectPropertyOwnedObjects:
        return out_array(out, NULL, sizeof(AudioObjectID), 0);
    case kAudioStreamPropertyIsActive:
    case kAudioStreamPropertyStartingChannel: {
        UInt32 v = 1;
        return out_bytes(out, &v, sizeof(v));
    }
    case kAudioStreamPropertyDirection: return out_u32(out, input ? 1u : 0u);
    case kAudioStreamPropertyLatency: return out_u32(out, 0u);
    case kAudioStreamPropertyTerminalType: {
        UInt32 v = kAudioStreamTerminalTypeLine;
        return out_bytes(out, &v, sizeof(v));
    }
    case kAudioStreamPropertyVirtualFormat:
    case kAudioStreamPropertyPhysicalFormat: {
        AudioStreamBasicDescription f = make_stream_format(rate, channels);
        return out_bytes(out, &f, sizeof(f));
    }
    case kAudioStreamPropertyAvailableVirtualFormats:
    case kAudioStreamPropertyAvailablePhysicalFormats: {
        if (input) {
            const AudioStreamRangedDescription only = {make_stream_format(rate, channels), {rate, rate}};
            return out_array(out, &only, sizeof(only), 1);
        }
        AudioStreamRangedDescription f[11];
        for (UInt32 i = 0; i < kSzRateCount; ++i) {
            f[i] = (AudioStreamRangedDescription){
                make_stream_format(kSzRates[i], channels),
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
    if (obj == SZ_OBJ_INPUT_DEVICE) return get_input_device_prop(a, out);
    if (obj == SZ_OBJ_STREAM || obj == SZ_OBJ_INPUT_STREAM)
        return get_stream_prop(a->mSelector, obj == SZ_OBJ_INPUT_STREAM, out);
    if (obj == SZ_OBJ_VOLUME) return get_volume_prop(a->mSelector, out);
    if (obj == SZ_OBJ_MUTE) return get_mute_prop(a->mSelector, out);
    return kAudioHardwareBadObjectError;
}
