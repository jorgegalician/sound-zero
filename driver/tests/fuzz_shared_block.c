/*
 * Sound Zero — fuzz harness for everything the driver decodes from the app-written shared block
 * (Invariant I3: the driver cannot crash `coreaudiod`, whatever the app writes).
 *
 * One input = one hostile shared block plus the HAL's clock, rate, and IO arguments. The block
 * starts out valid (so the clock-following path is actually reached) and the input then
 * corrupts a chosen set of fields with edge values (NaN, Inf, denormals, extremes) or raw bits.
 * Every driver function that reads the block runs on it, and the harness checks what each one
 * promises (clamped ranges, attenuate-only gain, ring bounds, monotonic timestamps). ASan and
 * UBSan catch the rest.
 *
 * Two ways to run it:
 *   - Built-in driver (the gate): a seeded byte generator, deterministic, also checks that both
 *     the slaved and free-running clock paths and both liveness outcomes were reached.
 *     `SZ_FUZZ_ITERS` and `SZ_FUZZ_SEED` override the defaults.
 *   - libFuzzer (`tools/fuzz-driver.sh`): `-DSZ_LIBFUZZER` drops `main`, so a clang that ships
 *     libFuzzer runs the same `LLVMFuzzerTestOneInput` coverage-guided.
 */

#include "driver_internal.h"

#include <math.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Driver globals normally defined in `driver_plugin.c`. */
os_log_t g_log = NULL;
AudioServerPlugInHostRef g_host = NULL;
pthread_mutex_t g_mutex = PTHREAD_MUTEX_INITIALIZER;
double g_ticks_per_sec = 1e9;
sz_block_table_t g_blocks = {0};
_Atomic(double) g_rate = 48000.0;
_Atomic(uint32_t) g_safety = SZ_DEFAULT_SAFETY_OFFSET_FRAMES;
_Atomic(uint32_t) g_latency = 0;
_Atomic(bool) g_hidden = true, g_input_hidden = true, g_input_rate_pending = false;
_Atomic(double) g_input_rate = 48000.0;
_Atomic(uint64_t) g_input_io_count = 0;
_Atomic(uint32_t) g_zero_period = 4096;
_Atomic(uint64_t) g_io_count = 0;
dispatch_semaphore_t g_watch_wake = NULL;

#define CHECK(cond)                                                                    \
    do {                                                                               \
        if (!(cond)) {                                                                 \
            fprintf(stderr, "fuzz_shared_block: check failed: %s (line %d)\n", #cond,   \
                    __LINE__);                                                         \
            abort();                                                                   \
        }                                                                              \
    } while (0)

/* Reads the input as a stream; past its end every read returns 0 (libFuzzer-friendly). */
typedef struct reader {
    const uint8_t *p;
    size_t n;
} reader_t;

static uint64_t rd(reader_t *r, unsigned bytes) {
    uint64_t v = 0;
    for (unsigned i = 0; i < bytes; ++i) {
        v |= (uint64_t)(r->n ? (r->n--, *r->p++) : 0u) << (8u * i);
    }
    return v;
}
static uint8_t rd8(reader_t *r) { return (uint8_t)rd(r, 1); }
static uint32_t rd32(reader_t *r) { return (uint32_t)rd(r, 4); }
static uint64_t rd64(reader_t *r) { return rd(r, 8); }

static double f64(uint64_t bits) { return sz_u64_to_f64(bits); }
static uint32_t f32_bits(float f) {
    uint32_t b = 0;
    memcpy(&b, &f, sizeof(b));
    return b;
}

static const uint64_t kEdge64[] = {
    0x0000000000000000ull, 0x8000000000000000ull, /* +0.0, -0.0 */
    0x7FF0000000000000ull, 0xFFF0000000000000ull, /* +Inf, -Inf */
    0x7FF8000000000000ull, 0x7FF0000000000001ull, /* quiet / signalling NaN */
    0x0000000000000001ull, 0x7FEFFFFFFFFFFFFFull, /* min denormal, max finite */
    0x4330000000000000ull, 0x43D0000000000000ull, /* 2^52, 2^62 */
    0xFFFFFFFFFFFFFFFFull, 0x7FFFFFFFFFFFFFFFull, 0x0000000000000001ull, 0x00000000FFFFFFFFull,
};
static const uint32_t kEdge32[] = {
    0u, 1u, 2u, 15u, 16u, 17u, 2047u, 2048u, 2049u, 4096u, 65536u, 65537u,
    0x7FFFFFFFu, 0x80000000u, 0xFFFFFFFFu,
    0x7FC00000u, 0x7F800000u, 0xFF800000u, 0x00000001u, 0x3F800000u, 0x3F800001u, 0xBF800000u,
};
#define COUNT(a) (sizeof(a) / sizeof((a)[0]))

