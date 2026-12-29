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

void sz_ca_map_outputs(sz_ca_session_t *s) {
    s->out_map_count = sz_ca_count_stream_channels(s->device_id, kAudioObjectPropertyScopeOutput,
                                                   s->out_map, SZ_MAX_OUT_CHANNELS);
    if (s->out_map_count > SZ_MAX_OUT_CHANNELS) s->out_map_count = SZ_MAX_OUT_CHANNELS;
    s->mono_output = s->out_map_count == 1;
    if (s->mono_output) s->out_map[s->out_map_count++] = s->out_map[0];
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

bool sz_ca_default_input_uid(char *out_buf, uint32_t cap) {
    AudioObjectID dev = kAudioObjectUnknown;
    if (!sz_ca_get_prop(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultInputDevice,
                        kAudioObjectPropertyScopeGlobal, &dev, sizeof(dev)) ||
        dev == kAudioObjectUnknown) {
        return false;
    }
    get_device_str(dev, kAudioDevicePropertyDeviceUID, out_buf, cap);
    return out_buf[0] != '\0';
}

bool sz_ca_set_default_input(const char *uid) {
    const AudioObjectID dev = sz_ca_find_device_by_uid(uid);
    if (dev == kAudioObjectUnknown) return false;
    const AudioObjectPropertyAddress a = {kAudioHardwarePropertyDefaultInputDevice,
                                          kAudioObjectPropertyScopeGlobal,
                                          kAudioObjectPropertyElementMain};
    return AudioObjectSetPropertyData(kAudioObjectSystemObject, &a, 0, NULL, sizeof(dev), &dev) == noErr;
}

/* Bumped when a listed device changes in a way the UI shows. Separate from the device-list
 * generation, which resets the open-retry backoff: opening a device can change its rate. */
static _Atomic(uint64_t) g_device_details_gen = 0;

static OSStatus ca_device_details_listener(AudioObjectID obj, UInt32 n_addrs,
                                           const AudioObjectPropertyAddress *addrs, void *ctx) {
    (void)obj; (void)n_addrs; (void)addrs; (void)ctx;
    atomic_fetch_add_explicit(&g_device_details_gen, 1u, memory_order_release);
    return noErr;
}

uint64_t sz_ca_device_details_generation(void) {
    return atomic_load_explicit(&g_device_details_gen, memory_order_acquire);
}

/* Watches every device in `ids` once. A device that left took its listeners with it. */
static void watch_devices(const AudioObjectID *ids, uint32_t n) {
    enum { MAX_WATCHED = 64 };
    static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
    static AudioObjectID watched[MAX_WATCHED];
    static uint32_t watched_count = 0;
    const AudioObjectPropertyAddress details[] = {
        {kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain},
        {kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal,
         kAudioObjectPropertyElementMain},
        {kAudioDevicePropertyStreamConfiguration, kAudioObjectPropertyScopeWildcard,
         kAudioObjectPropertyElementMain},
        {kAudioDevicePropertyDataSource, kAudioObjectPropertyScopeOutput,
         kAudioObjectPropertyElementMain},
        {kAudioObjectPropertyElementName, kAudioObjectPropertyScopeWildcard,
         kAudioObjectPropertyElementWildcard},
        {SZ_PROP_EAR_PRIMARY, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain},
        {SZ_PROP_EAR_SECONDARY, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain},
    };
    if (n > MAX_WATCHED) n = MAX_WATCHED;
    pthread_mutex_lock(&lock);
    for (uint32_t i = 0; i < n; ++i) {
        bool known = false;
        for (uint32_t w = 0; w < watched_count; ++w) known = known || watched[w] == ids[i];
        for (size_t p = 0; !known && p < sizeof(details) / sizeof(details[0]); ++p) {
            (void)AudioObjectAddPropertyListener(ids[i], &details[p], ca_device_details_listener, NULL);
        }
    }
    memcpy(watched, ids, n * sizeof(*ids));
    watched_count = n;
    pthread_mutex_unlock(&lock);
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
    watch_devices(ids, sz / (uint32_t)sizeof(AudioObjectID)); /* before reading: miss no change */
    AudioObjectID def_out = kAudioObjectUnknown;
    sz_ca_get_prop(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice,
                   kAudioObjectPropertyScopeGlobal, &def_out, sizeof(def_out));

    uint32_t written = 0;
    for (uint32_t i = 0; i < n && written < max_count; ++i) {
        char uid[256];
        get_device_str(ids[i], kAudioDevicePropertyDeviceUID, uid, sizeof(uid));
        if (strcmp(uid, SZ_DEVICE_UID) == 0 || strcmp(uid, SZ_INPUT_DEVICE_UID) == 0) continue;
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
    /* The default input must not reset the open-retry backoff, so it counts as a detail. */
    const AudioObjectPropertyAddress input = {kAudioHardwarePropertyDefaultInputDevice,
                                              kAudioObjectPropertyScopeGlobal,
                                              kAudioObjectPropertyElementMain};
    (void)AudioObjectAddPropertyListener(kAudioObjectSystemObject, &input, ca_device_details_listener, NULL);
}

uint64_t sz_ca_device_list_generation(void) {
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    pthread_once(&once, install_device_list_listeners);
    return atomic_load_explicit(&g_device_list_gen, memory_order_acquire);
}

static bool device_is_alive(AudioObjectID dev) {
    if (dev == kAudioObjectUnknown) return false;
    UInt32 alive = 0;
    return sz_ca_get_prop(dev, kAudioDevicePropertyDeviceIsAlive, kAudioObjectPropertyScopeGlobal,
                          &alive, sizeof(alive)) &&
           alive != 0;
}

bool sz_ca_session_claim_system_output(sz_ca_session_t *s, const uint32_t *saved) {
    if (!s || !sz_ca_is_virtual_device_visible()) return false;
    const AudioObjectID drv = sz_ca_find_device_by_uid(SZ_DEVICE_UID);
    if (drv == kAudioObjectUnknown) return false;
    AudioObjectID prev_out = kAudioObjectUnknown;
    AudioObjectID prev_sys = kAudioObjectUnknown;
    sz_ca_get_prop(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice,
                   kAudioObjectPropertyScopeGlobal, &prev_out, sizeof(prev_out));
    sz_ca_get_prop(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultSystemOutputDevice,
                   kAudioObjectPropertyScopeGlobal, &prev_sys, sizeof(prev_sys));
    if (!s->previous_default_output) s->previous_default_output = saved[0];
    if (!s->previous_default_system_output) s->previous_default_system_output = saved[1];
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

void sz_ca_session_disarm_restore(sz_ca_session_t *s, uint32_t *saved) {
    saved[0] = s->previous_default_output;
    saved[1] = s->previous_default_system_output;
    s->claimed_default_output = false;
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
