//! `LiveController` → `ObservedWorld` snapshot for the reconciler.
//! Thread: Main thread only.

use super::{ControllerSnapshot, LiveController};
use crate::{AudioSession, SessionTelemetry};
use sz_model::reconciler::ObservedWorld;
use sz_model::{AppState, DeviceUid, OutputId};
use sz_protocol::SampleRate;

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
        for out in &mut self.state.outputs {
            for (idx, slot) in out.chain.iter_mut().enumerate() {
                if let Some(hex) = self.plugins.capture_and_sync_state_hex(&out.id, idx) {
                    slot.state_b64 = Some(hex);
                }
            }
        }
    }

    /// Captures live AU/VST3 hex state blobs across all outputs so restarts restore exact settings.
    pub fn snapshot_state_with_live_plugins(&self) -> AppState {
        let mut cloned = self.state.clone();
        for out in &mut cloned.outputs {
            for (idx, slot) in out.chain.iter_mut().enumerate() {
                if let Some(hex) = self.plugins.capture_state_hex(&out.id, idx) {
                    slot.state_b64 = Some(hex);
                }
            }
        }
        cloned
    }

    /// Opens the live native macOS editor window for a plug-in slot on the Main thread.
    pub fn open_plugin_editor(&self, output_id: &OutputId, slot_index: usize) -> bool {
        let title = self
            .state
            .outputs
            .iter()
            .find(|o| &o.id == output_id)
            .and_then(|o| o.chain.get(slot_index))
            .map_or("Plug-in", |s| s.display_name.as_str());
        self.plugins.open_editor(output_id, slot_index, title)
    }

    /// Snapshots live plug-in state hex for every slot on `output_id` (for saving presets).
    pub fn capture_output_chain_states(
        &self,
        output_id: &OutputId,
    ) -> Option<Vec<sz_model::PluginSlot>> {
        self.snapshot_state_with_live_plugins()
            .outputs
            .into_iter()
            .find(|o| &o.id == output_id)
            .map(|o| o.chain)
    }
    /// Non-destructive read-only snapshot for `control.sock` `status`/`diagnostics` (never
    /// consumes world events, advances the safety tuner, triggers reconcile, or resets meters).
    pub fn snapshot_readonly(&self) -> ControllerSnapshot {
        let telemetry = self
            .session
            .as_ref()
            .map_or_else(SessionTelemetry::default, AudioSession::telemetry);
        let meters = self.meters.iter().map(|m| m.peek_snapshot()).collect();
        ControllerSnapshot {
            active_device_uid: self.active_uid.as_ref().map(|u| u.as_str().to_owned()),
            telemetry,
            meters,
            recovery_events: Vec::new(),
            last_error: self
                .last_error
                .clone()
                .or_else(|| self.plugins.last_load_error().map(str::to_owned)),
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
                if x.is_wireless != 0 {
                    self.state.buffer_frames
                } else {
                    sz_protocol::BufferFrames::clamp_pow2(x.buffer_frames)
                }
            }),
            connected_devices,
        }
    }
}