static uint64_t edge_or_raw64(reader_t *r) {
    const uint8_t sel = rd8(r);
    return (sel & 1u) ? kEdge64[(sel >> 1) % COUNT(kEdge64)] : rd64(r);
}
static uint32_t edge_or_raw32(reader_t *r) {
    const uint8_t sel = rd8(r);
    return (sel & 1u) ? kEdge32[(sel >> 1) % COUNT(kEdge32)] : rd32(r);
}

static const double kRates[] = {8000.0, 44100.0, 48000.0, 88200.0, 96000.0, 192000.0};

/* Coverage of the interesting outcomes, so the gate fails if the harness goes vacuous. */
static uint64_t g_seen_slaved, g_seen_free, g_seen_alive, g_seen_dead, g_seen_attenuated, g_seen_recorded;

static sz_shared_block_t *g_block;
static float *g_io_buf;          /* stereo IO buffer, up to 2 * ring frames */
static float *g_io_copy;
#define MAX_IO_FRAMES (2u * SZ_RING_FRAMES)

static void setup(void) {
    if (g_block) return;
    g_block = calloc(1, sizeof(*g_block));
    g_io_buf = calloc((size_t)MAX_IO_FRAMES * SZ_CHANNELS, sizeof(float));
    g_io_copy = calloc((size_t)MAX_IO_FRAMES * SZ_CHANNELS, sizeof(float));
    if (!g_block || !g_io_buf || !g_io_copy) abort();
}

/* A block a well-behaved app would have written, anchored near `now`. */
static void write_valid_block(reader_t *r, sz_shared_block_t *b, uint64_t now, double tps,
                              double rate) {
    memset(&b->header, 0, sizeof(b->header) + sizeof(b->app) + sizeof(b->driver));
    b->header.magic = SZ_SHARED_MAGIC;
    b->header.version = SZ_PROTOCOL_VERSION;
    b->header.ring_frames = SZ_RING_FRAMES;
    b->header.channels = SZ_CHANNELS;
    const uint64_t one_sec = (uint64_t)tps;
    const double skew = 1.0 + (double)(int8_t)rd8(r) / 40000.0; /* +-0.32 %: inside the 0.5 % gate */
    b->app.anchor_seq = rd32(r) & ~1u;
    b->app.epoch = rd8(r);
    b->app.anchor_sample_bits = sz_f64_to_u64((double)rd32(r));
    b->app.anchor_host_ticks = now - (one_sec ? rd64(r) % one_sec : 0);
    b->app.ticks_per_frame_bits = sz_f64_to_u64(tps / rate * skew);
    b->app.clock_heartbeat_ticks = now - (one_sec ? rd32(r) % (one_sec / 4 + 1) : 0);
    b->app.app_pulse_ticks = now - (one_sec ? rd32(r) % (one_sec / 4 + 1) : 0);
    b->app.requested_safety_frames = SZ_DEFAULT_SAFETY_OFFSET_FRAMES;
    b->app.volume_seq = rd8(r);
    b->app.volume_scalar_bits = f32_bits((float)rd8(r) / 255.0f);
    b->app.volume_settable = rd8(r) & 1u;
    b->app.mute_seq = rd8(r);
    b->app.mute_value = rd8(r) & 1u;
    b->app.mute_settable = rd8(r) & 1u;
    b->app.reported_latency_frames = 256;
    b->app.input_valid_start = rd32(r);
    b->app.input_write_end = b->app.input_valid_start + rd32(r) % SZ_INPUT_RING_FRAMES;
    b->app.input_active = 1;
    b->app.hardware_sample_rate_bits = sz_f64_to_u64(rate);
}

