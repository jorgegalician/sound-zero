/*
 * Sound Zero — CoreAudio RT IOProc with single-clock hardware input capture and
 * zero-allocation dispatch into Rust's `sz_engine::CompiledGraph` (Invariant I2 & I4).
 */

#include "sz_ca_bridge.h"

#include <mach/mach_time.h>
#include <math.h>
#include <stdlib.h>
#include <string.h>

static uint64_t f64_to_bits(double v) {
    uint64_t b = 0;
    memcpy(&b, &v, sizeof(b));
    return b;
}

/* Process-wide epoch source: distinct per session/device switch, and (via the host-clock seed)
 * across app restarts, so the driver bumps its zero-timestamp seed on every new timeline. */
static _Atomic(uint32_t) g_epoch_counter = 0;

static void publish_clock_if_due(sz_ca_session_t *s, const AudioTimeStamp *out_time) {
    if (s->have_first_clock &&
        (out_time->mSampleTime < s->first_sample || out_time->mHostTime < s->first_host)) {
        s->have_first_clock = false; /* device sample/host timeline went backwards (reset/overload) */
    }
    if (!s->have_first_clock) {
        uint32_t e = (uint32_t)(mach_absolute_time() >> 16) +
                     atomic_fetch_add_explicit(&g_epoch_counter, 1u, memory_order_relaxed);
        s->clock_epoch = (e == 0u || e == s->clock_epoch) ? e + 1u : e;
        s->have_first_clock = true;
        s->first_sample = out_time->mSampleTime;
        s->first_host = out_time->mHostTime;
        s->last_publish_host = 0;
    }
    if (out_time->mHostTime - s->last_publish_host < s->publish_interval_ticks) return;
    const double ds = out_time->mSampleTime - s->first_sample;
    double tpf = s->nominal_tpf;
    if (ds >= 2.0 * s->sample_rate && out_time->mHostTime > s->first_host) {
        const double est = (double)(out_time->mHostTime - s->first_host) / ds;
        if (isfinite(est) && est > s->nominal_tpf * 0.995 && est < s->nominal_tpf * 1.005) {
            tpf = est;
        } else {
            /* Transient hiccup pushed cumulative slope outside +-0.5% slave band: re-anchor. */
            s->first_sample = out_time->mSampleTime;
            s->first_host = out_time->mHostTime;
        }
    }
    sz_shared_block_t *b = s->block;
    _Atomic uint32_t *seq_p = (_Atomic uint32_t *)&b->app.anchor_seq;
    const uint32_t seq = atomic_load_explicit(seq_p, memory_order_relaxed);
    atomic_store_explicit(seq_p, seq + 1u, memory_order_relaxed);
    atomic_thread_fence(memory_order_release);
    atomic_store_explicit((_Atomic uint32_t *)&b->app.epoch, s->clock_epoch, memory_order_relaxed);
    atomic_store_explicit((_Atomic uint64_t *)&b->app.anchor_sample_bits,
                          f64_to_bits(out_time->mSampleTime), memory_order_relaxed);
    atomic_store_explicit((_Atomic uint64_t *)&b->app.anchor_host_ticks, out_time->mHostTime,
                          memory_order_relaxed);
    atomic_store_explicit((_Atomic uint64_t *)&b->app.ticks_per_frame_bits, f64_to_bits(tpf),
                          memory_order_relaxed);
    atomic_store_explicit(seq_p, seq + 2u, memory_order_release);
    atomic_store_explicit((_Atomic uint64_t *)&b->app.clock_heartbeat_ticks,
                          mach_absolute_time(), memory_order_release);
    s->last_publish_host = out_time->mHostTime;
}

#include "sz_ca_ring.h"
#include "sz_ca_incidents.h"

