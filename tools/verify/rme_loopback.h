/* Included by rme_source.c. Only examine ADAT 7/8 on explicit opt-in. The return
 * never feeds the output. Keep samples in preallocated memory until analysis. */
typedef struct {
    unsigned frames, capacity, count, gaps, wrong, input_channel;
    double next;
    float *signal;
    uint64_t *arrivals;
} Capture;

static const AudioBuffer *channel(const AudioBufferList *list, unsigned *index) {
    if (!list) return NULL;
    for (unsigned i = 0; i < list->mNumberBuffers; ++i) {
        const AudioBuffer *b = &list->mBuffers[i];
        if (*index < b->mNumberChannels) return b;
        *index -= b->mNumberChannels;
    }
    return NULL;
}

static OSStatus receive(AudioObjectID device, const AudioTimeStamp *now, const AudioBufferList *in,
                        const AudioTimeStamp *input, AudioBufferList *out,
                        const AudioTimeStamp *target, void *ctx) {
    (void)device; (void)now; (void)target;
    Capture *c = ctx;
    uint64_t entry = mach_absolute_time();
    if (out) for (UInt32 i = 0; i < out->mNumberBuffers; ++i) {
        AudioBuffer *b = &out->mBuffers[i];
        if (b->mData) memset(b->mData, 0, b->mDataByteSize);
    }
    unsigned offset = c->input_channel;
    const AudioBuffer *b = channel(in, &offset);
    if (!input || !(input->mFlags & kAudioTimeStampSampleTimeValid) || !b || !b->mData ||
        b->mDataByteSize != c->frames * sizeof(float) * b->mNumberChannels ||
        c->count >= c->capacity) {
        ++c->wrong;
        return noErr;
    }
    if (c->count && c->next != input->mSampleTime) ++c->gaps;
    c->next = input->mSampleTime + c->frames;
    c->arrivals[c->count] = entry;
    for (unsigned i = 0; i < c->frames; ++i)
        c->signal[c->count * c->frames + i] = ((const float *)b->mData)[i*b->mNumberChannels + offset];
    ++c->count;
    return noErr;
}

static float sample(UInt32 *seed) {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    return *seed & 1 ? 0.0005f : -0.0005f;
}

static void verify_pair(AudioObjectID dev) {
    for (unsigned i = 0; i < 4; ++i) {
        AudioObjectPropertyAddress a = {kAudioObjectPropertyElementName,
            i % 2 ? kAudioObjectPropertyScopeInput : kAudioObjectPropertyScopeOutput, 11 + i/2};
        CFStringRef name = NULL;
        UInt32 size = sizeof(name);
        CHECK(AudioObjectGetPropertyData(dev, &a, 0, NULL, &size, &name));
        if (!name || !CFEqual(name, i < 2 ? CFSTR("ADAT 7") : CFSTR("ADAT 8"))) {
            fprintf(stderr, "Expected ADAT 7/8 on channels 11/12\n");
            exit(2);
        }
        CFRelease(name);
    }
}

static AudioDeviceIOProcID start_capture(Capture *c, AudioObjectID dev, unsigned frames, unsigned seconds) {
    verify_pair(dev);
    AudioObjectPropertyAddress a = {kAudioDevicePropertyBufferFrameSize, kAudioObjectPropertyScopeGlobal, 0};
    CHECK(AudioObjectSetPropertyData(dev, &a, 0, NULL, sizeof(frames), &frames));
    c->frames = frames;
    c->capacity = (seconds + 3) * 48000 / frames;
    c->signal = calloc(c->capacity * frames, sizeof(float));
    c->arrivals = calloc(c->capacity, sizeof(uint64_t));
    if (!c->signal || !c->arrivals) exit(2);
    /* Touch pages before the first IOProc. */
    for (unsigned i = 0; i < c->capacity * frames; i += 1024) ((volatile float *)c->signal)[i] = 0;
    for (unsigned i = 0; i < c->capacity; i += 512) ((volatile uint64_t *)c->arrivals)[i] = 0;
    AudioDeviceIOProcID proc;
    CHECK(AudioDeviceCreateIOProcID(dev, receive, c, &proc));
    CHECK(AudioDeviceStart(dev, proc));
    usleep(100000);
    return proc;
}

