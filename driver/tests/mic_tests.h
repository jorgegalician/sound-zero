/* A microphone on its own clock (D58): no clicks, no drift, and a recovery from every gap.
 * Included by `test_audio_continuity.c`. Simulated host clock: 1 tick = 1 us. */
#pragma once

typedef struct {
    double mic_rate, out_rate, ppm, jitter_us;
    uint32_t mic_block, out_block;
} mic_case_t;

static float mic_in[SZ_MAX_BLOCK_FRAMES], mic_l[SZ_MAX_BLOCK_FRAMES], mic_r[SZ_MAX_BLOCK_FRAMES];

static sz_ca_mic_t *new_mic(mic_case_t c) {
    sz_ca_mic_t *m = calloc(1, sizeof(*m));
    assert(m);
    m->rate = c.mic_rate;
    m->ticks_per_sec = 1e6;
    m->channels = 1;
    m->map[0] = (sz_chan_map_t){0, 0, 1};
    mic_prepare(m, c.out_rate);
    return m;
}

/* Amplitude left after removing the best-fitting `hz` tone, relative to that tone. */
static double tone_error(const float *x, uint32_t n, double hz, double rate) {
    double s = 0, c = 0, e = 0;
    for (uint32_t i = 0; i < n; ++i) { s += x[i] * sin(2 * M_PI * hz * i / rate); c += x[i] * cos(2 * M_PI * hz * i / rate); }
    s *= 2.0 / n; c *= 2.0 / n;
    for (uint32_t i = 0; i < n; ++i) {
        const double d = x[i] - s * sin(2 * M_PI * hz * i / rate) - c * cos(2 * M_PI * hz * i / rate);
        e += d * d;
    }
    return sqrt(2.0 * e / n) / sqrt(s * s + c * c);
}

/* Runs both callbacks for `seconds` of host time; the microphone is silent during [gap, gap + 0.3). */
static void run_mic(sz_ca_mic_t *m, mic_case_t c, double seconds, double gap, uint64_t *late_misses) {
    const double true_rate = c.mic_rate * (1.0 + c.ppm * 1e-6);
    uint64_t mic_n = 0, out_n = 0, wrote = 0, seed = 7;
    double latency_mid = 0;
    float prev = 0;
    static float tail[SZ_MAX_BLOCK_FRAMES * 4];
    uint32_t tail_n = 0;
    for (;;) {
        const double jitter = c.jitter_us * (double)((seed = seed * 1103515245u + 12345u) >> 16 & 1023u) / 1023.0;
        const double mic_due = 1e6 * (double)(mic_n + c.mic_block) / true_rate + jitter;
        const double out_due = 1e6 * (double)out_n / c.out_rate;
        if (fmin(mic_due, out_due) > seconds * 1e6) break;
        if (mic_due <= out_due) {
            for (uint32_t i = 0; i < c.mic_block; ++i)
                mic_in[i] = 0.5f * (float)sin(2 * M_PI * 1000.0 * (double)(mic_n + i) / true_rate);
            AudioBufferList in = {.mNumberBuffers = 1, .mBuffers = {{1, c.mic_block * (UInt32)sizeof(float), mic_in}}};
            mic_n += c.mic_block;
            const double at = mic_due - jitter;
            if (at < gap * 1e6 || at > (gap + 0.3) * 1e6) { mic_write(m, &in, (uint64_t)at + 1000000u); ++wrote; }
            continue;
        }
        /* Presented 5 ms after the callback. */
        mic_read(m, (uint64_t)out_due + 1005000u, c.out_block, mic_l, mic_r);
        for (uint32_t i = 0; i < c.out_block; ++i) {
            assert(mic_l[i] == mic_r[i] && fabsf(mic_l[i]) < 0.51f);
            assert(fabsf(mic_l[i] - prev) < 0.5f * 2.2f * (float)(M_PI * 1000.0 / c.out_rate) + 0.01f); /* no click */
            prev = mic_l[i];
        }
        out_n += c.out_block;
        const double now = out_due / 1e6;
        if (now < seconds / 2) { *late_misses = m->misses; latency_mid = m->latency_us; }
        if (now > seconds - 0.2 && tail_n + c.out_block <= sizeof(tail) / sizeof(*tail)) {
            memcpy(tail + tail_n, mic_l, c.out_block * sizeof(float));
            tail_n += c.out_block;
        }
    }
    assert(wrote && m->locked && m->gain == 1.0f);
    *late_misses = m->misses - *late_misses;
    assert(tail_n > 1000 && tone_error(tail, tail_n, 1000.0, c.out_rate) < 0.003);
    assert(fabs(m->latency_us - latency_mid) < 1e6 * (c.mic_block / c.mic_rate + c.out_block / c.out_rate) + 2 * c.jitter_us + 2000);
    assert(m->latency_us < 120000);
}

