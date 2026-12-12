/*
 * Sound Zero — CoreAudio device enumeration, channel mapping, default-output switching,
 * and lock-free CoreAudio hardware property listeners.
 * Thread: Main thread for control; CoreAudio notification thread only sets atomic flags.
 */

#include "sz_ca_bridge.h"

#include <Block.h>
#include <CoreFoundation/CoreFoundation.h>
#include <stdlib.h>
#include <string.h>

bool sz_ca_get_prop(AudioObjectID obj, AudioObjectPropertySelector sel,
                    AudioObjectPropertyScope scope, void *out, UInt32 size) {
    AudioObjectPropertyAddress a = {sel, scope, kAudioObjectPropertyElementMain};
    UInt32 sz = size;
    return AudioObjectGetPropertyData(obj, &a, 0, NULL, &sz, out) == noErr;
}

static void get_device_str(AudioObjectID dev, AudioObjectPropertySelector sel, char *buf, size_t cap) {
    buf[0] = '\0';
    CFStringRef s = NULL;
    if (!sz_ca_get_prop(dev, sel, kAudioObjectPropertyScopeGlobal, &s, sizeof(s)) || !s) return;
    CFStringGetCString(s, buf, (CFIndex)cap, kCFStringEncodingUTF8);
    CFRelease(s);
}

uint32_t sz_ca_count_stream_channels(AudioObjectID dev, AudioObjectPropertyScope scope,
                                     sz_chan_map_t *map_out, uint32_t map_cap) {
    AudioObjectPropertyAddress a = {
        kAudioDevicePropertyStreamConfiguration, scope, kAudioObjectPropertyElementMain};
    UInt32 sz = 0;
    if (AudioObjectGetPropertyDataSize(dev, &a, 0, NULL, &sz) != noErr || sz < sizeof(AudioBufferList)) {
        return 0;
    }
    AudioBufferList *list = (AudioBufferList *)malloc(sz);
    if (!list) return 0;
    uint32_t total = 0;
    if (AudioObjectGetPropertyData(dev, &a, 0, NULL, &sz, list) == noErr) {
        for (UInt32 b = 0; b < list->mNumberBuffers; ++b) {
            const uint32_t nch = list->mBuffers[b].mNumberChannels;
            for (uint32_t c = 0; c < nch; ++c) {
                if (map_out && total < map_cap) map_out[total] = (sz_chan_map_t){b, c, nch};
                total += 1;
            }
        }
    }
    free(list);
    return total;
}

AudioObjectID sz_ca_find_device_by_uid(const char *uid) {
    if (!uid || uid[0] == '\0') return kAudioObjectUnknown;
    CFStringRef cf = CFStringCreateWithCString(NULL, uid, kCFStringEncodingUTF8);
    if (!cf) return kAudioObjectUnknown;
    AudioObjectPropertyAddress a = {
        kAudioHardwarePropertyTranslateUIDToDevice, kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain};
    AudioObjectID found = kAudioObjectUnknown;
    UInt32 sz = sizeof(found);
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &a, sizeof(cf), &cf, &sz, &found) != noErr) {
        found = kAudioObjectUnknown;
    }
    CFRelease(cf);
    return found;
}

bool sz_ca_get_channel_name(uint32_t device_id, bool is_input, uint32_t one_based_channel,
                            char *out_buf, uint32_t cap) {
    if (!out_buf || cap == 0 || one_based_channel == 0) return false;
    out_buf[0] = '\0';
    AudioObjectPropertyAddress a = {
        kAudioObjectPropertyElementName,
        is_input ? kAudioObjectPropertyScopeInput : kAudioObjectPropertyScopeOutput,
        one_based_channel};
    CFStringRef s = NULL;
    UInt32 sz = sizeof(s);
    if (AudioObjectGetPropertyData((AudioObjectID)device_id, &a, 0, NULL, &sz, &s) != noErr || !s) {
        return false;
    }
    const bool ok = CFStringGetCString(s, out_buf, (CFIndex)cap, kCFStringEncodingUTF8);
    CFRelease(s);
    return ok && out_buf[0] != '\0';
}

