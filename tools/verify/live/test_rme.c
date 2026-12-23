/* Exercise the same detector without starting or opening an audio device. */
#include <assert.h>
#define main hardware_main
#include "rme_source.c"
#undef main

int main(void) {
    enum { N = 8192, D = 177, B = 64 };
    uint64_t ticks[N/B + 8];
    float ref[N], received[N + 8*B] = {0};
    for (unsigned i = 0; i < N/B + 8; ++i) ticks[i] = i * B * 125;
    UInt32 seed = 42;
    for (unsigned i = 0; i < N; ++i) received[D+i] = ref[i] = sample(&seed);
    Probe p = {.frames=B, .count=N/B, .entries=ticks, .ticks_us=6};
    Capture c = {.frames=B, .count=N/B + 8, .signal=received, .arrivals=ticks};
    Result r = {0};
    assert(measure(&p, &c, &r) && !r.errors && r.compared == N);
    assert(fabs(r.median - D) < 0.001 && !r.drift && !r.bad_windows);
    memset(received + D + 100, 0, 27 * sizeof(float));
    r = (Result){0};
    assert(measure(&p, &c, &r) && r.longest_silence == 27 && r.errors == 27);
    for (int slip = -1; slip <= 1; slip += 2) {
        memcpy(received + D, ref, sizeof(ref));
        memcpy(received + D + N/2 + slip, ref + N/2, sizeof(ref)/2);
        r = (Result){0};
        assert(measure(&p, &c, &r) && r.drift == slip);
        assert(r.skipped == (slip < 0) && r.repeated == (slip > 0) && r.interior_errors);
    }
    memset(received, 0, sizeof(received));
    r = (Result){0};
    assert(!measure(&p, &c, &r));
    // Expand the sine to at least a second for the coverage check.
    float tone[48000];
    uint64_t arrivals[750];
    for (unsigned i = 0; i < 48000; ++i) tone[i] = 0.002f * sin(2*M_PI*440*i/48000);
    for (unsigned i = 0; i < 750; ++i) arrivals[i] = mach_absolute_time();
    Capture t = {.frames=B, .count=750, .signal=tone, .arrivals=arrivals};
    assert(analyze_tone(&t));
    memset(tone+5000, 0, 13*sizeof(float));
    assert(!analyze_tone(&t));
    return 0;
}
