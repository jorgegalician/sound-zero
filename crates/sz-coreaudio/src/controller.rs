//! Single-thread live controller bridging `sz-model` (`AppState` + `reconciler`),
//! `sz-dsp` (`SafetyOffsetTuner`), `sz-engine` (`CompiledGraph` + `AtomicOutputMeter`),
//! and `AudioSession`.
//! Thread: Main thread only (single writer of state, Invariant I6).

use crate::{
    AudioSession, CoreAudioError, SessionTelemetry, WORLD_EVT_DEVICE_DIED,
    WORLD_EVT_DEVICES_CHANGED, WORLD_EVT_RATE_CHANGED, list_devices,
};
use std::path::PathBuf;
use std::sync::Arc;
use sz_dsp::{SafetyOffsetTuner, StereoMeterState};
use sz_engine::meters::{AtomicOutputMeter, OutputMeterReading};
use sz_engine::{AudioProcessor, CompiledGraph, CompiledOutput};
use sz_host::safe_mode::SafeLoadGuard;
use sz_host::{HostFormat, HostedPlugin, PluginDescriptor};
use sz_model::reconciler::{ObservedWorld, ReconcileAction, reconcile};
use sz_model::reducer::{Event, reduce};
use sz_model::{
    AppState, DeviceUid, InputId, InputKind, PluginFormat, PluginSlot, PluginSlotStatus,
};
use sz_protocol::{ChannelPair, SafetyOffsetFrames, SampleRate};

#[derive(Debug, Clone)]
pub struct ControllerSnapshot {
    pub active_device_uid: Option<String>,
    pub telemetry: SessionTelemetry,
    pub meters: Vec<OutputMeterReading>,
    pub recovery_events: Vec<String>,
}

/// Single-writer controller reconciling desired `AppState` against live macOS `CoreAudio`.
#[derive(Debug)]
pub struct LiveController {
    state: AppState,
    session: Option<AudioSession>,
    active_uid: Option<DeviceUid>,
    claim_output: bool,
    meters: Vec<Arc<AtomicOutputMeter>>,
    tuner: SafetyOffsetTuner,
    last_callbacks: u64,
    last_late: u64,
}

impl LiveController {
    pub fn new(state: AppState, claim_output: bool) -> Self {
        let min_safety = state.buffer_frames.frames().saturating_add(16);
        let initial = SafetyOffsetFrames::clamp(state.buffer_frames.frames().saturating_add(32));
        Self {
            state,
            session: None,
            active_uid: None,
            claim_output,
            meters: Vec::new(),
            tuner: SafetyOffsetTuner::new(initial, min_safety),
            last_callbacks: 0,
            last_late: 0,
        }
    }

