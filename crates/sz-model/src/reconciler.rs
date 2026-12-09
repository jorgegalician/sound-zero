//! Kubernetes-style state reconciler: computes minimal actions to converge observed OS world
//! toward desired `AppState`.
//! Thread: Main thread (pure function).

use crate::{AppState, ConsentState, DeviceUid};
use sz_protocol::{BufferFrames, SampleRate};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedWorld {
    pub driver_attached: bool,
    pub virtual_device_visible: bool,
    pub system_output_is_sound_zero: bool,
    pub active_device_uid: Option<DeviceUid>,
    pub active_sample_rate: Option<SampleRate>,
    pub active_buffer_frames: Option<BufferFrames>,
    pub connected_devices: Vec<DeviceUid>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconcileAction {
    AttachDriver,
    SetSystemOutputToSoundZero,
    RestoreSystemOutputFromSoundZero,
    OpenHardwareDevice {
        device_uid: DeviceUid,
        sample_rate: SampleRate,
        buffer_frames: BufferFrames,
    },
    StopHardwareDevice,
}

/// Computes deterministic convergence actions from desired state vs observed hardware world.
pub fn reconcile(desired: &AppState, observed: &ObservedWorld) -> Vec<ReconcileAction> {
    let mut actions = Vec::new();

    // Invariant I5: never claim system output before explicit user consent.
    if desired.consent == ConsentState::Unclaimed {
        if observed.system_output_is_sound_zero {
            actions.push(ReconcileAction::RestoreSystemOutputFromSoundZero);
        }
        return actions;
    }

    if !observed.driver_attached {
        actions.push(ReconcileAction::AttachDriver);
    }

    let target_device = desired
        .selected_device_uid
        .as_ref()
        .filter(|uid| observed.connected_devices.contains(uid))
        .or_else(|| {
            desired
                .fallback_device_uid
                .as_ref()
                .filter(|uid| observed.connected_devices.contains(uid))
        });

    if let Some(uid) = target_device {
        let needs_reopen = observed.active_device_uid.as_ref() != Some(uid)
            || observed.active_sample_rate != Some(desired.sample_rate)
            || observed.active_buffer_frames != Some(desired.buffer_frames);
        if needs_reopen {
            actions.push(ReconcileAction::OpenHardwareDevice {
                device_uid: uid.clone(),
                sample_rate: desired.sample_rate,
                buffer_frames: desired.buffer_frames,
            });
        }
        if observed.virtual_device_visible && !observed.system_output_is_sound_zero {
            actions.push(ReconcileAction::SetSystemOutputToSoundZero);
        }
    } else {
        // Invariant I1: if no real device is available, do not trap system audio in Sound Zero.
        if observed.active_device_uid.is_some() {
            actions.push(ReconcileAction::StopHardwareDevice);
        }
        if observed.system_output_is_sound_zero {
            actions.push(ReconcileAction::RestoreSystemOutputFromSoundZero);
        }
    }

    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconciler_never_claims_output_without_consent() {
        let desired = AppState::initial();
        let observed = ObservedWorld {
            driver_attached: false,
            virtual_device_visible: true,
            system_output_is_sound_zero: false,
            active_device_uid: None,
            active_sample_rate: None,
            active_buffer_frames: None,
            connected_devices: Vec::new(),
        };
        assert_eq!(reconcile(&desired, &observed), Vec::new());
    }

    #[test]
    fn reconciler_releases_system_output_when_selected_device_disappears() {
        let mut desired = AppState::initial();
        desired.consent = ConsentState::Granted;
        if let Ok(uid) = DeviceUid::new("Babyface") {
            desired.selected_device_uid = Some(uid.clone());
            let observed = ObservedWorld {
                driver_attached: true,
                virtual_device_visible: true,
                system_output_is_sound_zero: true,
                active_device_uid: Some(uid),
                active_sample_rate: Some(SampleRate::HZ_48000),
                active_buffer_frames: Some(BufferFrames::F64),
                connected_devices: Vec::new(),
            };
            let actions = reconcile(&desired, &observed);
            assert!(actions.contains(&ReconcileAction::RestoreSystemOutputFromSoundZero));
            assert!(actions.contains(&ReconcileAction::StopHardwareDevice));
        }
    }

    #[test]
    fn reconciler_is_noop_when_active_device_already_matches_desired() {
        let mut desired = AppState::initial();
        desired.consent = ConsentState::Granted;
        if let Ok(uid) = DeviceUid::new("Babyface") {
            desired.selected_device_uid = Some(uid.clone());
            let observed = ObservedWorld {
                driver_attached: true,
                virtual_device_visible: true,
                system_output_is_sound_zero: true,
                active_device_uid: Some(uid.clone()),
                active_sample_rate: Some(desired.sample_rate),
                active_buffer_frames: Some(desired.buffer_frames),
                connected_devices: vec![uid],
            };
            assert_eq!(reconcile(&desired, &observed), Vec::new());

            // Changing ONLY sample rate or ONLY buffer size must trigger OpenHardwareDevice.
            let mut rate_mismatch = observed.clone();
            rate_mismatch.active_sample_rate = Some(SampleRate::HZ_96000);
            assert!(
                reconcile(&desired, &rate_mismatch)
                    .iter()
                    .any(|a| matches!(a, ReconcileAction::OpenHardwareDevice { .. }))
            );

            let mut buf_mismatch = observed;
            buf_mismatch.active_buffer_frames = Some(BufferFrames::F128);
            assert!(
                reconcile(&desired, &buf_mismatch)
                    .iter()
                    .any(|a| matches!(a, ReconcileAction::OpenHardwareDevice { .. }))
            );
        }
    }
}