static void test_microphone_clock(void) {
    const mic_case_t cases[] = {
        {24000, 24000, 0, 0, 240, 480},          /* AirPods on a call */
        {48000, 48000, 150, 300, 512, 64},       /* MacBook microphone, interface output */
        {48000, 48000, -150, 300, 64, 512},
        {16000, 44100, 200, 4000, 256, 512},     /* Sonos microphone, uneven Bluetooth delivery */
        {48000, 24000, -80, 500, 512, 480},
        {44100, 48000, 50, 500, 1024, 32},
        {192000, 16000, 100, 200, 256, 512},
    };
    for (size_t i = 0; i < sizeof(cases) / sizeof(*cases); ++i) {
        uint64_t late = 0;
        sz_ca_mic_t *m = new_mic(cases[i]);
        run_mic(m, cases[i], 30.0, 1e9, &late);
        assert(late == 0); /* 30 s at 150 ppm drifts by 216 samples when nothing corrects it */
        free(m);
        m = new_mic(cases[i]);
        run_mic(m, cases[i], 16.0, 2.0, &late); /* long enough for the correction to settle again */
        assert(late == 0 && m->misses >= 1);
        /* The device vanished: a fade, then silence, however long it takes. */
        for (unsigned b = 0; b < 4000; ++b) mic_read(m, 17000000u + b * 1000u, 256, mic_l, mic_r);
        assert(mic_l[0] == 0.0f && mic_l[255] == 0.0f && !m->locked);
        free(m);
    }
    sz_ca_mic_t *m = new_mic(cases[0]);
    mic_read(m, 5000, 480, mic_l, mic_r); /* before its first callback */
    assert(mic_l[479] == 0.0f);
    float bad[4] = {NAN, INFINITY, 1, 1};
    AudioBufferList in = {.mNumberBuffers = 1, .mBuffers = {{1, sizeof(bad), bad}}};
    mic_write(m, &in, 1000);
    assert(m->ring[0][0] == 0.0f && m->ring[1][1] == 0.0f && m->ring[0][2] == 1.0f && m->write_end == 4);
    mic_write(m, NULL, 2000);
    assert(m->write_end == 4);
    /* A session reads only the inputs that have a microphone, and leaves the others alone. */
    static sz_ca_session_t s;
    s.hw_in_count = 2;
    s.mics[1] = m;
    s.hw_l[0][0] = s.hw_l[1][0] = 0.25f;
    read_mics(&s, 3000, 64);
    assert(s.hw_l[0][0] == 0.25f && s.hw_l[1][0] == 0.0f && !s.reading_mics);
    free(m);
}

/* What would alias is removed: 9 kHz has no place in a 16 kHz output. */
static void test_microphone_alias(void) {
    static sz_rs_kernel_t k;
    static float x[4096];
    sz_rs_design(&k, 48000.0 / 16000.0);
    for (unsigned i = 0; i < 4096; ++i) x[i] = (float)sin(2 * M_PI * 9500.0 * i / 48000.0);
    float peak = 0;
    for (unsigned i = 0; i < 1000; ++i) peak = fmaxf(peak, fabsf(sz_rs_at(&k, x + 3 * i, 0.3)));
    assert(peak < 0.02f);
}

/* AirPods go from 48 to 24 kHz in a call, while the app that records keeps getting 48 kHz. */
static void test_input_device_keeps_its_rate(void) {
    static sz_ca_session_t s;
    static sz_shared_block_t b;
    const double rates[] = {24000, 16000, 44100, 8000};
    for (unsigned r = 0; r < 4; ++r) {
        memset(&s, 0, sizeof(s));
        memset(&b, 0, sizeof(b));
        s.block = &b;
        s.send_ratio = 48000.0 / rates[r];
        sz_rs_design(&s.send_kernel, 1.0 / s.send_ratio);
        int64_t at = 987654321;
        const int64_t first = at;
        for (unsigned n = 0; n < 60; ++n, at += 700) {
            for (unsigned f = 0; f < 700; ++f)
                s.send_planar[5][f] = 0.5f * (float)sin(2 * M_PI * 1000.0 * (double)(at + f - first) / rates[r]);
            write_sends(&s, at, 700);
            assert(b.app.input_write_end == (int64_t)ceil((double)at * s.send_ratio + 700 * s.send_ratio - 1e-4) ||
                   fabs((double)b.app.input_write_end - (double)(at + 700) * s.send_ratio) <= 1.0);
        }
        assert(b.app.input_valid_start <= b.app.input_write_end - 4800); /* one timeline, no holes */
        static float got[4800 * SZ_INPUT_CHANNELS], mono[4800];
        sz_ring_read_input(&b, b.app.input_write_end - 4800, got, 4800);
        for (unsigned f = 0; f < 4800; ++f) { mono[f] = got[f * SZ_INPUT_CHANNELS + 5]; assert(got[f * SZ_INPUT_CHANNELS] == 0.0f); }
        assert(tone_error(mono, 4800, 1000.0, 48000.0) < 0.003);

        /* The driver's clock for that device counts 48 kHz samples in step with the hardware. */
        const double tps = 24e6, bits = rates[r], tpf = tps / rates[r], sample = 4096.0 * 100;
        memcpy(&b.app.hardware_sample_rate_bits, &bits, 8);
        memcpy(&b.app.ticks_per_frame_bits, &tpf, 8);
        memcpy(&b.app.anchor_sample_bits, &sample, 8);
        const uint64_t now = 500000000;
        b.app.anchor_host_ticks = b.app.clock_heartbeat_ticks = now;
        sz_clock_state_t clock = {.scaled = true}, plain = {0};
        const sz_zero_timestamp_t t = sz_clock_compute_zero_timestamp(&b, &clock, now + 2400000, 48000, 4096, tps);
        assert(t.slaved && fmod(t.sample_time, 4096.0) == 0.0);
        const double hw_sample = sample + ((double)t.host_time - (double)now) / tpf;
        assert(fabs(hw_sample * s.send_ratio - t.sample_time) < 0.01);
        assert(!sz_clock_compute_zero_timestamp(&b, &plain, now, 48000, 4096, tps).slaved); /* the output never scales */
    }
}
