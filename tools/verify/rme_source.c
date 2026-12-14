/* Core Audio workload. Output only unless isolated ADAT loopback is explicitly enabled.
 * Each client requests its own block size on macOS. Check every delivered buffer. */
#include <CoreAudio/CoreAudio.h>
#include <mach/mach_time.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <time.h>

#define CHECK(expr) do { OSStatus e = (expr); if (e) { \
    fprintf(stderr, "%s: %d\n", #expr, (int)e); exit(2); } } while (0)

typedef struct {
    UInt32 frames, seed, channel, capacity;
    uint64_t *entries;
    uint64_t count, gaps, late, wrong, first, last, worst;
    double next, min_slack, ticks_us;
    uint64_t load_ticks, signal_blocks;
    bool spikes;
} Probe;

#include "rme_loopback.h"

static OSStatus play(AudioObjectID device, const AudioTimeStamp *now, const AudioBufferList *in,
                     const AudioTimeStamp *input, AudioBufferList *out,
                     const AudioTimeStamp *target, void *ctx) {
    (void)device; (void)now; (void)in; (void)input;
    Probe *p = ctx;
    uint64_t entry = mach_absolute_time();
    for (UInt32 i = 0; i < out->mNumberBuffers; ++i) {
        AudioBuffer *b = &out->mBuffers[i];
        if (b->mData) memset(b->mData, 0, b->mDataByteSize);
    }
    if (!out->mNumberBuffers || !target ||
        (target->mFlags & kAudioTimeStampSampleHostTimeValid) != kAudioTimeStampSampleHostTimeValid) {
        ++p->wrong;
        return noErr;
    }
    unsigned offset = p->channel;
    const AudioBuffer *b = channel(out, &offset);
    if (!b || !b->mData || !b->mNumberChannels ||
        (p->entries && p->count >= p->capacity) ||
        b->mDataByteSize != p->frames * sizeof(float) * b->mNumberChannels) {
        ++p->wrong;
        return noErr;
    }
    /* Keep the device running briefly with zeroes to drain in-flight output. */
    if (p->signal_blocks && p->count >= p->signal_blocks) return noErr;
    if (!p->count) p->first = entry;
    else {
        if (target->mSampleTime != p->next) ++p->gaps;
        if (entry - p->last > p->worst) p->worst = entry - p->last;
    }
    p->last = entry;
    p->next = target->mSampleTime + p->frames;
    if (p->entries) p->entries[p->count] = entry;
    ++p->count;
    /* Deterministic bipolar probe at -66 dBFS, left channel only. */
    for (UInt32 i = 0; i < p->frames; ++i) {
        ((float *)b->mData)[i * b->mNumberChannels + offset] = sample(&p->seed);
    }
    /* Only the synthetic producer incurs load. Bound it to 90% of a block.
     * In burst mode spend this budget for 10 ms every half second. */
    if (p->load_ticks && (!p->spikes || (p->count * p->frames) % 24000 < 480)) {
        while (mach_absolute_time() - entry < p->load_ticks) {}
    }
    double slack = ((double)target->mHostTime - (double)mach_absolute_time()) / p->ticks_us;
    if (slack < p->min_slack) p->min_slack = slack;
    if (slack <= 0) ++p->late;
    return noErr;
}

static AudioObjectID find_device(bool direct) {
    AudioObjectID ids[128], found = 0;
    UInt32 size = sizeof(ids);
    AudioObjectPropertyAddress a = {kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal, 0};
    CHECK(AudioObjectGetPropertyData(kAudioObjectSystemObject, &a, 0, NULL, &size, ids));
    a.mSelector = kAudioDevicePropertyDeviceUID;
    for (unsigned i = 0; i < size / sizeof(*ids); ++i) {
        CFStringRef uid = NULL;
        UInt32 bytes = sizeof(uid);
        if (AudioObjectGetPropertyData(ids[i], &a, 0, NULL, &bytes, &uid) || !uid) continue;
        bool match = direct ? CFStringHasPrefix(uid, CFSTR("RMEUSBDevice-192-"))
                            : CFEqual(uid, CFSTR("com.soundzero.device"));
        CFRelease(uid);
        if (match) {
            if (found) exit(2);
            found = ids[i];
        }
    }
    if (!found) { fprintf(stderr, "Expected device absent\n"); exit(2); }
    return found;
}

int main(int argc, char **argv) {
    bool loop = argc >= 5 && !strcmp(argv[4], "--isolated-adat7");
    bool tone = loop && !strcmp(argv[1], "tone");
    bool live = loop && !strcmp(argv[1], "live");
    if (argc > 6 || (!loop && argc != 4) || (!live && !tone && strcmp(argv[1], "direct") && strcmp(argv[1], "virtual"))) {
        fprintf(stderr, "usage: rme_source direct|virtual|live|tone 32|64|128|256 seconds [--isolated-adat7 [load80|spikes]]\n");
        return 2;
    }
    unsigned frames = atoi(argv[2]), seconds = atoi(argv[3]);
    if ((frames != 32 && frames != 64 && frames != 128 && frames != 256) ||
        !seconds || seconds > (loop ? 120u : 86400u)) return 2;
    AudioObjectID dev = find_device(tone || live || !strcmp(argv[1], "direct"));
    AudioObjectPropertyAddress a = {kAudioDevicePropertyStreamFormat, kAudioObjectPropertyScopeOutput, 0};
    AudioStreamBasicDescription fmt = {0};
    UInt32 size = sizeof(fmt);
    CHECK(AudioObjectGetPropertyData(dev, &a, 0, NULL, &size, &fmt));
    if (fmt.mSampleRate != 48000 || fmt.mFormatID != kAudioFormatLinearPCM ||
        !(fmt.mFormatFlags & kAudioFormatFlagIsFloat) || fmt.mBitsPerChannel != 32) return 2;
    a.mSelector = kAudioDevicePropertyBufferFrameSize;
    a.mScope = kAudioObjectPropertyScopeGlobal;
    CHECK(AudioObjectSetPropertyData(dev, &a, 0, NULL, sizeof(frames), &frames));
    mach_timebase_info_data_t tb;
    mach_timebase_info(&tb);
    Probe p = {.frames = frames, .seed = 42, .min_slack = 1e9,
               .ticks_us = 1000.0 * tb.denom / tb.numer};
    if (argc == 6) {
        p.spikes = !strcmp(argv[5], "spikes");
        if (tone || (!p.spikes && strcmp(argv[5], "load80"))) return 2;
        p.load_ticks = (uint64_t)(p.ticks_us * frames / 0.048 * (p.spikes ? 0.9 : 0.8));
    }
    if (loop) p.signal_blocks = 48000 * seconds / frames;
    Capture c = {.input_channel = tone ? 11 : 10};
    AudioObjectID hw = loop ? find_device(true) : 0;
    AudioDeviceIOProcID receiver = NULL;
    if (loop) {
        receiver = start_capture(&c, hw, frames, seconds);
        if (tone) {
            sleep(seconds);
            CHECK(AudioDeviceStop(hw, receiver));
            CHECK(AudioDeviceDestroyIOProcID(hw, receiver));
            bool ok = analyze_tone(&c);
            free(c.signal);
            free(c.arrivals);
            return ok ? 0 : 2;
        }
        if (live) {
            AudioObjectPropertyAddress addr = {kAudioObjectPropertyElementName, kAudioObjectPropertyScopeOutput, 9};
            CFStringRef name = NULL;
            UInt32 bytes = sizeof(name);
            CHECK(AudioObjectGetPropertyData(hw, &addr, 0, NULL, &bytes, &name));
            if (!name || !CFEqual(name, CFSTR("ADAT 5"))) return 2;
            CFRelease(name);
        }
        p.channel = live ? 8 : dev == hw ? 10 : 0;
        p.capacity = c.capacity;
        p.entries = calloc(c.capacity, sizeof(uint64_t));
        if (!p.entries) return 2;
        for (unsigned i = 0; i < c.capacity; i += 512) ((volatile uint64_t *)p.entries)[i] = 0;
    }
    AudioDeviceIOProcID proc;
    CHECK(AudioDeviceCreateIOProcID(dev, play, &p, &proc));
    CHECK(AudioDeviceStart(dev, proc));
    sleep(seconds);
    if (loop) usleep(100000);
    CHECK(AudioDeviceStop(dev, proc));
    CHECK(AudioDeviceDestroyIOProcID(dev, proc));
    if (loop) {
        usleep(100000);
        CHECK(AudioDeviceStop(hw, receiver));
        CHECK(AudioDeviceDestroyIOProcID(hw, receiver));
    }
    printf("{\"frames\":%u,\"callbacks\":%llu,\"gaps\":%llu,\"late\":%llu,"
           "\"wrong_blocks\":%llu,\"min_slack_us\":%.2f,\"max_interval_us\":%.2f,"
           "\"span_s\":%.6f", frames, p.count, p.gaps, p.late, p.wrong,
           p.min_slack, p.worst / p.ticks_us, (p.last-p.first) / p.ticks_us / 1e6);
    bool valid = !loop || analyze(&p, &c);
    puts("}");
    free(c.arrivals);
    free(c.signal);
    free(p.entries);
    return !valid || p.wrong || !p.count || (loop && p.count != p.signal_blocks) || p.count * frames < (seconds - 0.1) * 48000 ? 2 : 0;
}
