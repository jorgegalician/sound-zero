/*
 * Sound Zero — Opens a microphone beside the playing device and hands it to a session (D58).
 * Thread: Main thread for control; `mic_io_proc` runs on the microphone's own audio thread.
 */

#include "sz_ca_mic.h"

#include <mach/mach_time.h>
#include <stdlib.h>
#include <unistd.h>

static OSStatus mic_io_proc(AudioObjectID dev, const AudioTimeStamp *now, const AudioBufferList *in,
                            const AudioTimeStamp *in_time, AudioBufferList *out,
                            const AudioTimeStamp *out_time, void *ctx) {
    (void)dev; (void)now; (void)out_time;
    sz_ca_mic_t *m = (sz_ca_mic_t *)ctx;
    /* An interface has outputs too; this one only listens. */
    for (UInt32 i = 0; out && i < out->mNumberBuffers; ++i) {
        if (out->mBuffers[i].mData) memset(out->mBuffers[i].mData, 0, out->mBuffers[i].mDataByteSize);
    }
    const bool timed = in_time && (in_time->mFlags & kAudioTimeStampHostTimeValid) && in_time->mHostTime;
    uint32_t frames = 0;
    if (in && m->left < m->channels && m->map[m->left].buffer_idx < in->mNumberBuffers && m->map[m->left].stride)
        frames = in->mBuffers[m->map[m->left].buffer_idx].mDataByteSize /
                 ((uint32_t)sizeof(float) * m->map[m->left].stride);
    const uint64_t span = (uint64_t)(frames / m->rate * m->ticks_per_sec);
    mic_write(m, in, timed ? in_time->mHostTime + span : mach_absolute_time());
    return noErr;
}

int32_t sz_ca_mic_start(const char *device_uid, uint16_t left, sz_ca_mic_t **out_mic) {
    const AudioObjectID dev = sz_ca_find_device_by_uid(device_uid);
    if (dev == kAudioObjectUnknown) return -10;
    sz_ca_mic_t *m = (sz_ca_mic_t *)calloc(1, sizeof(*m));
    if (!m) return -3;
    m->device_id = dev;
    m->left = left;
    m->channels = sz_ca_count_stream_channels(dev, kAudioObjectPropertyScopeInput, m->map, SZ_MAX_IN_CHANNELS);
    if (m->channels > SZ_MAX_IN_CHANNELS) m->channels = SZ_MAX_IN_CHANNELS;
    Float64 rate = 0;
    sz_ca_get_prop(dev, kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal, &rate, sizeof(rate));
    mach_timebase_info_data_t tb = {0};
    mach_timebase_info(&tb);
    m->rate = rate;
    m->ticks_per_sec = 1e9 * (double)tb.denom / (double)tb.numer;
    int32_t err = left >= m->channels ? -11 : !(rate >= 8000 && rate <= 192000) ? -14 : 0;
    if (!err && AudioDeviceCreateIOProcID(dev, mic_io_proc, m, &m->io_proc_id) != noErr) err = -12;
    if (!err && AudioDeviceStart(dev, m->io_proc_id) != noErr) {
        (void)AudioDeviceDestroyIOProcID(dev, m->io_proc_id);
        err = -13;
    }
    if (err) { free(m); return err; }
    *out_mic = m;
    return 0;
}

/* The caller has detached it from every session. */
void sz_ca_mic_stop(sz_ca_mic_t *m) {
    if (!m) return;
    (void)AudioDeviceStop(m->device_id, m->io_proc_id);
    (void)AudioDeviceDestroyIOProcID(m->device_id, m->io_proc_id);
    free(m);
}

void sz_ca_mic_status(const sz_ca_mic_t *m, sz_ca_mic_status_t *out) {
    out->rate = m->rate;
    out->callbacks = atomic_load(&m->callbacks);
    out->misses = atomic_load(&m->misses);
    out->latency_us = atomic_load(&m->latency_us);
}

/* `mic` may be NULL. When this returns, the audio thread no longer uses the one that was there. */
void sz_ca_session_set_mic(sz_ca_session_t *s, uint32_t index, sz_ca_mic_t *mic) {
    if (index >= SZ_MAX_HW_INPUTS) return;
    if (mic) mic_prepare(mic, s->sample_rate);
    atomic_store(&s->mics[index], mic);
    while (atomic_load(&s->reading_mics)) usleep(50);
}

/* Shows the Sound Zero input device, so a microphone can wait closed until an app records. */
void sz_ca_session_set_input_active(sz_ca_session_t *s, bool active) {
    atomic_store(&s->feeds_input_device, active);
    atomic_store((_Atomic uint32_t *)&s->block->app.input_active, active);
}

bool sz_ca_input_device_in_use(void) {
    UInt32 running = 0;
    const AudioObjectID dev = sz_ca_find_device_by_uid(SZ_INPUT_DEVICE_UID);
    return dev != kAudioObjectUnknown &&
           sz_ca_get_prop(dev, kAudioDevicePropertyDeviceIsRunningSomewhere, kAudioObjectPropertyScopeGlobal,
                          &running, sizeof(running)) &&
           running != 0;
}