static void capture_hardware_inputs(sz_ca_session_t *s, const AudioBufferList *in, uint32_t frames) {
    for (uint32_t i = 0; i < s->hw_in_count; ++i) {
        memset(s->hw_l[i], 0, (size_t)frames * sizeof(float));
        memset(s->hw_r[i], 0, (size_t)frames * sizeof(float));
        if (!in) continue;
        const uint32_t ch_l = s->hw_in_lefts[i];
        if (ch_l < s->in_map_count) {
            const sz_chan_map_t m = s->in_map[ch_l];
            if (m.buffer_idx < in->mNumberBuffers && m.stride > 0 && m.channel_in_buf < m.stride &&
                in->mBuffers[m.buffer_idx].mData &&
                (uint64_t)in->mBuffers[m.buffer_idx].mDataByteSize >=
                    (uint64_t)frames * (uint64_t)m.stride * sizeof(float)) {
                const float *src = (const float *)in->mBuffers[m.buffer_idx].mData;
                for (uint32_t f = 0; f < frames; ++f) s->hw_l[i][f] = src[f * m.stride + m.channel_in_buf];
            }
        }
        const uint32_t ch_r = ch_l + 1u;
        if (ch_r < s->in_map_count) {
            const sz_chan_map_t m = s->in_map[ch_r];
            if (m.buffer_idx < in->mNumberBuffers && m.stride > 0 && m.channel_in_buf < m.stride &&
                in->mBuffers[m.buffer_idx].mData &&
                (uint64_t)in->mBuffers[m.buffer_idx].mDataByteSize >=
                    (uint64_t)frames * (uint64_t)m.stride * sizeof(float)) {
                const float *src = (const float *)in->mBuffers[m.buffer_idx].mData;
                for (uint32_t f = 0; f < frames; ++f) s->hw_r[i][f] = src[f * m.stride + m.channel_in_buf];
            }
        }
    }
}

static OSStatus ca_io_proc(AudioObjectID dev, const AudioTimeStamp *now, const AudioBufferList *in,
                           const AudioTimeStamp *in_time, AudioBufferList *out,
                           const AudioTimeStamp *out_time, void *ctx) {
    const uint64_t entry = mach_absolute_time();
    (void)dev; (void)now; (void)in_time;
    sz_ca_session_t *s = (sz_ca_session_t *)ctx;
    if (!s || !out) return noErr;
    for (UInt32 i = 0; i < out->mNumberBuffers; ++i) {
        if (out->mBuffers[i].mData) memset(out->mBuffers[i].mData, 0, out->mBuffers[i].mDataByteSize);
    }
    if (!s->block || s->out_map_count < 2 || !out_time ||
        !(out_time->mFlags & kAudioTimeStampSampleTimeValid) ||
        !(out_time->mFlags & kAudioTimeStampHostTimeValid) || !isfinite(out_time->mSampleTime) ||
        out_time->mSampleTime < -4.5e15 || out_time->mSampleTime > 4.5e15) {
        invalid_output(s, entry);
        return noErr;
    }

    if (s->had_sample && (out_time->mSampleTime < s->next_sample ||
                          out_time->mHostTime < s->last_output_host)) s->have_first_clock = false;
    s->last_output_host = out_time->mHostTime;
    publish_clock_if_due(s, out_time);

    const sz_chan_map_t m0 = s->out_map[0];
    if (m0.buffer_idx >= out->mNumberBuffers || m0.stride == 0) {
        invalid_output(s, entry);
        return noErr;
    }
    uint32_t frames = out->mBuffers[m0.buffer_idx].mDataByteSize / ((uint32_t)sizeof(float) * m0.stride);
    if (frames == 0) { invalid_output(s, entry); return noErr; }
    if (frames > atomic_load(&s->max_block_frames)) atomic_store(&s->max_block_frames, frames);
    if (frames < atomic_load(&s->min_block_frames)) atomic_store(&s->min_block_frames, frames);
    if (frames > SZ_MAX_BLOCK_FRAMES) {
        invalid_output(s, entry);
        return noErr;
    }
    const int64_t sample = (int64_t)out_time->mSampleTime;
    sz_ca_incident_t event = read_system_ring(s, sample, frames);
    event.output_gap_frames = s->had_sample ? sample - s->next_sample : 0;
    if (event.output_gap_frames) atomic_fetch_add(&s->output_gaps, 1);
    s->had_sample = true;
    s->next_sample = sample + frames;

    capture_hardware_inputs(s, in, frames);

    for (uint32_t c = 0; c < s->out_map_count; ++c) {
        memset(s->out_planar[c], 0, (size_t)frames * sizeof(float));
    }

    if (s->rt_callback) {
        const float *hw_l_ptrs[SZ_MAX_HW_INPUTS];
        const float *hw_r_ptrs[SZ_MAX_HW_INPUTS];
        for (uint32_t i = 0; i < s->hw_in_count; ++i) {
            hw_l_ptrs[i] = s->hw_l[i];
            hw_r_ptrs[i] = s->hw_r[i];
        }
        float *out_ptrs[SZ_MAX_OUT_CHANNELS];
        for (uint32_t c = 0; c < s->out_map_count; ++c) {
            out_ptrs[c] = s->out_planar[c];
        }
        s->rt_callback(s->rt_ctx, s->sys_l, s->sys_r, hw_l_ptrs, hw_r_ptrs, s->hw_in_count,
                       out_ptrs, s->out_map_count, frames);
    }

    for (uint32_t c = 0; c < s->out_map_count; ++c) {
        const sz_chan_map_t m = s->out_map[c];
        if (m.buffer_idx < out->mNumberBuffers && m.stride > 0 && m.channel_in_buf < m.stride &&
            out->mBuffers[m.buffer_idx].mData &&
            (uint64_t)out->mBuffers[m.buffer_idx].mDataByteSize >=
                (uint64_t)frames * (uint64_t)m.stride * sizeof(float)) {
            float *dst = (float *)out->mBuffers[m.buffer_idx].mData;
            for (uint32_t f = 0; f < frames; ++f) {
                dst[f * m.stride + m.channel_in_buf] = s->out_planar[c][f];
            }
        }
    }
    const uint64_t exit_ticks = mach_absolute_time();
    const uint64_t render = exit_ticks - entry;
    const uint64_t us = (uint64_t)((double)render * 1e6 / s->ticks_per_sec);
    if (us > atomic_load(&s->max_render_us)) atomic_store(&s->max_render_us, us);
    if (render > frames * s->nominal_tpf) atomic_fetch_add(&s->render_overruns, 1);
    if (exit_ticks >= out_time->mHostTime) atomic_fetch_add(&s->deadline_misses, 1);
    const uint64_t slack = exit_ticks < out_time->mHostTime ? out_time->mHostTime - exit_ticks : 0;
    const uint64_t slack_us = (uint64_t)(slack * (1e6 / s->ticks_per_sec));
    if (slack_us < atomic_load(&s->min_slack_us)) atomic_store(&s->min_slack_us, slack_us);
    event.callback = atomic_fetch_add_explicit(&s->callbacks, 1ull, memory_order_relaxed) + 1;
    event.render_us = us;
    event.slack_us = (int64_t)(((double)out_time->mHostTime - (double)exit_ticks) * 1e6 / s->ticks_per_sec);
    event.render_overrun = render > frames * s->nominal_tpf;
    event.deadline_miss = exit_ticks >= out_time->mHostTime;
    record_incident(s, event, entry);
    return noErr;
}