/* Overwrites one app-writable field (or a header field, or a client slot) with hostile bits. */
static void corrupt_one(reader_t *r, sz_shared_block_t *b) {
    switch (rd8(r) % 27u) {
    case 0: b->app.anchor_seq = edge_or_raw32(r); break;
    case 1: b->app.epoch = edge_or_raw32(r); break;
    case 2: b->app.anchor_sample_bits = edge_or_raw64(r); break;
    case 3: b->app.anchor_host_ticks = edge_or_raw64(r); break;
    case 4: b->app.ticks_per_frame_bits = edge_or_raw64(r); break;
    case 5: b->app.clock_heartbeat_ticks = edge_or_raw64(r); break;
    case 6: b->app.app_pulse_ticks = edge_or_raw64(r); break;
    case 7: b->app.requested_safety_frames = edge_or_raw32(r); break;
    case 8: b->app.clean_detach = edge_or_raw32(r); break;
    case 9: b->app.volume_seq = edge_or_raw32(r); break;
    case 10: b->app.volume_scalar_bits = edge_or_raw32(r); break;
    case 11: b->app.volume_settable = edge_or_raw32(r); break;
    case 12: b->app.reported_latency_frames = edge_or_raw32(r); break;
    case 13: b->app.hardware_sample_rate_bits = edge_or_raw64(r); break;
    case 14: b->header.ring_frames = edge_or_raw32(r); break;
    case 15: b->header.channels = edge_or_raw32(r); break;
    case 16: b->driver.write_end = (int64_t)edge_or_raw64(r); break; /* the app can scribble here too */
    case 17: b->app._pad[rd8(r) % sizeof(b->app._pad)] = rd8(r); break;
    case 18: {
        sz_client_slot_t *s = &b->clients[rd8(r) % SZ_MAX_CLIENTS];
        s->gain_bits = edge_or_raw32(r);
        s->gain_generation = edge_or_raw32(r);
        break;
    }
    case 19: {
        sz_client_slot_t *s = &b->clients[rd8(r) % SZ_MAX_CLIENTS];
        s->peak_left_bits = edge_or_raw32(r);
        s->peak_right_bits = edge_or_raw32(r);
        break;
    }
    case 20: b->app.mute_seq = edge_or_raw32(r); break;
    case 21: b->app.mute_value = edge_or_raw32(r); break;
    case 22: b->app.mute_settable = edge_or_raw32(r); break;
    case 23: b->app.input_write_end = (int64_t)edge_or_raw64(r); break;
    case 24: b->app.input_valid_start = (int64_t)edge_or_raw64(r); break;
    case 25: b->app.input_active = edge_or_raw32(r); break;
    default: b->app.anchor_seq |= 1u; break; /* writer caught mid-update */
    }
}

static void check_clock(sz_shared_block_t *b, reader_t *r, uint64_t now, double tps, double rate,
                        uint32_t period) {
    sz_clock_state_t st = {0};
    st.free_anchor_host = now - (rd32(r) % 1000000u);
    uint64_t prev_seed = 0;
    double prev_free = -1.0;
    const unsigned steps = 1u + rd8(r) % 4u;
    for (unsigned i = 0; i < steps; ++i) {
        const uint64_t t = now + (uint64_t)i * (uint64_t)(rd32(r) % 50000000u);
        const sz_zero_timestamp_t ts =
            sz_clock_compute_zero_timestamp(b, &st, t, rate, period, tps);
        CHECK(isfinite(ts.sample_time));
        CHECK(ts.sample_time >= -4.5e15 && ts.sample_time <= 4.5e15);
        CHECK(ts.seed >= prev_seed);
        prev_seed = ts.seed;
        const uint32_t p = period ? period : 4096u;
        CHECK(fmod(ts.sample_time, (double)p) == 0.0); /* zero timestamps land on period edges */
        if (ts.slaved) {
            g_seen_slaved += 1;
            CHECK(ts.host_time > 0 && ts.host_time < 9000000000000000000ull);
        } else {
            g_seen_free += 1;
            CHECK(ts.sample_time >= prev_free); /* free-running never goes back in time */
            prev_free = ts.sample_time;
        }
    }
}

static void check_liveness(sz_shared_block_t *b, reader_t *r, uint64_t now, double tps) {
    const uint64_t attach = (rd8(r) & 1u) ? now - (rd32(r) % (uint64_t)(2.0 * tps + 1)) : rd64(r);
    const bool alive = sz_app_is_alive(b, now, attach, tps);
    if (b->app.clean_detach != 0) CHECK(!alive);
    if (b->app.app_pulse_ticks == 0 && b->app.clean_detach == 0) {
        /* no pulse: alive only inside the attach grace window */
        if (attach == 0 || attach > now + (uint64_t)tps) CHECK(!alive);
    }
    if (alive) g_seen_alive += 1; else g_seen_dead += 1;
    CHECK(!sz_app_is_alive(NULL, now, attach, tps));
}

