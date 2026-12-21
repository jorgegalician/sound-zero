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
use sz_dsp::SafetyOffsetTuner;
use sz_engine::CompiledGraph;
use sz_model::reconciler::{ReconcileAction, reconcile};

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
    restore: [u32; 2],
    meters: Vec<NodeMeter>,
    plugins: PluginPool,
    tuner: SafetyOffsetTuner,
    last_callbacks: u64,
    health: health::Health,
    incidents: incidents::IncidentHistory,
    last_error: Option<String>,
    last_reconcile_attempt: Option<Instant>,
    sleeping: bool,
    volume_settle: crate::volume::VolumeSettle,
    mute_settle: crate::volume::MuteSettle,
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
            restore: [0; 2],
            meters: Vec::new(),
            plugins: PluginPool::with_data_dir(data_dir),
            tuner: SafetyOffsetTuner::new(initial, min_safety),
            last_callbacks: 0,
            health: health::Health::default(),
            incidents: incidents::IncidentHistory::default(),
            last_error: None,
            last_reconcile_attempt: None,
            sleeping: false,
            volume_settle: crate::volume::VolumeSettle::default(),
            mute_settle: crate::volume::MuteSettle::default(),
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

    pub fn data_dir(&self) -> &std::path::Path {
        self.plugins.data_dir()
    }

    pub fn handle_sleep(&mut self) {
        self.sync_live_plugin_states();
        self.plugins.clear_active_sentinel();
        self.volume_settle.clear();
        self.mute_settle.clear();
        self.sleeping = true;
        self.close_session();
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
            self.mute_settle.clear();
        }
        let prev_state = self.state.clone();
        self.state = next;
        if let Some(c) = claim_output {
            self.claim_output = c;
        }

        let mut need_graph_publish = true;
        if hw_inputs_changed || device_or_buf_changed || self.session.is_none() {
            if hw_inputs_changed {
                self.close_session();
                self.active_uid = None;
            }
            let log = self.reconcile_now()?;
            need_graph_publish = !log.iter().any(|entry| entry.starts_with("opened "));
        }
        if need_graph_publish && let Some(ref mut sess) = self.session {
            let t = sess.telemetry();
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let rate = SampleRate::clamp(t.sample_rate as u32);
            let (graph, _, meters) = crate::graph_compiler::compile_graph_transition(
                Some(&prev_state),
                &self.state,
                &mut self.plugins,
                rate,
            );
            let (main, max) = self.plugins.path_latency(&self.state, self.health.channels);
            self.health.main_latency = main;
            sess.set_plugin_latency(max);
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
        self.last_reconcile_attempt = Some(Instant::now());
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
                    self.open_device(&device_uid, sample_rate, buffer_frames, &devices)?;
                    log.push(format!("opened {}", device_uid.as_str()));
                }
                ReconcileAction::StopHardwareDevice => {
                    self.close_session();
                    self.active_uid = None;
                    self.volume_settle.clear();
                    self.mute_settle.clear();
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
                        self.health.claim_failed = !s.claim_system_output(self.restore);
                    }
                }
                ReconcileAction::AttachDriver => {}
            }
        }
        Ok(log)
    }

    // A headset can regain stereo without a device-list event. Stream listeners
    // follow the active fallback, so probe only the pending UID at the retry cadence.
    fn retry_due(&mut self, now: Instant, stereo: impl FnOnce(&str) -> bool) -> bool {
        if self.sleeping
            || self.state.consent != sz_model::ConsentState::Granted
            || self
                .last_reconcile_attempt
                .is_some_and(|t| now.duration_since(t) < Duration::from_secs(1))
        {
            return false;
        }
        let Some(active) = &self.active_uid else {
            return true;
        };
        let Some(selected) = &self.state.selected_device_uid else {
            return false;
        };
        if active == selected {
            return false;
        }
        self.last_reconcile_attempt = Some(now);
        stereo(selected.as_str())
    }

    /// Periodic Main-thread tick: handles hardware unplug, rate changes, `coreaudiod` restarts,
    /// adaptive safety-offset tuning, and returns live telemetry + per-output peak/LUFS meters.
    pub fn tick(&mut self) -> ControllerSnapshot {
        let mut events_log = Vec::new();
        let mut tuning = None;
        let mut needs_reconcile = self.retry_due(Instant::now(), |uid| {
            crate::devices::output_for_uid(uid).is_ok_and(|(_, channels)| channels >= 2)
        });

        self.refresh_latency();
        if let Some(ref mut sess) = self.session {
            let flags = sess.take_world_events();
            let t = self.health.totals(sess.telemetry());
            self.incidents
                .collect(sess, self.active_uid.as_ref(), &t, true);
            let reopen_reason = if self.health.wrong_rate(&t) {
                Some("virtual and hardware rates disagree -> reopening")
            } else if self.health.stalled(&t) {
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
                if self.claim_output {
                    self.restore = sess.disarm_restore_on_drop();
                }
                self.close_session();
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
                let delta = t.active_callbacks.saturating_sub(self.last_callbacks);
                self.last_callbacks = t.active_callbacks;
                if t.applied_safety_frames == t.requested_safety_frames
                    && let Some(frames) =
                        self.health
                            .tune(&mut self.tuner, &t, sess.take_shortfall(), delta)
                {
                    health::remember(&mut self.state, self.active_uid.as_ref(), &t, frames);
                    sess.set_requested_safety(frames);
                    tuning = Some(frames);
                }
            }
        }

        if needs_reconcile {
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

        self.health.record(&events_log);
        if let Some(frames) = tuning {
            events_log.push(format!("safety offset adjusted to {frames} frames"));
        }
        let telemetry = self.live_telemetry();
        let meters = self.meters.iter().map(NodeMeter::take).collect();
        let apps = self.sync_apps();
        ControllerSnapshot {
            apps,
            active_device_uid: self.active_uid.as_ref().map(|u| u.as_str().to_owned()),
            telemetry,
            meters,
            recovery_events: events_log,
            last_error: self.error(),
        }
    }
}

#[path = "controller_apps.rs"]
pub mod apps;
#[path = "controller_health.rs"]
mod health;
#[path = "controller_incidents.rs"]
pub mod incidents;
#[path = "controller_open.rs"]
mod open;
#[path = "controller_volume.rs"]
mod volume_keys;
#[path = "controller_world.rs"]
mod world;

#[cfg(test)]
#[path = "controller_tests.rs"]
mod controller_tests;