typedef struct {
    int first, drift;
    unsigned skipped, repeated, silent, unmatched, compared, errors, bad_windows;
    unsigned first_error, last_error, interior_errors, level_errors, longest_silence;
    double median, p05, p95;
} Result;

static int compare_double(const void *x, const void *y) {
    double a = *(const double *)x, b = *(const double *)y;
    return (a > b) - (a < b);
}

/* Find a distinctive bipolar sequence. A 192/256 sign match is unlikely on
 * unrelated noise. Reacquire after a slip, do not align each block blindly. */
static bool matches(const float *signal, const float *ref) {
    int misses = 0;
    for (unsigned i = 0; i < 256; ++i)
        if (!(signal[i] * ref[i] > 0) && ++misses > 64) return false;
    return true;
}

static int locate(const float *signal, int length, const float *ref, int predicted, int radius) {
    for (int d = 0; d <= radius; ++d) {
        int i = predicted + d;
        if (i >= 0 && i <= length - 256 && matches(signal+i, ref)) return i;
        i = predicted - d;
        if (d && i >= 0 && i <= length - 256 && matches(signal+i, ref)) return i;
    }
    return -1;
}

static bool measure(const Probe *p, const Capture *c, Result *r) {
    int n = (int)(p->count * p->frames), length = (int)(c->count * c->frames);
    if (n < 4096 || length < 4096 || c->wrong || p->wrong) return false;
    float *ref = malloc(sizeof(float) * n);
    double *latency = malloc(sizeof(double) * (n/256));
    if (!ref || !latency) exit(2);
    UInt32 seed = 42;
    for (int i = 0; i < n; ++i) ref[i] = sample(&seed);
    int delay = -1, used = 0;
    for (int i = 0; i + 256 <= n; i += 256) {
        int pos = locate(c->signal, length, ref+i, i + (delay < 0 ? 0 : delay),
                         delay < 0 ? 24000 : 2048);
        if (pos < 0) {
            ++r->bad_windows;
            if (delay < 0 && i >= 4096) break;
            continue;
        }
        if (delay < 0) r->first = pos - i;
        else if (pos > i + delay) r->repeated += pos - i - delay;
        else r->skipped += i + delay - pos;
        delay = pos - i;
        if (delay < 0) break;
        r->drift = delay - r->first;
        /* Convert input block delivery to the same within-block phase as
         * source sample i. Both timestamps are actual mach_absolute_time
         * observations. No device latency property enters this calculation. */
        double us = ((double)c->arrivals[pos/c->frames] - (double)p->entries[i/p->frames]) / p->ticks_us;
        latency[used++] = us * 0.048 + pos % c->frames - i % p->frames;
    }
    if (!used || delay < 0) { free(ref); free(latency); return false; }
    qsort(latency, used, sizeof(double), compare_double);
    r->median = latency[used/2];
    r->p05 = latency[used/20];
    r->p95 = latency[used*19/20];
    /* Compare the complete fixed-alignment return including both edges. A
     * processed chain may change polarity/amplitude. Report mismatches as
     * such, never silently interpret them as missing samples. */
    unsigned silent_run = 0;
    for (int i = 0; i < n; ++i) {
        int at = i + r->first;
        if (at < 0 || at >= length) { ++r->unmatched; continue; }
        float x = c->signal[at];
        ++r->compared;
        if (fabsf(x) < 1e-7f) {
            ++r->silent;
            if (++silent_run > r->longest_silence) r->longest_silence = silent_run;
        } else silent_run = 0;
        if (!(fabsf(x - ref[i]) < 0.000005f)) ++r->level_errors;
        if (!(x * ref[i] > 0)) {
            if (!r->errors++) r->first_error = i;
            r->last_error = i;
            if (i >= 256 && i < n - 256) ++r->interior_errors;
        }
    }
    free(ref);
    free(latency);
    return used * 256 >= n / 2;
}