int32_t sz_ca_session_start(const char *device_uid, uint32_t requested_buffer_frames, bool protect_clients,
                            const uint16_t *hw_in_left_channels, uint32_t hw_in_count,
                            sz_rt_process_fn_t rt_callback, void *rt_ctx,
                            sz_ca_session_t **out_session) {
    const AudioObjectID dev = sz_ca_find_device_by_uid(device_uid);
    if (dev == kAudioObjectUnknown) return -10;

    sz_ca_session_t *s = (sz_ca_session_t *)calloc(1, sizeof(*s));
    if (!s) return -3;
    s->protect_clients = protect_clients;
    s->device_id = dev;
    s->rt_callback = rt_callback;
    s->rt_ctx = rt_ctx;
    s->hw_in_count = hw_in_count > SZ_MAX_HW_INPUTS ? SZ_MAX_HW_INPUTS : hw_in_count;
    for (uint32_t i = 0; i < s->hw_in_count; ++i) s->hw_in_lefts[i] = hw_in_left_channels[i];
    atomic_store(&s->min_slack_us, UINT64_MAX);
    atomic_store(&s->min_block_frames, UINT64_MAX);
    atomic_store(&s->min_margin_frames, INT64_MAX);

    const int32_t attach_res = sz_link_attach_block(s, NULL);
    if (attach_res != 0) {
        sz_link_detach_block(s);
        free(s);
        return attach_res;
    }

    s->out_map_count = sz_ca_count_stream_channels(
        dev, kAudioObjectPropertyScopeOutput, s->out_map, SZ_MAX_OUT_CHANNELS);
    if (s->out_map_count > SZ_MAX_OUT_CHANNELS) s->out_map_count = SZ_MAX_OUT_CHANNELS;
    s->in_map_count = sz_ca_count_stream_channels(
        dev, kAudioObjectPropertyScopeInput, s->in_map, SZ_MAX_IN_CHANNELS);
    if (s->in_map_count > SZ_MAX_IN_CHANNELS) s->in_map_count = SZ_MAX_IN_CHANNELS;
    if (s->out_map_count < 2) {
        sz_link_detach_block(s);
        free(s);
        return -11;
    }

    UInt32 transport = 0;
    if (!sz_ca_get_prop(dev, kAudioDevicePropertyTransportType, kAudioObjectPropertyScopeGlobal,
                        &transport, sizeof(transport))) {
        sz_link_detach_block(s);
        free(s);
        return -14;
    }
    const bool keep_own_buf = (transport == kAudioDeviceTransportTypeBluetooth ||
                               transport == kAudioDeviceTransportTypeBluetoothLE ||
                               transport == kAudioDeviceTransportTypeAirPlay);
    s->is_wireless = keep_own_buf;
    if (!keep_own_buf && requested_buffer_frames >= SZ_MIN_BUFFER_FRAMES &&
        requested_buffer_frames <= SZ_MAX_BUFFER_FRAMES) {
        AudioObjectPropertyAddress ba = {
            kAudioDevicePropertyBufferFrameSize, kAudioObjectPropertyScopeGlobal,
            kAudioObjectPropertyElementMain};
        UInt32 want = requested_buffer_frames;
        (void)AudioObjectSetPropertyData(dev, &ba, 0, NULL, sizeof(want), &want);
    }

    Float64 rate = 0;
    sz_ca_get_prop(dev, kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal,
                   &rate, sizeof(rate));
    UInt32 actual_buf = 0;
    sz_ca_get_prop(dev, kAudioDevicePropertyBufferFrameSize, kAudioObjectPropertyScopeGlobal,
                   &actual_buf, sizeof(actual_buf));
    if (!(rate >= 8000 && rate <= 192000) || !actual_buf || actual_buf > SZ_MAX_BLOCK_FRAMES) {
        sz_link_detach_block(s);
        free(s);
        return -14;
    }
    s->sample_rate = rate;
    s->buffer_frames = actual_buf > 0 ? actual_buf : 64u;

    UInt32 hw_dev_lat = 0, hw_safety = 0;
    sz_ca_get_prop(dev, kAudioDevicePropertyLatency, kAudioObjectPropertyScopeOutput,
                   &hw_dev_lat, sizeof(hw_dev_lat));
    sz_ca_get_prop(dev, kAudioDevicePropertySafetyOffset, kAudioObjectPropertyScopeOutput,
                   &hw_safety, sizeof(hw_safety));
    s->hw_latency_frames = hw_dev_lat + hw_safety;
    atomic_store_explicit((_Atomic uint32_t *)&s->block->app.reported_latency_frames,
                          s->hw_latency_frames, memory_order_release);
    atomic_store_explicit((_Atomic uint64_t *)&s->block->app.hardware_sample_rate_bits,
                          f64_to_bits(s->sample_rate), memory_order_release);

    const AudioObjectID drv_dev = sz_ca_find_device_by_uid(SZ_DEVICE_UID);
    if (drv_dev != kAudioObjectUnknown) {
        AudioObjectPropertyAddress ra = {
            kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal,
            kAudioObjectPropertyElementMain};
        Float64 want_r = s->sample_rate;
        if (AudioObjectSetPropertyData(drv_dev, &ra, 0, NULL, sizeof(want_r), &want_r) != noErr &&
            atomic_load((_Atomic uint64_t *)&s->block->driver.sample_rate_bits) != f64_to_bits(want_r)) {
            sz_link_detach_block(s);
            free(s);
            return -15;
        }
    }
    uint32_t init_safety = s->buffer_frames + (keep_own_buf ? (uint32_t)ceil(rate * 1024.0 / 48000.0) : 32u);
    if (init_safety > SZ_MAX_SAFETY_OFFSET_FRAMES) init_safety = SZ_MAX_SAFETY_OFFSET_FRAMES;
    atomic_store_explicit((_Atomic uint32_t *)&s->block->app.requested_safety_frames,
                          init_safety, memory_order_release);

    mach_timebase_info_data_t tb = {0};
    mach_timebase_info(&tb);
    s->ticks_per_sec = 1e9 * (double)tb.denom / (double)tb.numer;
    s->nominal_tpf = s->ticks_per_sec / s->sample_rate;
    s->publish_interval_ticks = (uint64_t)(0.2 * s->ticks_per_sec);

    sz_ca_install_listeners(s);
    if (!s->virtual_overload_block) atomic_store(&s->virtual_overloads, UINT64_MAX);
    if (AudioDeviceCreateIOProcID(dev, ca_io_proc, s, &s->io_proc_id) != noErr) {
        sz_ca_remove_listeners(s);
        sz_link_detach_block(s);
        free(s);
        return -12;
    }
    if (AudioDeviceStart(dev, s->io_proc_id) != noErr) {
        AudioDeviceDestroyIOProcID(dev, s->io_proc_id);
        sz_ca_remove_listeners(s);
        sz_link_detach_block(s);
        free(s);
        return -13;
    }
    *out_session = s;
    return 0;
}

