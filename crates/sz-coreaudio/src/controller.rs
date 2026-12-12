//! Single-thread live controller bridging `sz-model` (`AppState` + `reconciler`),
//! `sz-dsp` (`SafetyOffsetTuner`), `sz-engine` (`CompiledGraph` + `AtomicOutputMeter`),
//! `PluginPool` (live AU/VST3 instances & editor windows), and `AudioSession`.
//! Thread: Main thread only (single writer of state, Invariant I6).

use crate::graph_compiler::{NodeMeter, NodeMeterReading};
use crate::graph_compiler::{format_controller_error, hardware_input_pairs};
use crate::plugin_pool::{PluginPool, app_support_dir};
use crate::{
    AudioSession, CoreAudioError, SessionTelemetry, WORLD_EVT_DEFAULT_CHANGED,
    WORLD_EVT_DEVICE_DIED, WORLD_EVT_DEVICES_CHANGED, WORLD_EVT_RATE_CHANGED,
    WORLD_EVT_STREAM_CONFIG_CHANGED, list_devices,
};
use std::time::{Duration, Instant};
use sz_dsp::{SafetyOffsetTuner, compute_safety_floor};
use sz_engine::CompiledGraph;
use sz_model::reconciler::{ReconcileAction, reconcile};
use sz_model::reducer::{Event, reduce};
use sz_model::{AppState, DeviceUid};
use sz_protocol::{BufferFrames, ChannelPair, SafetyOffsetFrames, SampleRate};

#[derive(Debug, Clone)]
pub struct ControllerSnapshot {
    pub active_device_uid: Option<String>,
    pub telemetry: SessionTelemetry,
    pub meters: Vec<NodeMeterReading>,
    pub recovery_events: Vec<String>,
    pub last_error: Option<String>,
    /// Favourites plus apps heard in the last 10 s (read-only snapshots repeat the last tick's).
    pub apps: Vec<apps::AppLevel>,
}

/// Single-writer controller reconciling desired `AppState` against live macOS `CoreAudio`.
#[derive(Debug)]
pub struct LiveController {
    state: AppState,
    session: Option<AudioSession>,
    active_uid: Option<DeviceUid>,
    claim_output: bool,
    meters: Vec<NodeMeter>,
    plugins: PluginPool,
    tuner: SafetyOffsetTuner,
    last_callbacks: u64,
    last_late: u64,
    last_error: Option<String>,
    last_reconcile_attempt: Option<Instant>,
    sleeping: bool,
    volume_settle: crate::volume::VolumeSettle,
    apps: apps::AppTracker,
}

impl LiveController {
    pub fn new(state: AppState, claim_output: bool) -> Self {
        Self::new_with_data_dir(state, claim_output, app_support_dir())
    }

    pub fn new_with_data_dir(
        state: AppState,
        claim_output: bool,
        data_dir: std::path::PathBuf,
    ) -> Self {
        let min_safety = state.buffer_frames.frames().saturating_add(16);
        let initial = SafetyOffsetFrames::clamp(state.buffer_frames.frames().saturating_add(32));
        Self {
            state,
            session: None,
            active_uid: None,
            claim_output,
            meters: Vec::new(),
            plugins: PluginPool::with_data_dir(data_dir),
            tuner: SafetyOffsetTuner::new(initial, min_safety),
            last_callbacks: 0,
            last_late: 0,
            last_error: None,
            last_reconcile_attempt: None,
            sleeping: false,
            volume_settle: crate::volume::VolumeSettle::default(),
            apps: apps::AppTracker::default(),
        }
    }

    /// The device audio is running on (may differ from the selection after a fallback).
    pub fn active_device_uid(&self) -> Option<&DeviceUid> {
        self.active_uid.as_ref()
    }

    pub fn state(&self) -> &AppState {
        &self.state
    }

    pub fn handle_sleep(&mut self) {
        self.sync_live_plugin_states();
        self.plugins.clear_active_sentinel();
        self.volume_settle.clear();
        self.sleeping = true;
        self.session = None;
        self.active_uid = None;
        self.last_error = None;
    }

    pub fn handle_wake(&mut self) {
        self.sleeping = false;
        self.last_reconcile_attempt = None;
        let _ = self.reconcile_now();
    }