static void check_scalars(sz_shared_block_t *b) {
    const uint32_t safety = sz_clamp_safety_frames(b->app.requested_safety_frames);
    CHECK(safety >= SZ_MIN_SAFETY_OFFSET_FRAMES && safety <= SZ_MAX_SAFETY_OFFSET_FRAMES);
    const float v = sz_volume_from_bits(b->app.volume_scalar_bits);
    CHECK(v >= 0.0f && v <= 1.0f);
    const float db = sz_volume_scalar_to_db(v);
    CHECK(db >= SZ_VOLUME_MIN_DB && db <= 0.0f);
    const float back = sz_volume_db_to_scalar(db);
    CHECK(back >= 0.0f && back <= 1.0f);
    const uint32_t rate_period = sz_zero_period_for_rate(f64(b->app.hardware_sample_rate_bits));
    CHECK(rate_period == 1024u || rate_period == 4096u || rate_period == 8192u || rate_period == 16384u);

    atomic_store(&g_app_volume_seq, b->app.volume_seq ^ 1u); /* force adoption */
    atomic_store(&g_app_mute_seq, b->app.mute_seq ^ 1u);
    sz_volume_poll_app(b);
    const float adopted = sz_volume_from_bits(atomic_load(&g_volume_bits));
    uint32_t raw = atomic_load(&g_volume_bits);
    float as_float = 0.0f;
    memcpy(&as_float, &raw, sizeof(as_float));
    CHECK(as_float == adopted); /* what the HAL reads back is already sanitized */
    CHECK(atomic_load(&g_app_volume_seq) == b->app.volume_seq);
    CHECK(atomic_load(&g_mute_value) <= 1u);
    CHECK(atomic_load(&g_app_mute_seq) == b->app.mute_seq);
}

static void check_client(sz_shared_block_t *b, reader_t *r) {
    sz_client_slot_t *slot = &b->clients[rd8(r) % SZ_MAX_CLIENTS];
    const uint32_t generation = (rd8(r) & 1u) ? slot->gain_generation : rd32(r);
    const uint32_t frames = rd32(r) % 1025u;
    for (uint32_t i = 0; i < frames * SZ_CHANNELS; ++i) {
        const uint8_t sel = rd8(r);
        uint32_t bits = (sel & 1u) ? kEdge32[(sel >> 1) % COUNT(kEdge32)] : rd32(r);
        if ((sel & 6u) == 0) bits &= 0xBFFFFFFFu; /* bias towards ordinary audio-range values */
        memcpy(&g_io_buf[i], &bits, sizeof(float));
    }
    memcpy(g_io_copy, g_io_buf, (size_t)frames * SZ_CHANNELS * sizeof(float));
    slot->peak_left_bits = 0;
    slot->peak_right_bits = 0;
    sz_client_apply(slot, generation, g_io_buf, frames, (rd8(r) & 1u) != 0);

    float max_l = 0.0f, max_r = 0.0f;
    bool attenuated = false;
    for (uint32_t i = 0; i < frames * SZ_CHANNELS; ++i) {
        const float in = g_io_copy[i];
        const float out = g_io_buf[i];
        if (isfinite(in)) {
            CHECK(fabsf(out) <= fabsf(in)); /* never amplifies (D14) */
            if (fabsf(out) < fabsf(in)) attenuated = true;
        }
        if (i % 2u == 0u) { if (fabsf(in) > max_l) max_l = fabsf(in); } else if (fabsf(in) > max_r) max_r = fabsf(in);
    }
    if (attenuated) g_seen_attenuated += 1;
    float peak_l = 0.0f, peak_r = 0.0f;
    memcpy(&peak_l, &slot->peak_left_bits, sizeof(float));
    memcpy(&peak_r, &slot->peak_right_bits, sizeof(float));
    CHECK(!isnan(peak_l) && !isnan(peak_r) && peak_l >= 0.0f && peak_r >= 0.0f);
    CHECK(peak_l == max_l && peak_r == max_r); /* peaks are the client's pre-gain level */
}

