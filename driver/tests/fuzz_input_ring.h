/* Fuzz check of the app-to-driver ring (D56), included by `fuzz_shared_block.c`. */
#pragma once

/* Whatever bounds and samples the app wrote, a recording app gets finite audio or silence. */
static void check_input_ring(sz_shared_block_t *b, reader_t *r) {
    int64_t start = (rd8(r) & 1u) ? b->app.input_valid_start : (int64_t)(rd64(r) >> 12);
    if (start > 4500000000000000ll || start < -4500000000000000ll) start /= -4096; /* sz_do_io's range */
    const uint32_t frames = rd32(r) % 1025u;
    for (uint32_t f = 0; f < frames; ++f) {
        const uint32_t bits = edge_or_raw32(r);
        const uint32_t i = ((uint32_t)(start + f) & (SZ_INPUT_RING_FRAMES - 1u)) * SZ_INPUT_CHANNELS;
        memcpy(&b->input_ring[i + (f % SZ_INPUT_CHANNELS)], &bits, sizeof(bits));
    }
    static float out[1025u * SZ_INPUT_CHANNELS];
    sz_ring_read_input(b, start, out, frames);
    for (uint32_t i = 0; i < frames * SZ_INPUT_CHANNELS; ++i) {
        const int64_t s = start + i / SZ_INPUT_CHANNELS;
        const bool published = s >= b->app.input_valid_start && s < b->app.input_write_end;
        CHECK(isfinite(out[i]) && (published || out[i] == 0.0f));
        if (out[i] != 0.0f) g_seen_recorded += 1;
    }
}