void sz_ca_session_protect_clients(sz_ca_session_t *s, bool enabled) {
    atomic_store((_Atomic uint32_t *)&s->block->app.protect_clients, enabled);
}

void sz_ca_session_stop(sz_ca_session_t *s) {
    if (!s) return;
    sz_ca_remove_listeners(s);
    sz_ca_session_restore_system_output(s);
    if (s->io_proc_id) {
        (void)AudioDeviceStop(s->device_id, s->io_proc_id);
        (void)AudioDeviceDestroyIOProcID(s->device_id, s->io_proc_id);
        s->io_proc_id = NULL;
    }
    sz_link_detach_block(s);
    free(s);
}

void sz_ca_session_set_requested_safety(sz_ca_session_t *s, uint32_t safety_frames) {
    if (!s || !s->block) return;
    atomic_store_explicit((_Atomic uint32_t *)&s->block->app.requested_safety_frames,
                          safety_frames, memory_order_release);
}

void sz_ca_session_set_plugin_latency(sz_ca_session_t *s, uint32_t plugin_latency_frames) {
    if (!s || !s->block) return;
    atomic_store_explicit((_Atomic uint32_t *)&s->block->app.reported_latency_frames,
                          plugin_latency_frames >= 65536u ? 65536u :
                          s->hw_latency_frames + plugin_latency_frames, memory_order_release);
    atomic_store(&s->plugin_latency_frames, plugin_latency_frames);
}