static void check_ring(sz_shared_block_t *b, reader_t *r) {
    const uint8_t sel = rd8(r);
    int64_t start = (sel & 1u) ? (int64_t)rd32(r) : (int64_t)(rd64(r) >> 12); /* <= 2^52 */
    if (sel & 2u) start = -start;
    uint32_t frames = rd32(r) % (MAX_IO_FRAMES + 1u);
    if (sel & 4u) frames = SZ_RING_FRAMES - 1u + (sel >> 5); /* around the wrap/clip edges */
    if (frames > MAX_IO_FRAMES) frames = MAX_IO_FRAMES;
    for (uint32_t i = 0; i < frames * SZ_CHANNELS; i += 997u) g_io_buf[i] = (float)i;
    sz_ring_write_mix(b, start, g_io_buf, frames);
    if (frames == 0) return;
    const uint32_t kept = frames > SZ_RING_FRAMES ? SZ_RING_FRAMES : frames;
    CHECK(b->driver.write_end == start + (int64_t)frames);
    CHECK(b->driver.last_cycle_frames == kept);
    CHECK(b->driver.io_running == 1u);
    /* the newest frame is where the reader will look for it */
    const uint32_t last = (uint32_t)(start + (int64_t)frames - 1) & (SZ_RING_FRAMES - 1u);
    CHECK(memcmp(&b->ring[(size_t)last * SZ_CHANNELS],
                 &g_io_buf[(size_t)(frames - 1u) * SZ_CHANNELS], SZ_CHANNELS * sizeof(float)) == 0);
    sz_ring_write_mix(NULL, start, g_io_buf, frames); /* no block: no-op, no crash */
    sz_ring_write_mix(b, start, NULL, frames);
}

#include "fuzz_input_ring.h"

int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size) {
    setup();
    reader_t r = {data, size};
    sz_shared_block_t *b = g_block;

    const uint8_t mode = rd8(&r);
    double tps = (mode & 1u) ? 24000000.0 : 1e9; /* Apple silicon timebase vs. nanoseconds */
    if ((mode & 0x0Eu) == 0x0Eu) tps = f64(edge_or_raw64(&r)); /* hostile HAL arguments */
    double rate = kRates[rd8(&r) % COUNT(kRates)];
    if ((mode & 0x30u) == 0x30u) rate = f64(edge_or_raw64(&r));
    uint32_t period = sz_zero_period_for_rate(rate);
    if ((mode & 0xC0u) == 0xC0u) period = edge_or_raw32(&r);
    const uint64_t now = 1000000000000ull + rd32(&r);

    const double safe_tps = (isfinite(tps) && tps > 1.0 && tps < 1e12) ? tps : 1e9;
    const double safe_rate =
        (rate >= SZ_MIN_SAMPLE_RATE_HZ && rate <= SZ_MAX_SAMPLE_RATE_HZ) ? rate : 48000.0;
    write_valid_block(&r, b, now, safe_tps, safe_rate);
    const unsigned corruptions = rd8(&r) % 8u;
    for (unsigned i = 0; i < corruptions; ++i) corrupt_one(&r, b);

    check_clock(b, &r, now, tps, rate, period);
    check_liveness(b, &r, now, safe_tps);
    check_scalars(b);
    check_client(b, &r);
    check_ring(b, &r);
    check_input_ring(b, &r);
    return 0;
}

#ifndef SZ_LIBFUZZER
static uint64_t xorshift(uint64_t *s) {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    return *s;
}

int main(void) {
    const char *it_env = getenv("SZ_FUZZ_ITERS");
    const char *seed_env = getenv("SZ_FUZZ_SEED");
    const unsigned long iters = it_env ? strtoul(it_env, NULL, 10) : 20000ul;
    uint64_t seed = seed_env ? strtoull(seed_env, NULL, 10) : 0x5D5A0F0Full;
    if (seed == 0) seed = 1;
    const uint64_t first_seed = seed;

    static uint8_t buf[16384];
    for (unsigned long i = 0; i < iters; ++i) {
        const size_t len = (size_t)(xorshift(&seed) % sizeof(buf));
        for (size_t j = 0; j < len; j += 8) {
            const uint64_t v = xorshift(&seed);
            memcpy(&buf[j], &v, len - j < 8 ? len - j : 8);
        }
        LLVMFuzzerTestOneInput(buf, len);
    }
    printf("fuzz_shared_block: %lu inputs (seed %llu): slaved %llu, free-running %llu, "
           "alive %llu, dead %llu, attenuated %llu\n",
           iters, (unsigned long long)first_seed, (unsigned long long)g_seen_slaved,
           (unsigned long long)g_seen_free, (unsigned long long)g_seen_alive,
           (unsigned long long)g_seen_dead, (unsigned long long)g_seen_attenuated);
    if (iters >= 1000ul) {
        /* a harness that never reaches these paths proves nothing */
        CHECK(g_seen_slaved > 0 && g_seen_free > 0);
        CHECK(g_seen_alive > 0 && g_seen_dead > 0);
        CHECK(g_seen_attenuated > 0 && g_seen_recorded > 0);
    }
    return 0;
}
#endif