static bool analyze(const Probe *p, const Capture *c) {
    Result r = {0};
    bool lock = measure(p, c, &r);
    printf(",\"loopback\":{\"locked\":%s,\"input_gaps\":%u,\"wrong_blocks\":%u,"
           "\"compared\":%u,\"unmatched\":%u,\"polarity_errors\":%u,\"silent\":%u,"
           "\"unlocked_windows\":%u,\"skip_frames\":%u,\"repeat_frames\":%u,"
           "\"first_error\":%u,\"last_error\":%u,\"interior_errors\":%u,"
           "\"level_errors\":%u,\"longest_silence\":%u,\"drift_frames\":%d,\"p05_frames\":%.3f,\"median_frames\":%.3f,\"p95_frames\":%.3f}",
           lock ? "true" : "false", c->gaps, c->wrong, r.compared, r.unmatched, r.errors,
           r.silent, r.bad_windows, r.skipped, r.repeated, r.first_error, r.last_error, r.interior_errors,
           r.level_errors, r.longest_silence, r.drift, r.p05, r.median, r.p95);
    return lock;
}

/* The Live Audio Settings sine has no synchronization marker. Check the
 * amplitude and recurrence relation, never infer delay from its phase. */
static bool analyze_tone(const Capture *c) {
    double sum = 0, peak = 0;
    unsigned silent = 0, errors = 0, run = 0, longest = 0, first = 0, last = 0;
    unsigned first_active = 0, last_active = 0, interior_silence = 0;
    double factor = 2 * cos(2 * M_PI * 440 / 48000);
    unsigned n = c->count * c->frames;
    for (unsigned i = 0; i < n; ++i) {
        double x = c->signal[i];
        if (!isfinite(x)) return false;
        sum += x*x;
        peak = fmax(peak, fabs(x));
        if (fabs(x) < 1e-6) {
            if (++run == 8) ++silent;
            if (run > longest) longest = run;
        } else {
            if (!last_active) first_active = i;
            else if (run >= 8) interior_silence += run;
            last_active = i + 1;
            run = 0;
        }
        if (i >= 2 && fabs(x - factor*c->signal[i-1] + c->signal[i-2]) > 0.00001) {
            if (!errors++) first = i;
            last = i;
        }
    }
    double rms = n ? sqrt(sum/n) : 0;
    mach_timebase_info_data_t tb;
    mach_timebase_info(&tb);
    double us_per_tick = tb.numer / (1000.0 * tb.denom);
    uint64_t ticks = mach_absolute_time();
    uint64_t unix_us = clock_gettime_nsec_np(CLOCK_REALTIME) / 1000;
    uint64_t origin = n ? unix_us - (uint64_t)((ticks - c->arrivals[0]) * us_per_tick) : 0;
    uint64_t first_us = errors ? unix_us -
        (uint64_t)((ticks - c->arrivals[first/c->frames]) * us_per_tick) : 0;
    printf("{\"samples\":%u,\"input_gaps\":%u,\"wrong_blocks\":%u,\"peak\":%.8f,"
           "\"rms\":%.8f,\"silent_runs\":%u,\"recurrence_errors\":%u,"
           "\"first_input_us\":%llu,\"first_error_input_us\":%llu,"
           "\"first_active\":%u,\"active_end\":%u,\"longest_silence\":%u,"
           "\"interior_silence_frames\":%u,\"first_error\":%u,\"last_error\":%u}\n",
           n, c->gaps, c->wrong, peak, rms, silent, errors,
           origin, first_us, first_active, last_active, longest, interior_silence, first, last);
    return n >= 48000 && rms > 0.0001 && !c->wrong && !c->gaps && !errors && !silent;
}