uint32_t sz_ca_list_devices(sz_ca_device_info_t *out_list, uint32_t max_count) {
    AudioObjectPropertyAddress a = {
        kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    UInt32 sz = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &a, 0, NULL, &sz) != noErr || sz == 0) {
        return 0;
    }
    const uint32_t n = sz / (uint32_t)sizeof(AudioObjectID);
    AudioObjectID *ids = (AudioObjectID *)malloc(sz);
    if (!ids) return 0;
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &a, 0, NULL, &sz, ids) != noErr) {
        free(ids);
        return 0;
    }
    AudioObjectID def_out = kAudioObjectUnknown;
    sz_ca_get_prop(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice,
                   kAudioObjectPropertyScopeGlobal, &def_out, sizeof(def_out));

    uint32_t written = 0;
    for (uint32_t i = 0; i < n && written < max_count; ++i) {
        char uid[256];
        get_device_str(ids[i], kAudioDevicePropertyDeviceUID, uid, sizeof(uid));
        if (strcmp(uid, SZ_DEVICE_UID) == 0) continue;
        const uint32_t out_ch =
            sz_ca_count_stream_channels(ids[i], kAudioObjectPropertyScopeOutput, NULL, 0);
        const uint32_t in_ch =
            sz_ca_count_stream_channels(ids[i], kAudioObjectPropertyScopeInput, NULL, 0);
        if (out_ch == 0 && in_ch == 0) continue;

        sz_ca_device_info_t *d = &out_list[written++];
        memset(d, 0, sizeof(*d));
        d->device_id = ids[i];
        d->output_channels = out_ch;
        d->input_channels = in_ch;
        strncpy(d->uid, uid, sizeof(d->uid) - 1);
        get_device_str(ids[i], kAudioObjectPropertyName, d->name, sizeof(d->name));
        sz_ca_get_prop(ids[i], kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal,
                       &d->nominal_sample_rate, sizeof(d->nominal_sample_rate));
        UInt32 transport = 0;
        sz_ca_get_prop(ids[i], kAudioDevicePropertyTransportType, kAudioObjectPropertyScopeGlobal,
                       &transport, sizeof(transport));
        d->is_built_in = (transport == kAudioDeviceTransportTypeBuiltIn) ? 1u : 0u;
        d->transport = transport;
        sz_ca_get_prop(ids[i], kAudioDevicePropertyDataSource, kAudioObjectPropertyScopeOutput,
                       &d->data_source, sizeof(d->data_source));
        d->is_default_output = (ids[i] == def_out) ? 1u : 0u;
    }
    free(ids);
    return written;
}

/* Process-wide device-list generation: bumped by HAL notifications so the UI re-enumerates
 * devices only when something changed instead of on every 20 Hz tick. */
static _Atomic(uint64_t) g_device_list_gen = 1;

static OSStatus ca_device_list_listener(AudioObjectID obj, UInt32 n_addrs,
                                        const AudioObjectPropertyAddress *addrs, void *ctx) {
    (void)obj; (void)n_addrs; (void)addrs; (void)ctx;
    atomic_fetch_add_explicit(&g_device_list_gen, 1u, memory_order_release);
    return noErr;
}

static void install_device_list_listeners(void) {
    const AudioObjectPropertySelector sels[2] = {
        kAudioHardwarePropertyDevices, kAudioHardwarePropertyDefaultOutputDevice};
    for (int i = 0; i < 2; ++i) {
        AudioObjectPropertyAddress a = {sels[i], kAudioObjectPropertyScopeGlobal,
                                        kAudioObjectPropertyElementMain};
        (void)AudioObjectAddPropertyListener(kAudioObjectSystemObject, &a, ca_device_list_listener, NULL);
    }
}

uint64_t sz_ca_device_list_generation(void) {
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    pthread_once(&once, install_device_list_listeners);
    return atomic_load_explicit(&g_device_list_gen, memory_order_acquire);
}

static uint32_t world_bits_for_addrs(UInt32 n_addrs, const AudioObjectPropertyAddress *addrs) {
    uint32_t bits = 0;
    for (UInt32 i = 0; i < n_addrs; ++i) {
        switch (addrs[i].mSelector) {
        case kAudioHardwarePropertyDevices:
            bits |= SZ_WORLD_EVT_DEVICES_CHANGED;
            break;
        case kAudioDevicePropertyDeviceIsAlive:
            bits |= SZ_WORLD_EVT_DEVICE_DIED;
            break;
        case kAudioDevicePropertyNominalSampleRate:
            bits |= SZ_WORLD_EVT_RATE_CHANGED;
            break;
        case kAudioHardwarePropertyDefaultOutputDevice:
            bits |= SZ_WORLD_EVT_DEFAULT_CHANGED;
            break;
        case kAudioDevicePropertyStreamConfiguration:
            bits |= SZ_WORLD_EVT_STREAM_CONFIG_CHANGED;
            break;
        default:
            break;
        }
    }
    return bits;
}

