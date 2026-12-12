/* Exercise both sides of the actual shared ring without attaching to CoreAudio. */
#include "driver_internal.h"
#include "sz_ca_bridge.h"
#include <string.h>
#include "sz_ca_ring.h"
#include "sz_plugin_abi.h"
#include <assert.h>
#include <math.h>

static sz_shared_block_t block;
static sz_ca_session_t session;

int main(void) {
    sz_ca_session_t *s = &session;
    s->block = &block;
    s->sample_rate = 48000;
    float samples[1024];
    for (unsigned i = 0; i < 1024; ++i) samples[i] = 0.75f;
    sz_ring_write_mix(&block, 512, samples, 512);
    for (unsigned i = 0; i < 1024; ++i) samples[i] = 0.25f;
    sz_ring_write_mix(&block, 32768, samples, 512);
    sz_ring_write_mix(&block, 33792, samples, 512);
    read_system_ring(s, 33280, 512);
    for (unsigned i = 0; i < 512; ++i) assert(!s->sys_l[i] && !s->sys_r[i]);
    assert(s->silent_frames == 512 && s->invalid_blocks == 1 && s->late_callbacks == 0);
    read_system_ring(s, 33792, 512);
    assert(s->sys_r[0] > 0 && s->sys_r[0] < 0.25f && s->sys_r[511] == 0.25f);
    read_system_ring(s, 34304, 512);
    assert(s->sys_l[0] < 0.25f && s->sys_l[31] == 0);
    assert(s->startup_missing_frames == 1024 && s->late_callbacks == 1 && !s->shortfall);
    s->settle_frames = 0;
    read_system_ring(s, 34304, 512);
    assert(s->shortfall == 512 && s->late_callbacks == 2 && s->silent_frames == 1536);
    /* Rewind, wrap, partial overlap, busy writer and stop. */
    sz_ring_write_mix(&block, -256, samples, 512);
    read_system_ring(s, -256, 512);
    assert(s->sys_l[255] == 0.25f && s->sys_r[256] == 0.25f);
    read_system_ring(s, 0, 512);
    assert(s->sys_l[255] == 0.25f && s->sys_r[511] == 0);
    ++block.driver.ring_epoch;
    read_system_ring(s, -256, 512);
    assert(s->sys_l[511] == 0);
    ++block.driver.ring_epoch;
    block.driver.io_running = 0;
    read_system_ring(s, -256, 512);
    assert(s->sys_r[511] == 0);

    memset(samples, 0, sizeof(samples));
    sz_ring_write_mix(&block, 0, samples, 512);
    read_system_ring(s, 0, 512);
    s->settle_frames = 0;
    uint64_t clean = s->active_callbacks;
    read_system_ring(s, 0, 512);
    assert(s->active_callbacks == clean);
    samples[0] = 0.25f;
    sz_ring_write_mix(&block, 512, samples, 512);
    read_system_ring(s, 512, 512);
    assert(s->active_callbacks == clean + 1);

    sz_clock_state_t clock = {0};
    block.app.clock_heartbeat_ticks = 10000000;
    block.app.epoch = 1;
    block.app.ticks_per_frame_bits = sz_f64_to_u64(1000000.0 / 48000);
    sz_zero_timestamp_t prev = {0};
    for (unsigned i = 0; i < 4; ++i) {
        block.app.anchor_sample_bits = sz_f64_to_u64(i ? 49152 : 38912);
        block.app.anchor_host_ticks = i ? 10000040 : 9786640;
        block.app.anchor_seq = i == 2 ? 5 : 2*i+2;
        sz_zero_timestamp_t t = sz_clock_compute_zero_timestamp(
            &block, &clock, 10000000+i, 48000, 4096, 1000000);
        assert(t.slaved && t.seed == 1);
        assert(t.sample_time >= prev.sample_time && t.host_time >= prev.host_time);
        prev = t;
    }
    assert(clock.retries == 1);
    block.app.anchor_seq |= 1;
    assert(!sz_clock_compute_zero_timestamp(&block,&clock,12000000,48000,4096,1000000).slaved);
    assert(sz_valid_audio(samples,samples,512));
    samples[511] = NAN;
    assert(!sz_valid_audio(samples,samples,512));
    samples[511] = 1e20f;
    assert(!sz_valid_audio(samples,samples,512));
}
