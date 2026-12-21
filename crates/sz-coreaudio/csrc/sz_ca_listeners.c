/* Property callbacks only publish flags. Control-thread polling reads changed values. */
#include "sz_ca_bridge.h"
#include <Block.h>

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
        case kAudioDevicePropertyBufferFrameSize:
        case kAudioDevicePropertyLatency:
        case kAudioDevicePropertySafetyOffset:
            bits |= SZ_WORLD_EVT_TIMING_CHANGED;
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

static const AudioObjectPropertyAddress dev_addrs[8] = {
        {kAudioDevicePropertyBufferFrameSize, kAudioObjectPropertyScopeGlobal, 0},
        {kAudioDeviceProcessorOverload, kAudioObjectPropertyScopeGlobal, 0},
        {kAudioDevicePropertyLatency, kAudioObjectPropertyScopeOutput, 0},
        {kAudioDevicePropertySafetyOffset, kAudioObjectPropertyScopeOutput, 0},
        {kAudioDevicePropertyDeviceIsAlive, kAudioObjectPropertyScopeGlobal,
         kAudioObjectPropertyElementMain},
        {kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal,
         kAudioObjectPropertyElementMain},
        {kAudioDevicePropertyStreamConfiguration, kAudioObjectPropertyScopeOutput,
         kAudioObjectPropertyElementMain},
        {kAudioDevicePropertyStreamConfiguration, kAudioObjectPropertyScopeInput,
         kAudioObjectPropertyElementMain},
    };

static const AudioObjectPropertyAddress overload_addr = {
    kAudioDeviceProcessorOverload, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};

void sz_ca_install_listeners(sz_ca_session_t *s) {
    if (!s || s->listeners_installed) return;
    dispatch_queue_attr_t qattr = dispatch_queue_attr_make_with_qos_class(
        DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INTERACTIVE, 0);
    s->listener_queue = dispatch_queue_create("com.soundzero.ca.listeners", qattr);
    if (!s->listener_queue) return;
    s->listener_block = Block_copy(^(UInt32 n_addrs, const AudioObjectPropertyAddress *addrs) {
        for (UInt32 i = 0; i < n_addrs; ++i)
            if (addrs[i].mSelector == kAudioDeviceProcessorOverload) atomic_fetch_add(&s->overloads, 1);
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
    for (int i = 0; i < 8; ++i) {
        (void)AudioObjectAddPropertyListenerBlock(
            s->device_id, &dev_addrs[i], s->listener_queue, s->listener_block);
    }
    s->virtual_device_id = sz_ca_find_device_by_uid(SZ_DEVICE_UID);
    if (s->virtual_device_id != kAudioObjectUnknown) {
        s->virtual_overload_block = Block_copy(^(UInt32 count, const AudioObjectPropertyAddress *addrs) {
            (void)addrs;
            atomic_fetch_add_explicit(&s->virtual_overloads, count, memory_order_relaxed);
        });
        if (s->virtual_overload_block &&
            AudioObjectAddPropertyListenerBlock(s->virtual_device_id, &overload_addr,
                                                 s->listener_queue, s->virtual_overload_block) != noErr) {
            Block_release(s->virtual_overload_block);
            s->virtual_overload_block = NULL;
        }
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
        s->mute_listener_block =
            Block_copy(^(UInt32 n_addrs, const AudioObjectPropertyAddress *addrs) {
                (void)n_addrs;
                (void)addrs;
                sz_ca_forward_key_mute_now(s);
            });
        if (s->mute_listener_block) {
            AudioObjectPropertyAddress ma = {kAudioDevicePropertyMute,
                                             kAudioObjectPropertyScopeOutput,
                                             kAudioObjectPropertyElementMain};
            (void)AudioObjectAddPropertyListenerBlock(
                s->virtual_device_id, &ma, s->listener_queue, s->mute_listener_block);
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
    for (int i = 0; i < 8; ++i) {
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
    if (s->virtual_device_id != kAudioObjectUnknown && s->mute_listener_block) {
        AudioObjectPropertyAddress ma = {kAudioDevicePropertyMute,
                                         kAudioObjectPropertyScopeOutput,
                                         kAudioObjectPropertyElementMain};
        (void)AudioObjectRemovePropertyListenerBlock(
            s->virtual_device_id, &ma, s->listener_queue, s->mute_listener_block);
    }
    if (s->virtual_overload_block)
        (void)AudioObjectRemovePropertyListenerBlock(s->virtual_device_id, &overload_addr,
                                                      s->listener_queue, s->virtual_overload_block);
    /* Drain any in-flight/queued listener invocations on the serial queue before `free(s)`. */
    if (s->listener_queue) {
        dispatch_sync(s->listener_queue, ^{});
        dispatch_release(s->listener_queue);
        s->listener_queue = NULL;
    }
    if (s->virtual_overload_block) {
        Block_release(s->virtual_overload_block);
        s->virtual_overload_block = NULL;
    }
    if (s->volume_listener_block) {
        Block_release(s->volume_listener_block);
        s->volume_listener_block = NULL;
    }
    if (s->mute_listener_block) {
        Block_release(s->mute_listener_block);
        s->mute_listener_block = NULL;
    }
    s->virtual_device_id = kAudioObjectUnknown;
    if (s->listener_block) {
        Block_release(s->listener_block);
        s->listener_block = NULL;
    }
    s->listeners_installed = false;
}

/* HAL may reannounce unchanged properties. Avoid reopening on every notification.
 * Device latency affects the report only and can change during wireless playback. */
uint32_t sz_ca_session_take_world_events(sz_ca_session_t *s) {
    if (!s) return 0;
    uint32_t flags = atomic_exchange(&s->world_event_flags, 0);
    if (flags & SZ_WORLD_EVT_TIMING_CHANGED) {
        UInt32 buf = 0, latency = 0, safety = 0;
        if (sz_ca_get_prop(s->device_id, kAudioDevicePropertyBufferFrameSize,
                           kAudioObjectPropertyScopeGlobal, &buf, sizeof(buf)) && buf != s->buffer_frames)
            flags |= SZ_WORLD_EVT_STREAM_CONFIG_CHANGED;
        if (sz_ca_get_prop(s->device_id, kAudioDevicePropertyLatency, kAudioObjectPropertyScopeOutput,
                           &latency, sizeof(latency)) &&
            sz_ca_get_prop(s->device_id, kAudioDevicePropertySafetyOffset, kAudioObjectPropertyScopeOutput,
                           &safety, sizeof(safety))) {
            s->hw_latency_frames = latency + safety;
            s->hw_safety_frames = safety;
            sz_ca_session_set_plugin_latency(s, (uint32_t)atomic_load(&s->plugin_latency_frames));
        }
    }
    return flags;
}
