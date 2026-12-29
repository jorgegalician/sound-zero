/*
 * Sound Zero: which earbuds of a headset are worn, and Pause/Play for the now-playing app (D59).
 * Both use private Apple interfaces. Where one is missing, nothing happens.
 * Thread: Main thread; commands are sent from a serial queue because the first one loads a framework.
 */
#include "sz_ca_bridge.h"

#include <dispatch/dispatch.h>
#include <dlfcn.h>

int32_t sz_ca_worn_earbuds(const char *uid);
void sz_ca_send_media_command(bool play);

enum { EAR_DETECTION_ON = 'iede', EAR_STATUS_BOTH = 'iesb', IN_EAR = 1 };

/* 0 to 2 worn, -1 when the device cannot tell or ear detection is off, -2 when it is gone. */
int32_t sz_ca_worn_earbuds(const char *uid) {
    const AudioObjectID dev = sz_ca_find_device_by_uid(uid);
    if (dev == kAudioObjectUnknown) return -2;
    UInt32 on = 0, buds[2] = {0, 0};
    if (!sz_ca_get_prop(dev, EAR_DETECTION_ON, kAudioObjectPropertyScopeGlobal, &on, sizeof(on)) || !on ||
        !sz_ca_get_prop(dev, EAR_STATUS_BOTH, kAudioObjectPropertyScopeGlobal, buds, sizeof(buds))) {
        return -1;
    }
    return (buds[0] == IN_EAR) + (buds[1] == IN_EAR);
}

static void send_media_command(void *play) {
    static bool (*send)(uint32_t, CFDictionaryRef) = NULL;
    static CFStringRef const *not_in_call = NULL;
    if (!send) {
        void *lib = dlopen("/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote", RTLD_LAZY);
        if (!lib) return;
        *(void **)&send = dlsym(lib, "MRMediaRemoteSendCommand");
        not_in_call = (CFStringRef const *)dlsym(lib, "kMRMediaRemoteOptionAlwaysIgnoreDuringCall");
        if (!send) return;
    }
    enum { MR_PLAY = 0, MR_PAUSE = 1 };
    CFDictionaryRef options = NULL;
    if (play && not_in_call && *not_in_call) {
        const void *key = *not_in_call, *value = kCFBooleanTrue;
        options = CFDictionaryCreate(NULL, &key, &value, 1, &kCFTypeDictionaryKeyCallBacks,
                                     &kCFTypeDictionaryValueCallBacks);
    }
    (void)send(play ? MR_PLAY : MR_PAUSE, options);
    if (options) CFRelease(options);
}

void sz_ca_send_media_command(bool play) {
    static dispatch_queue_t queue;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ queue = dispatch_queue_create("com.soundzero.media", DISPATCH_QUEUE_SERIAL); });
    dispatch_async_f(queue, play ? (void *)1 : NULL, send_media_command);
}
