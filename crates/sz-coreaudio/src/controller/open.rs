//! Device handoff and initial graph setup on the control thread.
use super::{
    AudioSession, BufferFrames, CompiledGraph, CoreAudioError, DeviceUid, LiveController,
    SafetyOffsetFrames, SafetyOffsetTuner, SampleRate, hardware_input_pairs, health,
};
use crate::graph_compiler::compile_graph_transition;
use sz_dsp::safety_for_rate;
use sz_model::AppState;
use sz_model::reducer::{Event, reduce};
impl LiveController {
    /// Rebuilds the graph from the desired state and hands it to the running session, if any.
    /// Route gains ramp from those in `previous`.
    pub(super) fn publish_graph(&mut self, previous: Option<&AppState>) {
        let Some(sess) = &mut self.session else {
            return;
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rate = SampleRate::clamp(sess.telemetry().sample_rate as u32);
        let (graph, meters, routes) =
            compile_graph_transition(previous, &self.state, &mut self.plugins, rate);
        let (main, max) = self.plugins.path_latency(&self.state, self.health.channels);
        self.health.main_latency = main;
        sess.set_plugin_latency(max);
        sess.publish_graph(graph);
        self.meters = meters;
        self.routes = routes;
    }

    /// The preset of the device audio is moving to (D52). It loads before the device opens, so the
    /// previous device's plug-ins are never heard on this one.
    pub(super) fn load_device_preset(&mut self, device_uid: &DeviceUid) {
        if self.state.last_device.as_ref() == Some(device_uid) {
            return;
        }
        self.sync_live_plugin_states();
        let device_uid = device_uid.clone();
        if let Ok((next, _)) = reduce(&self.state, Event::WorldDeviceOpening { device_uid }) {
            self.state = next;
        }
    }

    pub(super) fn open_device(
        &mut self,
        device_uid: &DeviceUid,
        sample_rate: SampleRate,
        buffer_frames: BufferFrames,
        devices: &[crate::AudioDeviceInfo],
    ) -> Result<(), CoreAudioError> {
        self.close_session(health::Close::Reopen);
        self.active_uid = None;
        self.volume_settle.clear();
        self.mute_settle.clear();
        // Open the device before loading plug-ins. A device that will not open must not reload
        // every plug-in on each retry, and the real sample rate is only known once it is open.
        // Until the full graph is published below, the session plays silence.
        let mut sess = AudioSession::start(
            device_uid.as_str(),
            buffer_frames,
            &hardware_input_pairs(&self.state, Some(device_uid)),
            CompiledGraph::new(sample_rate, 0, false, Vec::new(), Vec::new()),
            !self.state.driver_app_volumes().is_empty(),
        )?;
        sess.update_gains(&self.state);
        let actual_t = sess.telemetry();
        self.health.channels = actual_t.output_channel_count;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let actual_sr = SampleRate::clamp(actual_t.sample_rate as u32);
        self.sync_live_plugin_states();
        self.plugins.clear();
        let (graph, meters, routes) =
            Self::compile_graph(&self.state, &mut self.plugins, actual_sr);
        sess.publish_graph(graph);
        self.meters = meters;
        self.routes = routes;
        if actual_sr != sample_rate {
            let _ = reduce(&self.state, Event::SetSampleRate(actual_sr))
                .map(|(next, _)| self.state = next);
        }
        let is_wireless = actual_t.is_wireless != 0;
        // The device may grant another size. Remember what was asked; never write the granted
        // size into the user's preference, which must survive a fallback device (D33).
        self.requested_buffer = buffer_frames;
        let (default_init, min_safety, max_safety) =
            safety_for_rate(actual_t.buffer_frames, is_wireless, actual_sr);
        let usb = devices.iter().any(|d| {
            d.uid == device_uid.as_str() && d.transport == crate::device::transport::Transport::Usb
        });
        let min_safety = min_safety.max(usb_reserve(
            usb && !is_wireless,
            actual_t.buffer_frames,
            actual_sr.hz(),
            actual_t.hardware_safety_frames,
        ));
        let learned = &self.state.learned_safety_offsets;
        let exact = learned.get(&health::key(device_uid, &actual_t)).copied();
        let legacy = learned.get(device_uid.as_str()).copied();
        let legacy = legacy.filter(|_| !is_wireless);
        let steady = default_init.frames();
        let seeded = saved_safety(exact, legacy, (min_safety, steady), max_safety)
            .map_or(default_init, SafetyOffsetFrames::clamp);
        self.tuner = SafetyOffsetTuner::new(seeded, min_safety, max_safety);
        sess.set_requested_safety(self.tuner.current().frames());
        // Shortfalls seen while plug-ins loaded say nothing about this device's timing.
        let _ = sess.take_shortfall();
        let (main, max) = self.plugins.path_latency(&self.state, self.health.channels);
        self.health.main_latency = main;
        sess.set_plugin_latency(max);
        if self.claim_output {
            self.health.claim_failed = !sess.claim_system_output(self.restore);
            // A stand-in output leaves the microphone alone: the headset may be mid-call.
            // With a microphone added, apps record the Sound Zero input instead (D58).
            if self.state.selected_device_uid.as_ref() == Some(device_uid)
                && !self.input_claim.active()
            {
                let keep_hq = self.state.keep_headphones_hq;
                self.headset_mic.follow(device_uid, keep_hq, devices);
            }
        }
        self.active_uid = Some(device_uid.clone());
        self.last_callbacks = 0;

        self.health.open();
        self.session = Some(sess);
        self.sync_mics();
        self.configure_session_volume(devices, device_uid.as_str());
        Ok(())
    }
}

/// The saved offset to start from, if one is usable. `legacy` values, saved before offsets were kept
/// per rate and buffer, must lie between `min` and `steady`. A value above `max` came from a paused producer
/// in a version before D38 and would add up to 170 ms, so it is ignored.
fn saved_safety(
    exact: Option<u32>,
    legacy: Option<u32>,
    (min, steady): (u32, u32),
    max: u32,
) -> Option<u32> {
    exact
        .filter(|&frames| frames <= max)
        .or(legacy.filter(|frames| (min..=steady).contains(frames)))
}

/// At entry the output target is H + device safety frames ahead. Reading
/// the whole block needs another H frames. A busy producer may use its
/// entire cycle. Leave eight frames for dispatch jitter within the 2 ms budget.
fn usb_reserve(usb: bool, frames: u32, hz: u32, hardware_safety: u64) -> u32 {
    if !usb || frames != 32 || hz != 48_000 || hardware_safety == 0 {
        return 0;
    }
    let safety = u32::try_from(hardware_safety).unwrap_or(u32::MAX);
    (2 * frames + 8).saturating_add(safety).min(96)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_pause_is_ignored_and_a_measured_offset_is_kept() {
        // Values found on a real machine: a Babyface at 32 frames, built-in speakers at 32.
        assert_eq!(saved_safety(Some(8128), Some(48), (96, 64), 304), None);
        assert_eq!(saved_safety(Some(116), Some(48), (48, 64), 304), Some(116));
        assert_eq!(saved_safety(Some(8128), Some(48), (48, 64), 304), Some(48));
        assert_eq!(saved_safety(None, None, (48, 64), 304), None);
    }

    #[test]
    fn short_usb_quantum_covers_busy_writer_at_every_block_phase() {
        let floor = usb_reserve(true, 32, 48_000, 24);
        assert_eq!(floor, 96);
        // Output [0,32) is consumed at -56. Last needed producer block
        // starts anywhere from -32 through +31 for a 64-frame producer.
        for start in -32_i64..=31 {
            let committed = start - i64::from(floor) + 8;
            assert!(committed <= -56);
        }
        let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(48), floor, 304);
        for _ in 0..SafetyOffsetTuner::STABLE_CALLBACKS_BEFORE_TIGHTEN {
            tuner.on_clean_callback();
        }
        assert_eq!(tuner.current().frames(), floor);
        assert_eq!(usb_reserve(true, 32, 48_000, u64::MAX), 96);
        assert_eq!(usb_reserve(true, 32, 48_000, 0), 0);
        assert_eq!(usb_reserve(false, 32, 48_000, 24), 0);
        assert_eq!(usb_reserve(true, 64, 48_000, 24), 0);
        assert_eq!(usb_reserve(true, 32, 96_000, 24), 0);
    }
}