void sz_ca_install_listeners(sz_ca_session_t *s) {
    if (!s || s->listeners_installed) return;
    dispatch_queue_attr_t qattr = dispatch_queue_attr_make_with_qos_class(
        DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INTERACTIVE, 0);
    s->listener_queue = dispatch_queue_create("com.soundzero.ca.listeners", qattr);
    if (!s->listener_queue) return;
    s->listener_block = Block_copy(^(UInt32 n_addrs, const AudioObjectPropertyAddress *addrs) {
        const uint32_t bits = world_bits_for_addrs(n_addrs, addrs);
        if (bits != 0) {
            atomic_fetch_or_explicit(&s->world_event_flags, bits, memory_order_release);
        }
    });
    if (!s->listener_block) {
        dispatch_release(s->listener_queue);
        s->listener_queue = NULL;
        return;
    }
    const AudioObjectPropertySelector sys_sels[2] = {
        kAudioHardwarePropertyDevices, kAudioHardwarePropertyDefaultOutputDevice};
    for (int i = 0; i < 2; ++i) {
        AudioObjectPropertyAddress a = {sys_sels[i], kAudioObjectPropertyScopeGlobal,
                                        kAudioObjectPropertyElementMain};
        (void)AudioObjectAddPropertyListenerBlock(
            kAudioObjectSystemObject, &a, s->listener_queue, s->listener_block);
    }
    const AudioObjectPropertyAddress dev_addrs[4] = {
        {kAudioDevicePropertyDeviceIsAlive, kAudioObjectPropertyScopeGlobal,
         kAudioObjectPropertyElementMain},
        {kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal,
         kAudioObjectPropertyElementMain},
        {kAudioDevicePropertyStreamConfiguration, kAudioObjectPropertyScopeOutput,
         kAudioObjectPropertyElementMain},
        {kAudioDevicePropertyStreamConfiguration, kAudioObjectPropertyScopeInput,
         kAudioObjectPropertyElementMain},
    };
    for (int i = 0; i < 4; ++i) {
        (void)AudioObjectAddPropertyListenerBlock(
            s->device_id, &dev_addrs[i], s->listener_queue, s->listener_block);
    }
    s->virtual_device_id = sz_ca_find_device_by_uid(SZ_DEVICE_UID);
    if (s->virtual_device_id != kAudioObjectUnknown) {
        s->volume_listener_block =
            Block_copy(^(UInt32 n_addrs, const AudioObjectPropertyAddress *addrs) {
                (void)n_addrs;
                (void)addrs;
                sz_ca_forward_key_volume_now(s);
            });
        if (s->volume_listener_block) {
            AudioObjectPropertyAddress va = {kAudioDevicePropertyVolumeScalar,
                                             kAudioObjectPropertyScopeOutput,
                                             kAudioObjectPropertyElementMain};
            (void)AudioObjectAddPropertyListenerBlock(
                s->virtual_device_id, &va, s->listener_queue, s->volume_listener_block);
        }
    }
    s->listeners_installed = true;
}

void sz_ca_remove_listeners(sz_ca_session_t *s) {
    if (!s || !s->listeners_installed) return;
    const AudioObjectPropertySelector sys_sels[2] = {
        kAudioHardwarePropertyDevices, kAudioHardwarePropertyDefaultOutputDevice};
    for (int i = 0; i < 2; ++i) {
        AudioObjectPropertyAddress a = {sys_sels[i], kAudioObjectPropertyScopeGlobal,
                                        kAudioObjectPropertyElementMain};
        (void)AudioObjectRemovePropertyListenerBlock(
            kAudioObjectSystemObject, &a, s->listener_queue, s->listener_block);
    }
    const AudioObjectPropertyAddress dev_addrs[4] = {
        {kAudioDevicePropertyDeviceIsAlive, kAudioObjectPropertyScopeGlobal,
         kAudioObjectPropertyElementMain},
        {kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal,
         kAudioObjectPropertyElementMain},
        {kAudioDevicePropertyStreamConfiguration, kAudioObjectPropertyScopeOutput,
         kAudioObjectPropertyElementMain},
        {kAudioDevicePropertyStreamConfiguration, kAudioObjectPropertyScopeInput,
         kAudioObjectPropertyElementMain},
    };
    for (int i = 0; i < 4; ++i) {
        (void)AudioObjectRemovePropertyListenerBlock(
            s->device_id, &dev_addrs[i], s->listener_queue, s->listener_block);
    }
    if (s->virtual_device_id != kAudioObjectUnknown && s->volume_listener_block) {
        AudioObjectPropertyAddress va = {kAudioDevicePropertyVolumeScalar,
                                         kAudioObjectPropertyScopeOutput,
                                         kAudioObjectPropertyElementMain};
        (void)AudioObjectRemovePropertyListenerBlock(
            s->virtual_device_id, &va, s->listener_queue, s->volume_listener_block);
    }
    /* Drain any in-flight/queued listener invocations on the serial queue before `free(s)`. */
    if (s->listener_queue) {
        dispatch_sync(s->listener_queue, ^{});
        dispatch_release(s->listener_queue);
        s->listener_queue = NULL;
    }
    if (s->volume_listener_block) {
        Block_release(s->volume_listener_block);
        s->volume_listener_block = NULL;
    }
    s->virtual_device_id = kAudioObjectUnknown;
    if (s->listener_block) {
        Block_release(s->listener_block);
        s->listener_block = NULL;
    }
    s->listeners_installed = false;
}