    /// Replaces desired `AppState` and either hot-swaps the RT `CompiledGraph` wait-free
    /// (preserving open AU/VST3 editor windows!) or reconciles hardware when device/buffer/inputs changed.
    pub fn set_state(
        &mut self,
        next: AppState,
        claim_output: Option<bool>,
    ) -> Result<(), CoreAudioError> {
        let hw_inputs_changed = hardware_input_pairs(&self.state) != hardware_input_pairs(&next);
        let device_changed = self.state.selected_device_uid != next.selected_device_uid;
        let device_or_buf_changed = device_changed
            || self.state.buffer_frames != next.buffer_frames
            || self.state.consent != next.consent;
        if device_changed {
            self.volume_settle.clear();
        }
        self.state = next;
        if let Some(c) = claim_output {
            self.claim_output = c;
        }

        if hw_inputs_changed || device_or_buf_changed || self.session.is_none() {
            if hw_inputs_changed {
                self.session = None;
                self.active_uid = None;
            }
            let _ = self.reconcile_now()?;
        } else if let Some(ref mut sess) = self.session {
            let t = sess.telemetry();
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let rate = SampleRate::clamp(t.sample_rate as u32);
            let (graph, _, meters) = Self::compile_graph(&self.state, &mut self.plugins, rate);
            sess.set_plugin_latency(self.plugins.max_latency_frames(&self.state));
            sess.publish_graph(graph);
            self.meters = meters;
        }
        Ok(())
    }

    /// Compiles desired `AppState` into an immutable RT `CompiledGraph` + atomic meter handles.
    pub fn compile_graph(
        state: &AppState,
        pool: &mut PluginPool,
        rate: SampleRate,
    ) -> (CompiledGraph, Vec<ChannelPair>, Vec<NodeMeter>) {
        crate::graph_compiler::compile_graph(state, pool, rate)
    }

    /// Starts or reconciles the live session once against current hardware.
    pub fn reconcile_now(&mut self) -> Result<Vec<String>, CoreAudioError> {
        let mut log = Vec::new();
        let devices = list_devices();
        let connected: Vec<DeviceUid> = devices
            .iter()
            .filter(|d| d.output_channels >= 2)
            .filter_map(|d| DeviceUid::new(d.uid.clone()).ok())
            .collect();

        let observed = self.observe_world(connected);
        let actions = reconcile(&self.state, &observed);
        for action in actions {
            match action {
                ReconcileAction::OpenHardwareDevice {
                    device_uid,
                    sample_rate,
                    buffer_frames,
                } => {
                    if self.claim_output
                        && let Some(ref mut prev) = self.session
                    {
                        prev.disarm_restore_on_drop();
                    }
                    self.session = None;
                    self.active_uid = None;
                    self.volume_settle.clear();
                    self.sync_live_plugin_states();
                    self.plugins.clear();
                    let (graph, hw_pairs, meters) =
                        Self::compile_graph(&self.state, &mut self.plugins, sample_rate);
                    let mut sess =
                        AudioSession::start(device_uid.as_str(), buffer_frames, &hw_pairs, graph)?;
                    if self.claim_output {
                        let _ = sess.claim_system_output();
                    }
                    let actual_t = sess.telemetry();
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
                        compute_safety_floor(actual_t.buffer_frames, is_wireless);
                    let seeded = self
                        .state
                        .learned_safety_offsets
                        .get(device_uid.as_str())
                        .copied()
                        .unwrap_or_else(|| default_init.frames())
                        .max(min_safety);
                    let initial_safety = SafetyOffsetFrames::clamp(seeded);
                    self.tuner = SafetyOffsetTuner::new(initial_safety, min_safety);
                    sess.set_requested_safety(initial_safety.frames());
                    sess.set_plugin_latency(self.plugins.max_latency_frames(&self.state));
                    self.active_uid = Some(device_uid.clone());
                    self.last_callbacks = 0;
                    self.last_late = 0;
                    self.session = Some(sess);
                    self.configure_session_volume(&devices, device_uid.as_str());
                    log.push(format!("opened {}", device_uid.as_str()));
                }
                ReconcileAction::StopHardwareDevice => {
                    self.session = None;
                    self.active_uid = None;
                    self.volume_settle.clear();
                    self.sync_live_plugin_states();
                    self.plugins.clear();
                    log.push("stopped hardware device (no connected output)".to_owned());
                }
                ReconcileAction::RestoreSystemOutputFromSoundZero => {
                    if let Some(ref mut s) = self.session {
                        s.restore_system_output();
                        log.push("restored system default output".to_owned());
                    }
                }
                ReconcileAction::SetSystemOutputToSoundZero => {
                    if self.claim_output
                        && let Some(ref mut s) = self.session
                    {
                        let _ = s.claim_system_output();
                    }
                }
                ReconcileAction::AttachDriver => {}
            }
        }
        Ok(log)
    }