    /// Compiles desired `AppState` into an immutable RT `CompiledGraph` + atomic meter handles.
    pub fn compile_graph(
        state: &AppState,
        rate: SampleRate,
    ) -> (CompiledGraph, Vec<ChannelPair>, Vec<Arc<AtomicOutputMeter>>) {
        let mut hw_pairs = Vec::new();
        let mut hw_id_to_idx: Vec<(InputId, usize)> = Vec::new();
        for inp in &state.inputs {
            if let InputKind::Hardware { channels } = inp.kind {
                let idx = hw_pairs.len();
                hw_pairs.push(channels);
                hw_id_to_idx.push((inp.id.clone(), idx));
            }
        }

        let mut outputs = Vec::with_capacity(state.outputs.len());
        let mut meters = Vec::with_capacity(state.outputs.len());

        for out in &state.outputs {
            let reads_system = out.sources.iter().any(|s| *s == InputId::system());
            let mut hw_indices = Vec::new();
            for src in &out.sources {
                if let Some((_, idx)) = hw_id_to_idx.iter().find(|(id, _)| id == src) {
                    hw_indices.push(*idx);
                }
            }
            let chain = instantiate_chain(&out.chain, &state.blocked_plugin_ids, rate);
            let atomic_meter = Arc::new(AtomicOutputMeter::new(out.channels));
            meters.push(Arc::clone(&atomic_meter));
            outputs.push(CompiledOutput {
                channels: out.channels,
                bypassed: out.bypassed,
                reads_system,
                hardware_input_indices: hw_indices,
                chain,
                meter: StereoMeterState::new(rate),
                atomic_meter: Some(atomic_meter),
            });
        }

        let graph = CompiledGraph::new(rate, 4096, state.global_bypass, outputs);
        (graph, hw_pairs, meters)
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
                    self.session = None;
                    let (graph, hw_pairs, meters) = Self::compile_graph(&self.state, sample_rate);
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
                        let (rebuilt, _, new_meters) = Self::compile_graph(&self.state, actual_sr);
                        sess.publish_graph(rebuilt);
                        self.meters = new_meters;
                        let _ = reduce(&self.state, Event::SetSampleRate(actual_sr))
                            .map(|(next, _)| self.state = next);
                    }
                    self.active_uid = Some(device_uid.clone());
                    self.last_callbacks = 0;
                    self.last_late = 0;
                    self.session = Some(sess);
                    log.push(format!("opened {}", device_uid.as_str()));
                }
                ReconcileAction::StopHardwareDevice => {
                    self.session = None;
                    self.active_uid = None;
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
        let mut needs_reconcile = self.session.is_none();

        if let Some(ref mut sess) = self.session {
            let flags = sess.take_world_events();
            let t = sess.telemetry();

            if t.callbacks > 10 && t.driver_holding == 0 {
                events_log.push("coreaudiod restart detected -> reattaching".to_owned());
                self.session = None;
                self.active_uid = None;
                needs_reconcile = true;
            } else if (flags & WORLD_EVT_DEVICE_DIED) != 0 {
                events_log.push("active output disconnected -> reconciling fallback".to_owned());
                self.session = None;
                self.active_uid = None;
                needs_reconcile = true;
            } else if (flags & WORLD_EVT_RATE_CHANGED) != 0 {
                // Only reopen if the hardware's live nominal rate genuinely changed.
                let live_rate = self.active_uid.as_ref().and_then(|uid| {
                    list_devices()
                        .into_iter()
                        .find(|d| d.uid == uid.as_str())
                        .map(|d| d.nominal_sample_rate)
                });
                if live_rate.is_some_and(|r| (r - t.sample_rate).abs() > 1.0) {
                    events_log.push("sample rate changed on hardware -> reopening".to_owned());
                    self.session = None;
                    self.active_uid = None;
                    needs_reconcile = true;
                }
            } else if (flags & WORLD_EVT_DEVICES_CHANGED) != 0 {
                // Idempotent reconcile: keeps the live session untouched when target device is still active.
                needs_reconcile = true;
            } else {
                // Feed adaptive SafetyOffsetTuner on the Main thread.
                let delta_late = t.late_callbacks.saturating_sub(self.last_late);
                let delta_cb = t.callbacks.saturating_sub(self.last_callbacks);
                self.last_late = t.late_callbacks;
                self.last_callbacks = t.callbacks;

                let prev_safety = self.tuner.current();
                if delta_late > 0 {
                    let next = self.tuner.on_underrun();
                    if next != prev_safety {
                        sess.set_requested_safety(next.frames());
                        events_log
                            .push(format!("safety offset raised to {} frames", next.frames()));
                    }
                } else {
                    for _ in 0..delta_cb.min(256) {
                        let _ = self.tuner.on_clean_callback();
                    }
                    let next = self.tuner.current();
                    if next != prev_safety {
                        sess.set_requested_safety(next.frames());
                        events_log.push(format!(
                            "safety offset tightened to {} frames",
                            next.frames()
                        ));
                    }
                }
            }
        }

        if needs_reconcile {
            match self.reconcile_now() {
                Ok(mut l) => events_log.append(&mut l),
                Err(e) => events_log.push(format!("reconcile pending: {e:?}")),
            }
        }

        let telemetry = self
            .session
            .as_ref()
            .map_or_else(SessionTelemetry::default, AudioSession::telemetry);
        let meters = self.meters.iter().map(|m| m.take_snapshot()).collect();
        ControllerSnapshot {
            active_device_uid: self.active_uid.as_ref().map(|u| u.as_str().to_owned()),
            telemetry,
            meters,
            recovery_events: events_log,
        }
    }

    fn observe_world(&self, connected_devices: Vec<DeviceUid>) -> ObservedWorld {
        let t = self.session.as_ref().map(AudioSession::telemetry);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let active_rate = t.map(|x| SampleRate::clamp(x.sample_rate as u32));
        ObservedWorld {
            driver_attached: self.session.is_some(),
            virtual_device_visible: self.session.is_some(),
            system_output_is_sound_zero: self.claim_output && self.session.is_some(),
            active_device_uid: self.active_uid.clone(),
            active_sample_rate: active_rate,
            active_buffer_frames: t.map(|x| sz_protocol::BufferFrames::clamp_pow2(x.buffer_frames)),
            connected_devices,
        }
    }
}

fn app_support_dir() -> PathBuf {
    std::env::var("HOME").map_or_else(
        |_| std::env::temp_dir().join("SoundZero"),
        |h| PathBuf::from(h).join("Library/Application Support/SoundZero"),
    )
}

fn descriptor_from_slot(slot: &PluginSlot) -> Option<PluginDescriptor> {
    match slot.format {
        PluginFormat::AudioUnit => {
            let parts: Vec<&str> = slot.plugin_id.split(':').collect();
            if parts.len() != 4 || parts.first() != Some(&"au") {
                return None;
            }
            let au_type = u32::from_str_radix(parts.get(1)?, 16).ok()?;
            let au_subtype = u32::from_str_radix(parts.get(2)?, 16).ok()?;
            let au_manufacturer = u32::from_str_radix(parts.get(3)?, 16).ok()?;
            Some(PluginDescriptor {
                id: slot.plugin_id.clone(),
                name: slot.display_name.clone(),
                vendor: String::new(),
                format: HostFormat::AudioUnit,
                au_type,
                au_subtype,
                au_manufacturer,
                bundle_path: String::new(),
            })
        }
        PluginFormat::Vst3 => Some(PluginDescriptor {
            id: slot.plugin_id.clone(),
            name: slot.display_name.clone(),
            vendor: String::new(),
            format: HostFormat::Vst3,
            au_type: 0,
            au_subtype: 0,
            au_manufacturer: 0,
            bundle_path: slot.bundle_path.clone()?,
        }),
    }
}

fn instantiate_chain(
    slots: &[PluginSlot],
    blocked: &[String],
    rate: SampleRate,
) -> Vec<Box<dyn AudioProcessor>> {
    let data_dir = app_support_dir();
    let mut chain: Vec<Box<dyn AudioProcessor>> = Vec::new();
    for slot in slots {
        if slot.status != PluginSlotStatus::Healthy || blocked.contains(&slot.plugin_id) {
            continue;
        }
        let Some(desc) = descriptor_from_slot(slot) else {
            continue;
        };
        let _guard = SafeLoadGuard::enter(&data_dir, &slot.plugin_id);
        if let Ok(plugin) = HostedPlugin::open(&desc, rate, 4096) {
            chain.push(Box::new(plugin));
        }
    }
    chain
}