static bool device_is_alive(AudioObjectID dev) {
    if (dev == kAudioObjectUnknown) return false;
    UInt32 alive = 0;
    return sz_ca_get_prop(dev, kAudioDevicePropertyDeviceIsAlive, kAudioObjectPropertyScopeGlobal,
                          &alive, sizeof(alive)) &&
           alive != 0;
}

bool sz_ca_session_claim_system_output(sz_ca_session_t *s) {
    if (!s || !sz_ca_is_virtual_device_visible()) return false;
    const AudioObjectID drv = sz_ca_find_device_by_uid(SZ_DEVICE_UID);
    if (drv == kAudioObjectUnknown) return false;
    AudioObjectID prev_out = kAudioObjectUnknown;
    AudioObjectID prev_sys = kAudioObjectUnknown;
    sz_ca_get_prop(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice,
                   kAudioObjectPropertyScopeGlobal, &prev_out, sizeof(prev_out));
    sz_ca_get_prop(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultSystemOutputDevice,
                   kAudioObjectPropertyScopeGlobal, &prev_sys, sizeof(prev_sys));
    if (prev_out != drv) s->previous_default_output = prev_out;
    if (prev_sys != drv) s->previous_default_system_output = prev_sys;

    const AudioObjectPropertySelector sels[2] = {
        kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyDefaultSystemOutputDevice};
    bool any_claimed = false;
    bool all_ok = true;
    for (int i = 0; i < 2; ++i) {
        AudioObjectPropertyAddress a = {sels[i], kAudioObjectPropertyScopeGlobal,
                                        kAudioObjectPropertyElementMain};
        const bool set_ok =
            AudioObjectSetPropertyData(kAudioObjectSystemObject, &a, 0, NULL, sizeof(drv), &drv) ==
            noErr;
        any_claimed = any_claimed || set_ok;
        all_ok = all_ok && set_ok;
    }
    if (any_claimed) s->claimed_default_output = true;
    return all_ok;
}

static void restore_if_still_sz(AudioObjectPropertySelector sel, AudioObjectID drv,
                                AudioObjectID saved, AudioObjectID fallback) {
    AudioObjectID cur = kAudioObjectUnknown;
    if (!sz_ca_get_prop(kAudioObjectSystemObject, sel, kAudioObjectPropertyScopeGlobal, &cur,
                        sizeof(cur)) ||
        cur != drv) {
        return; /* user already switched macOS output away from Sound Zero */
    }
    AudioObjectID target = device_is_alive(saved) ? saved : fallback;
    if (!device_is_alive(target)) return;
    AudioObjectPropertyAddress a = {sel, kAudioObjectPropertyScopeGlobal,
                                    kAudioObjectPropertyElementMain};
    (void)AudioObjectSetPropertyData(kAudioObjectSystemObject, &a, 0, NULL, sizeof(target), &target);
}

void sz_ca_session_restore_system_output(sz_ca_session_t *s) {
    if (!s || !s->claimed_default_output) return;
    const AudioObjectID drv = sz_ca_find_device_by_uid(SZ_DEVICE_UID);
    if (drv != kAudioObjectUnknown) {
        restore_if_still_sz(kAudioHardwarePropertyDefaultOutputDevice, drv,
                            s->previous_default_output, s->device_id);
        restore_if_still_sz(kAudioHardwarePropertyDefaultSystemOutputDevice, drv,
                            s->previous_default_system_output, s->device_id);
    }
    s->claimed_default_output = false;
}

void sz_ca_session_disarm_restore(sz_ca_session_t *s) {
    if (s) s->claimed_default_output = false;
}

bool sz_ca_is_default_output_sound_zero(void) {
    const AudioObjectID drv = sz_ca_find_device_by_uid(SZ_DEVICE_UID);
    if (drv == kAudioObjectUnknown) return false;
    AudioObjectID cur = kAudioObjectUnknown;
    return sz_ca_get_prop(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice,
                          kAudioObjectPropertyScopeGlobal, &cur, sizeof(cur)) &&
           cur == drv;
}

bool sz_ca_is_virtual_device_visible(void) {
    const AudioObjectID drv = sz_ca_find_device_by_uid(SZ_DEVICE_UID);
    if (drv == kAudioObjectUnknown) return false;
    UInt32 hidden = 1;
    return sz_ca_get_prop(drv, kAudioDevicePropertyIsHidden, kAudioObjectPropertyScopeGlobal,
                          &hidden, sizeof(hidden)) &&
           hidden == 0;
}
