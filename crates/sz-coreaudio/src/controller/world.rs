//! `LiveController` → `ObservedWorld` snapshot for the reconciler.
//! Thread: Main thread only.

use super::{ControllerSnapshot, LiveController};
use crate::{AudioDeviceInfo, AudioSession};
use std::time::{Duration, Instant};
use sz_model::reconciler::ObservedWorld;
use sz_model::{AppState, ChainOwner, DeviceUid};
use sz_protocol::{BufferFrames, SampleRate};

unsafe extern "C" {
    fn sz_ca_is_default_output_sound_zero() -> bool;
    fn sz_ca_is_virtual_device_visible() -> bool;
}

impl LiveController {
    pub(super) fn is_default_output_sound_zero() -> bool {
        unsafe { sz_ca_is_default_output_sound_zero() }
    }

    pub(super) fn is_virtual_device_visible() -> bool {
        unsafe { sz_ca_is_virtual_device_visible() }
    }

    /// Captures live AU/VST3 hex state blobs into `self.state` and syncs pool tracking so
    /// sleep/wake, rate changes, and `coreaudiod` restarts never lose unsaved edits.
    pub fn sync_live_plugin_states(&mut self) {
        for (owner, chain) in self.state.chains_mut() {
            for (idx, slot) in chain.iter_mut().enumerate() {
                if let Some(hex) = self.plugins.capture_and_sync_state_hex(&owner, idx, slot) {
                    slot.state_b64 = Some(hex);
                }
            }
        }
    }

    /// Includes the plug-ins' live settings, so a restart restores them exactly.
    pub fn snapshot_state_with_live_plugins(&self) -> AppState {
        let mut cloned = self.state.clone();
        for (owner, chain) in cloned.chains_mut() {
            for (idx, slot) in chain.iter_mut().enumerate() {
                if let Some(hex) = self.plugins.capture_state_hex(&owner, idx, slot) {
                    slot.state_b64 = Some(hex);
                }
            }
        }
        cloned
    }

    /// Replaces desired state for changes that need no graph rebuild: app levels, mutes, stars,
    /// presets and route gains. The gain worker and the running graph receive new gains at once.
    pub fn set_state_without_rebuild(&mut self, next: AppState) {
        if next.driver_app_volumes() != self.state.driver_app_volumes()
            && let Some(sess) = self.session.as_mut()
        {
            sess.update_gains(&next);
        }
        for route in &self.routes {
            route.apply(&next);
        }
        self.state = next;
    }

    pub fn open_plugin_editor(&self, owner: &ChainOwner, slot_index: usize) -> bool {
        let title = self
            .state
            .chain(owner)
            .and_then(|c| c.get(slot_index))
            .map_or("Plug-in", |s| {
                s.nickname.as_deref().unwrap_or(&s.display_name)
            });
        self.plugins.open_editor(owner, slot_index, title)
    }

    /// Keeps LUFS-S measured for the next ten seconds. Readings appear three seconds after the
    /// first request; whoever wants a continuous figure asks again before the ten are over (D40).
    pub fn request_loudness(&mut self) {
        self.loudness_until = Some(Instant::now() + Duration::from_secs(10));
    }

    /// Non-destructive read-only snapshot for `control.sock` `status`/`diagnostics` (never
    /// consumes world events, advances the safety tuner, triggers reconcile, or resets meters).
    pub fn snapshot_readonly(&self) -> ControllerSnapshot {
        let telemetry = self.live_telemetry();
        let meters = self
            .meters
            .iter()
            .map(crate::graph_compiler::NodeMeter::peek)
            .collect();
        ControllerSnapshot {
            active_device_uid: self.active_uid.as_ref().map(|u| u.as_str().to_owned()),
            telemetry,
            meters,
            recovery_events: self.health.events.clone(),
            apps: self.apps.current(&self.state),
            last_error: self.error(),
            slot_latency: self.health.slot_latency.clone(),
            mics: self.mics.readings.clone(),
        }
    }

    pub(super) fn observe_world(&self, devices: &[AudioDeviceInfo]) -> ObservedWorld {
        let t = self.session.as_ref().map(AudioSession::telemetry);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let active_rate = t.map(|x| SampleRate::clamp(x.sample_rate as u32));
        ObservedWorld {
            driver_attached: self.session.is_some(),
            virtual_device_visible: self.session.is_some() && Self::is_virtual_device_visible(),
            system_output_is_sound_zero: self.session.is_some()
                && Self::is_default_output_sound_zero(),
            active_device_uid: self.active_uid.clone(),
            active_sample_rate: active_rate,
            active_buffer_frames: t.map(|x| {
                observed_buffer(
                    x.is_wireless != 0,
                    self.requested_buffer,
                    self.state.buffer_frames,
                )
            }),
            // A headset whose microphone is open has one output channel, and still plays (D50).
            connected_devices: devices
                .iter()
                .filter(|d| d.output_channels > 0)
                .filter_map(|d| DeviceUid::new(d.uid.clone()).ok())
                .collect(),
            last_resort_device: last_resort(devices),
        }
    }
}

