//! Device handoff and initial graph setup on the control thread.
use super::{
    AudioSession, BufferFrames, CoreAudioError, DeviceUid, LiveController, SafetyOffsetFrames,
    SafetyOffsetTuner, SampleRate, health,
};
use sz_dsp::safety_for_rate;
use sz_model::reducer::{Event, reduce};
impl LiveController {
    pub(super) fn open_device(
        &mut self,
        device_uid: &DeviceUid,
        sample_rate: SampleRate,
        buffer_frames: BufferFrames,
        devices: &[crate::AudioDeviceInfo],
    ) -> Result<(), CoreAudioError> {
        if self.claim_output
            && let Some(ref mut prev) = self.session
        {
            self.restore = prev.disarm_restore_on_drop();
        }
        self.close_session();
        self.active_uid = None;
        self.volume_settle.clear();
        self.sync_live_plugin_states();
        self.plugins.clear();
        let (graph, hw_pairs, meters) =
            Self::compile_graph(&self.state, &mut self.plugins, sample_rate);

        let mut sess = AudioSession::start(
            device_uid.as_str(),
            buffer_frames,
            &hw_pairs,
            graph,
            !self.state.app_volumes.is_empty(),
        )?;
        sess.update_gains(&self.state);
        if self.claim_output {
            self.health.claim_failed = !sess.claim_system_output(self.restore);
        }
        let actual_t = sess.telemetry();
        self.health.channels = actual_t.output_channel_count;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let actual_sr = SampleRate::clamp(actual_t.sample_rate as u32);
        if actual_sr == sample_rate {
            self.meters = meters;
        } else {
            self.sync_live_plugin_states();
            self.plugins.clear();
            let (rebuilt, _, new_meters) =
                Self::compile_graph(&self.state, &mut self.plugins, actual_sr);
            sess.publish_graph(rebuilt);
            self.meters = new_meters;
            let _ = reduce(&self.state, Event::SetSampleRate(actual_sr))
                .map(|(next, _)| self.state = next);
        }
        let is_wireless = actual_t.is_wireless != 0;
        let actual_buf = BufferFrames::clamp_pow2(actual_t.buffer_frames);
        if !is_wireless && actual_buf != buffer_frames {
            let _ = reduce(&self.state, Event::SetBufferFrames(actual_buf))
                .map(|(next, _)| self.state = next);
        }
        let (default_init, min_safety) =
            safety_for_rate(actual_t.buffer_frames, is_wireless, actual_sr);
        let seeded = self
            .state
            .learned_safety_offsets
            .get(&health::key(device_uid, &actual_t))
            .or_else(|| {
                (!is_wireless)
                    .then(|| self.state.learned_safety_offsets.get(device_uid.as_str()))
                    .flatten()
                    .filter(|&&frames| frames >= min_safety && frames <= default_init.frames())
            })
            .copied()
            .unwrap_or_else(|| default_init.frames())
            .max(min_safety);
        let initial_safety = SafetyOffsetFrames::clamp(seeded);
        self.tuner = SafetyOffsetTuner::new(initial_safety, min_safety);
        sess.set_requested_safety(initial_safety.frames());
        let (main, max) = self.plugins.path_latency(&self.state, self.health.channels);
        self.health.main_latency = main;
        sess.set_plugin_latency(max);
        self.active_uid = Some(device_uid.clone());
        self.last_callbacks = 0;

        self.health.open();
        self.session = Some(sess);
        self.configure_session_volume(devices, device_uid.as_str());
        Ok(())
    }
}
