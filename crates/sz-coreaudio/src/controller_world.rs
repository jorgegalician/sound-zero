//! `LiveController` → `ObservedWorld` snapshot for the reconciler.
//! Thread: Main thread only.

use super::{ControllerSnapshot, LiveController};
use crate::AudioSession;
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

    /// Captures live AU/VST3 hex state blobs across all outputs so restarts restore exact settings.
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

    /// Opens the live native macOS editor window for a plug-in slot on the Main thread.
    pub fn open_plugin_editor(&self, owner: &ChainOwner, slot_index: usize) -> bool {
        let title = self
            .state
            .chain(owner)
            .and_then(|c| c.get(slot_index))
            .map_or("Plug-in", |s| s.display_name.as_str());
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
        }
    }

    pub(super) fn observe_world(&self, connected_devices: Vec<DeviceUid>) -> ObservedWorld {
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
            connected_devices,
        }
    }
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
}