/// The output to use when every device the user chose is gone, so audio stays in Sound Zero (D44).
fn last_resort(devices: &[AudioDeviceInfo]) -> Option<DeviceUid> {
    devices
        .iter()
        .filter(|d| d.output_channels >= 2)
        .filter_map(|d| Some(((d.transport.last_resort_rank()?, !d.headphones), d)))
        .min_by_key(|(rank, _)| *rank)
        .and_then(|(_, d)| DeviceUid::new(d.uid.clone()).ok())
}

/// The buffer size the reconciler compares with the preference. It is the size that was asked for,
/// not the size granted: asking a device again for a size it already declined would reopen forever.
/// Wireless devices keep their own size, so the preference never reopens them.
fn observed_buffer(
    wireless: bool,
    requested: BufferFrames,
    preferred: BufferFrames,
) -> BufferFrames {
    if wireless { preferred } else { requested }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::transport::Transport;
    use sz_model::reconciler::{ReconcileAction, reconcile};

    #[test]
    fn declined_buffer_size_neither_reopens_nor_changes_the_preference()
    -> Result<(), sz_model::DomainError> {
        let uid = DeviceUid::new("Fallback")?;
        let mut state = AppState::initial();
        state.consent = sz_model::ConsentState::Granted;
        state.selected_device_uid = Some(uid.clone());
        state.buffer_frames = BufferFrames::F64;
        let reopens = |state: &AppState, wireless: bool, requested: BufferFrames| {
            let world = ObservedWorld {
                driver_attached: true,
                virtual_device_visible: true,
                system_output_is_sound_zero: true,
                active_device_uid: Some(uid.clone()),
                active_sample_rate: Some(state.sample_rate),
                active_buffer_frames: Some(observed_buffer(
                    wireless,
                    requested,
                    state.buffer_frames,
                )),
                connected_devices: vec![uid.clone()],
                last_resort_device: None,
            };
            reconcile(state, &world)
                .iter()
                .any(|a| matches!(a, ReconcileAction::OpenHardwareDevice { .. }))
        };
        // Asked for 64; whatever the device granted, there is nothing left to do.
        assert!(!reopens(&state, false, BufferFrames::F64));
        // The user picks another size: ask again, except on wireless.
        state.buffer_frames = BufferFrames::F128;
        assert!(reopens(&state, false, BufferFrames::F64));
        assert!(!reopens(&state, true, BufferFrames::F64));
        Ok(())
    }

    fn output(uid: &str, transport: Transport, output_channels: u32) -> AudioDeviceInfo {
        AudioDeviceInfo {
            device_id: 1,
            uid: uid.to_owned(),
            name: uid.to_owned(),
            output_channels,
            input_channels: 0,
            output_pair_names: Vec::new(),
            input_pair_names: Vec::new(),
            nominal_sample_rate: 48_000.0,
            is_default_output: false,
            is_built_in: transport == Transport::BuiltIn,
            transport,
            headphones: false,
            hardware_volume: None,
            hardware_mute: None,
        }
    }

    #[test]
    fn last_resort_prefers_built_in_and_never_picks_an_output_nobody_may_hear() {
        let pick =
            |devices: &[AudioDeviceInfo]| last_resort(devices).map(|uid| uid.as_str().to_owned());
        let mut devices = vec![
            output("Loopback", Transport::Virtual, 2),
            output("Multi-Output", Transport::Aggregate, 2),
            output("Living Room", Transport::AirPlay, 2),
            output("Microphone", Transport::BuiltIn, 0),
        ];
        assert_eq!(pick(&devices), None);
        // Each one added here is preferred to all before it.
        for (uid, transport) in [
            ("Monitor", Transport::Hdmi),
            ("Babyface", Transport::Usb),
            ("Speakers", Transport::BuiltIn),
        ] {
            devices.push(output(uid, transport, 2));
            assert_eq!(pick(&devices).as_deref(), Some(uid));
        }
        let mut jack = output("Headphone jack", Transport::BuiltIn, 2);
        jack.headphones = true;
        devices.push(jack);
        assert_eq!(pick(&devices).as_deref(), Some("Headphone jack"));
    }

    /// A call opens the headset's microphone, which leaves its output one channel.
    #[test]
    fn a_call_stays_on_the_chosen_headset() -> Result<(), sz_model::DomainError> {
        let ace = DeviceUid::new("Ace")?;
        let mut state = AppState::initial();
        state.consent = sz_model::ConsentState::Granted;
        state.selected_device_uid = Some(ace.clone());
        state.fallback_device_uid = Some(DeviceUid::new("Babyface")?);
        let ctrl = LiveController::new_with_data_dir(state, false, std::env::temp_dir());
        let opens = |channels: u32| {
            let world = ctrl.observe_world(&[
                output("Babyface", Transport::Usb, 14),
                output("Ace", Transport::Bluetooth, channels),
            ]);
            reconcile(ctrl.state(), &world)
                .into_iter()
                .find_map(|a| match a {
                    ReconcileAction::OpenHardwareDevice { device_uid, .. } => Some(device_uid),
                    _ => None,
                })
        };
        assert_eq!(opens(1), Some(ace));
        assert_eq!(opens(0), Some(DeviceUid::new("Babyface")?));
        Ok(())
    }
}
