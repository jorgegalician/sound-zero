/*
 * Unit tests of the Sound Zero input device (D56): its properties and when it is visible.
 * Included by `test_driver_units.c`, which owns the mock host and the helpers used here.
 */
#pragma once

static UInt32 get_u32(AudioObjectID obj, AudioObjectPropertySelector sel, AudioObjectPropertyScope scope) {
    const AudioObjectPropertyAddress a = {sel, scope, kAudioObjectPropertyElementMain};
    UInt32 v = 99, sz = 0;
    assert(sz_get_property(obj, &a, 0, NULL, (sz_prop_out_t){sizeof(v), &v, &sz}) == kAudioHardwareNoError);
    return v;
}

/* The input device (D56): input side only, no controls, 16 channels at the hardware's rate. */
static void test_input_device_props(void) {
    const AudioObjectPropertyScope in = kAudioObjectPropertyScopeInput, any = kAudioObjectPropertyScopeGlobal;
    UInt32 sz = 0;
    AudioObjectID devs[4] = {0};
    AudioObjectPropertyAddress a = {kAudioPlugInPropertyDeviceList, any, kAudioObjectPropertyElementMain};
    assert(sz_get_property(SZ_OBJ_PLUGIN, &a, 0, NULL, (sz_prop_out_t){sizeof(devs), devs, &sz}) == noErr);
    assert(sz == 2 * sizeof(devs[0]) && devs[0] == SZ_OBJ_DEVICE && devs[1] == SZ_OBJ_INPUT_DEVICE);
    const char *uids[] = {SZ_DEVICE_UID, SZ_INPUT_DEVICE_UID};
    for (int i = 0; i < 2; ++i) {
        CFStringRef uid = CFStringCreateWithCString(NULL, uids[i], kCFStringEncodingUTF8);
        AudioObjectID found = 0;
        a.mSelector = kAudioPlugInPropertyTranslateUIDToDevice;
        assert(sz_get_property(SZ_OBJ_PLUGIN, &a, sizeof(uid), &uid, (sz_prop_out_t){sizeof(found), &found, &sz}) == noErr);
        assert(found == devs[i]);
        CFRelease(uid);
    }
    a = (AudioObjectPropertyAddress){kAudioDevicePropertyStreams, kAudioObjectPropertyScopeOutput, 0};
    assert(sz_get_property(SZ_OBJ_INPUT_DEVICE, &a, 0, NULL, (sz_prop_out_t){0, NULL, &sz}) == noErr && sz == 0);
    assert(get_u32(SZ_OBJ_INPUT_DEVICE, kAudioDevicePropertyStreams, in) == SZ_OBJ_INPUT_STREAM);
    a.mSelector = kAudioObjectPropertyControlList;
    assert(sz_get_property(SZ_OBJ_INPUT_DEVICE, &a, 0, NULL, (sz_prop_out_t){0, NULL, &sz}) == noErr && sz == 0);
    assert(get_u32(SZ_OBJ_INPUT_STREAM, kAudioStreamPropertyDirection, any) == 1);
    assert(get_u32(SZ_OBJ_STREAM, kAudioStreamPropertyDirection, any) == 0);
    assert(get_u32(SZ_OBJ_INPUT_STREAM, kAudioObjectPropertyOwner, any) == SZ_OBJ_INPUT_DEVICE);
    assert(get_u32(SZ_OBJ_INPUT_DEVICE, kAudioDevicePropertyDeviceCanBeDefaultSystemDevice, in) == 0);
    atomic_store(&g_input_rate, 96000.0);
    AudioStreamBasicDescription f = {0};
    a = (AudioObjectPropertyAddress){kAudioStreamPropertyVirtualFormat, any, 0};
    assert(sz_get_property(SZ_OBJ_INPUT_STREAM, &a, 0, NULL, (sz_prop_out_t){sizeof(f), &f, &sz}) == noErr);
    assert(f.mChannelsPerFrame == SZ_INPUT_CHANNELS && f.mSampleRate == 96000.0 &&
           f.mBytesPerFrame == SZ_INPUT_CHANNELS * sizeof(float));
    assert(sz_get_property(SZ_OBJ_STREAM, &a, 0, NULL, (sz_prop_out_t){sizeof(f), &f, &sz}) == noErr);
    assert(f.mChannelsPerFrame == SZ_CHANNELS && f.mSampleRate == 48000.0);
    atomic_store(&g_input_rate, 48000.0);
}

/* Shown only while the app captures inputs. It outlives a reopen, never a crash or quit for long. */
static void test_input_device_visibility(void) {
    sz_shared_block_t *blk = calloc(1, sizeof(*blk));
    assert(blk != NULL);
    uint32_t old_slot = 0;
    (void)sz_block_swap_begin(&g_blocks, blk, &old_slot);
    blk->app.app_pulse_ticks = blk->app.clock_heartbeat_ticks = mach_absolute_time();
    sz_update_visibility();
    assert(!atomic_load(&g_hidden) && atomic_load(&g_input_hidden));
    blk->app.input_active = 1;
    reset_notifications();
    sz_update_visibility();
    assert(!atomic_load(&g_input_hidden));
    assert(notified(SZ_OBJ_INPUT_DEVICE, kAudioDevicePropertyIsHidden));
    assert(get_u32(SZ_OBJ_INPUT_DEVICE, kAudioDevicePropertyDeviceCanBeDefaultDevice, kAudioObjectPropertyScopeInput) == 1);
    (void)sz_block_swap_begin(&g_blocks, NULL, &old_slot);
    sz_update_visibility();
    assert(atomic_load(&g_hidden) && !atomic_load(&g_input_hidden));
    usleep((useconds_t)(SZ_HEARTBEAT_TIMEOUT_MS + 50) * 1000u);
    sz_update_visibility();
    assert(atomic_load(&g_input_hidden));
    assert(get_u32(SZ_OBJ_INPUT_DEVICE, kAudioDevicePropertyDeviceCanBeDefaultDevice, kAudioObjectPropertyScopeInput) == 0);
    free(blk);
}