uint32_t sz_ca_session_take_shortfall(sz_ca_session_t *s) {
    return take_current_shortfall(s);
}

void sz_ca_session_snapshot_telemetry(const sz_ca_session_t *s, sz_ca_telemetry_t *out) {
    memset(out, 0, sizeof(*out));
    if (!s) return;
    out->callbacks = atomic_load_explicit(&s->callbacks, memory_order_relaxed);
    out->late_callbacks = atomic_load_explicit(&s->late_callbacks, memory_order_relaxed);
    out->silent_frames = atomic_load_explicit(&s->silent_frames, memory_order_relaxed);
    out->min_margin_frames = atomic_load_explicit(&s->min_margin_frames, memory_order_relaxed);
    for (unsigned i = 0; i < 16; ++i) out->margin_histogram[i] = atomic_load(&s->margin_histogram[i]);
    out->active_callbacks = atomic_load(&s->active_callbacks);
    out->startup_missing_frames = atomic_load(&s->startup_missing_frames);
    out->invalid_blocks = atomic_load(&s->invalid_blocks);
    out->output_gaps = atomic_load(&s->output_gaps);
    out->overloads = atomic_load(&s->overloads);
    out->render_overruns = atomic_load(&s->render_overruns);
    out->max_render_us = atomic_load(&s->max_render_us);
    out->max_block_frames = atomic_load(&s->max_block_frames);
    out->min_block_frames = out->callbacks ? atomic_load(&s->min_block_frames) : 0;
    out->plugin_latency_frames = atomic_load(&s->plugin_latency_frames);
    out->deadline_misses = atomic_load(&s->deadline_misses);
    out->min_slack_us = out->callbacks ? atomic_load(&s->min_slack_us) : 0;
    out->sample_rate = s->sample_rate;
    out->buffer_frames = s->buffer_frames;
    out->input_channel_count = s->in_map_count;
    out->output_channel_count = s->out_map_count;
    out->is_wireless = s->is_wireless ? 1u : 0u;
    if (s->block) {
        uint64_t bits = atomic_load((_Atomic uint64_t *)&s->block->driver.sample_rate_bits);
        memcpy(&out->driver_sample_rate, &bits, sizeof(bits));
        out->clock_retries = atomic_load((_Atomic uint64_t *)&s->block->driver.clock_retries);
        out->clock_resets = atomic_load((_Atomic uint64_t *)&s->block->driver.clock_resets);
        out->applied_safety_frames = atomic_load_explicit(
            (const _Atomic uint32_t *)&s->block->driver.applied_safety_frames, memory_order_acquire);
        out->requested_safety_frames = atomic_load_explicit(
            (const _Atomic uint32_t *)&s->block->app.requested_safety_frames, memory_order_acquire);
        out->driver_io_running = atomic_load_explicit(
            (const _Atomic uint32_t *)&s->block->driver.io_running, memory_order_acquire);
        const uint64_t dp = atomic_load_explicit(
            (const _Atomic uint64_t *)&s->block->driver.driver_pulse_ticks, memory_order_acquire);
        const uint64_t now = mach_absolute_time();
        out->driver_holding =
            (dp != 0 && now >= dp && (double)(now - dp) < 1.5 * s->ticks_per_sec) ? 1u : 0u;
    }
}