    /// Periodic Main-thread tick: handles hardware unplug, rate changes, `coreaudiod` restarts,
    /// adaptive safety-offset tuning, and returns live telemetry + per-output peak/LUFS meters.
    pub fn tick(&mut self) -> ControllerSnapshot {
        let mut events_log = Vec::new();
        let retry_due = self
            .last_reconcile_attempt
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
        let mut needs_reconcile = !self.sleeping
            && self.session.is_none()
            && self.state.consent == sz_model::ConsentState::Granted
            && retry_due;

        if let Some(ref mut sess) = self.session {
            let flags = sess.take_world_events();
            let t = sess.telemetry();
            let reopen_reason = if t.callbacks > 10 && t.driver_holding == 0 {
                Some("coreaudiod restart detected -> reattaching")
            } else if (flags & WORLD_EVT_DEVICE_DIED) != 0 {
                Some("active output disconnected -> reconciling fallback")
            } else if (flags & WORLD_EVT_STREAM_CONFIG_CHANGED) != 0 {
                Some("stream channel configuration changed -> reopening")
            } else if (flags & WORLD_EVT_RATE_CHANGED) != 0
                && self.active_uid.as_ref().is_some_and(|uid| {
                    list_devices()
                        .into_iter()
                        .find(|d| d.uid == uid.as_str())
                        .is_some_and(|d| (d.nominal_sample_rate - t.sample_rate).abs() > 1.0)
                })
            {
                Some("sample rate changed on hardware -> reopening")
            } else {
                None
            };

            if let Some(reason) = reopen_reason {
                events_log.push(reason.to_owned());
                self.session = None;
                self.active_uid = None;
                needs_reconcile = true;
            } else if (flags & WORLD_EVT_DEVICES_CHANGED) != 0 {
                needs_reconcile = true;
            } else if (flags & WORLD_EVT_DEFAULT_CHANGED) != 0
                && self.claim_output
                && Self::is_virtual_device_visible()
                && !Self::is_default_output_sound_zero()
            {
                events_log.push("system default output changed -> reconciling".to_owned());
                needs_reconcile = true;
            } else {
                let delta_late = t.late_callbacks.saturating_sub(self.last_late);
                let delta_cb = t.callbacks.saturating_sub(self.last_callbacks);
                self.last_late = t.late_callbacks;
                self.last_callbacks = t.callbacks;
                if let Some(frames) = Self::step_safety_tuner(
                    &mut self.tuner,
                    &mut self.state,
                    self.active_uid.as_ref(),
                    delta_late,
                    delta_cb,
                ) {
                    sess.set_requested_safety(frames);
                    events_log.push(format!("safety offset adjusted to {frames} frames"));
                }
            }
        }

        if needs_reconcile {
            self.last_reconcile_attempt = Some(Instant::now());
            match self.reconcile_now() {
                Ok(mut l) => {
                    self.last_error = None;
                    events_log.append(&mut l);
                }
                Err(e) => {
                    let msg = format_controller_error(&e);
                    self.last_error = Some(msg.clone());
                    events_log.push(msg);
                }
            }
        } else if self.session.is_some() {
            self.last_error = None;
        }

        let telemetry = self
            .session
            .as_ref()
            .map_or_else(SessionTelemetry::default, AudioSession::telemetry);
        let meters = self.meters.iter().map(NodeMeter::take).collect();
        let apps = self.sync_apps();
        ControllerSnapshot {
            apps,
            active_device_uid: self.active_uid.as_ref().map(|u| u.as_str().to_owned()),
            telemetry,
            meters,
            recovery_events: events_log,
            last_error: self
                .last_error
                .clone()
                .or_else(|| self.plugins.last_load_error().map(str::to_owned)),
        }
    }

    fn step_safety_tuner(
        tuner: &mut SafetyOffsetTuner,
        state: &mut AppState,
        active_uid: Option<&DeviceUid>,
        delta_late: u64,
        delta_cb: u64,
    ) -> Option<u32> {
        let prev = tuner.current();
        let next = if delta_late > 0 {
            tuner.on_underrun()
        } else {
            for _ in 0..delta_cb.min(256) {
                let _ = tuner.on_clean_callback();
            }
            tuner.current()
        };
        if next == prev {
            return None;
        }
        if let Some(uid) = active_uid {
            let ev = Event::RecordLearnedSafetyOffset {
                device_uid: uid.clone(),
                safety_frames: next.frames(),
            };
            let _ = reduce(state, ev).map(|(n, _)| *state = n);
        }
        Some(next.frames())
    }
}

#[path = "controller_apps.rs"]
pub mod apps;
#[path = "controller_volume.rs"]
mod volume_keys;
#[path = "controller_world.rs"]
mod world;

#[cfg(test)]
#[path = "controller_tests.rs"]
mod controller_tests;
