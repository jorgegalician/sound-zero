/* Drives the production Mute-key path (`sz_ca_volume.c`) and the production RT ramp
 * (`sz_ca_ring.h`) against a fake output device, while a "UI tick" polls as fast as it can.
 * A tick must never cancel a fade the listener queue started (D31). */
#include "driver_internal.h"
#include "sz_ca_bridge.h"

#include <assert.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static OSStatus fake_set(AudioObjectID id, const AudioObjectPropertyAddress *a, UInt32 qn,
                         const void *q, UInt32 size, const void *data);
static OSStatus fake_get(AudioObjectID id, const AudioObjectPropertyAddress *a, UInt32 qn,
                         const void *q, UInt32 *size, void *data);
#define AudioObjectSetPropertyData fake_set
#define AudioObjectGetPropertyData fake_get
#include "../../crates/sz-coreaudio/csrc/sz_ca_volume.c"
#undef AudioObjectSetPropertyData
#undef AudioObjectGetPropertyData
#include "sz_ca_ring.h"

static sz_ca_session_t session;
static sz_shared_block_t block;
static _Atomic uint32_t hw_muted, reject_writes, running = 1, listener_busy;
static _Atomic uint32_t audible_cuts, writes;
static _Atomic float last_gain = 1.0f;

bool sz_ca_get_prop(AudioObjectID id, AudioObjectPropertySelector sel, AudioObjectPropertyScope scope,
                    void *out, UInt32 size) {
    (void)id, (void)sel, (void)scope, (void)out, (void)size;
    return false;
}

static OSStatus fake_set(AudioObjectID id, const AudioObjectPropertyAddress *a, UInt32 qn,
                         const void *q, UInt32 size, const void *data) {
    (void)id, (void)a, (void)qn, (void)q, (void)size;
    if (reject_writes) return kAudioHardwareUnspecifiedError;
    const UInt32 next = *(const UInt32 *)data;
    if (next != hw_muted && last_gain > 0.0f) ++audible_cuts;
    hw_muted = next;
    ++writes;
    return noErr;
}

static OSStatus fake_get(AudioObjectID id, const AudioObjectPropertyAddress *a, UInt32 qn,
                         const void *q, UInt32 *size, void *data) {
    (void)id, (void)a, (void)qn, (void)q, (void)size;
    *(UInt32 *)data = hw_muted;
    return noErr;
}

static void *audio_thread(void *arg) {
    (void)arg;
    while (running) {
        for (uint32_t f = 0; f < 64; ++f) session.out_planar[0][f] = 1.0f;
        apply_mute_ramp(&session, 64);
        last_gain = session.out_planar[0][63];
        atomic_fetch_add(&session.callbacks, 1u);
        usleep(1000);
    }
    return NULL;
}

static void *listener_thread(void *arg) {
    (void)arg;
    sz_ca_forward_key_mute_now(&session);
    listener_busy = 0;
    return NULL;
}

/* One key press with the tick hammering throughout. Returns the last state the tick reported. */
static bool press(uint32_t muted, uint32_t *busy_ticks) {
    pthread_t t;
    block.driver.mute_value = muted;
    listener_busy = 1;
    ++block.driver.mute_seq;
    assert(pthread_create(&t, NULL, listener_thread, NULL) == 0);
    usleep(500); /* let the listener claim the press; either thread may, both must be clickless */
    bool now = false;
    while (listener_busy) {
        if (sz_ca_session_sync_mute(&session, 0, 1, false, &now) == SZ_MUTE_BUSY) ++*busy_ticks;
        usleep(100);
    }
    assert(pthread_join(t, NULL) == 0);
    (void)sz_ca_session_sync_mute(&session, 0, 1, false, &now);
    return now;
}

int main(void) {
    session.block = &block;
    session.sample_rate = 48000;
    session.out_map_count = 1;
    session.rt_mute_phase = 1.0f;
    sz_ca_session_configure_mute(&session, 0, 1);
    pthread_t audio;
    assert(pthread_create(&audio, NULL, audio_thread, NULL) == 0);
    usleep(5000);

    uint32_t busy = 0;
    for (int i = 0; i < 20; ++i) {
        assert(press(1, &busy) && hw_muted == 1 && session.rt_mute_target == 1);
        assert(!press(0, &busy) && hw_muted == 0 && session.rt_mute_target == 0);
        usleep(20000); /* fade back to unity before the next press */
        assert(last_gain == 1.0f);
    }
    assert(busy > 0);         /* the tick really did overlap transitions */
    assert(audible_cuts == 0); /* and the hardware only ever switched on silence */
    assert(writes == 40);

    /* A rejected write must report the real state and not leave the output silent. */
    reject_writes = 1;
    assert(!press(1, &busy) && session.rt_mute_target == 0);
    reject_writes = 0;

    /* A press the listener never saw is applied by the tick itself. */
    bool now = false;
    block.driver.mute_value = 1;
    ++block.driver.mute_seq;
    assert(sz_ca_session_sync_mute(&session, 0, 1, true, &now) == SZ_MUTE_WRITTEN && now);
    assert(sz_ca_session_sync_mute(&session, 0, 1, true, &now) == SZ_MUTE_SETTLING);
    assert(sz_ca_session_sync_mute(&session, 0, 1, false, &now) == SZ_MUTE_MIRRORED && now);
    assert(sz_ca_session_sync_mute(&session, 0, 0, false, &now) == SZ_MUTE_NONE);

    running = 0;
    assert(pthread_join(audio, NULL) == 0);
    puts("mute race: 40 key presses under a hammering tick, no audible hardware cut");
    return 0;
}
