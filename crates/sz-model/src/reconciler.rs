//! State reconciler: the smallest set of actions that moves the observed OS world toward the
//! desired `AppState`.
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
    /// Where to play when neither the selected nor the fallback device is connected (D44).
    pub last_resort_device: Option<DeviceUid>,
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
        })
        .or(observed.last_resort_device.as_ref());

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
    use crate::DomainError;

    /// Everything running on `uid` exactly as desired.
    fn granted_and_running(uid: &str) -> Result<(AppState, ObservedWorld), DomainError> {
        let uid = DeviceUid::new(uid)?;
        let mut desired = AppState::initial();
        desired.consent = ConsentState::Granted;
        desired.selected_device_uid = Some(uid.clone());
        let observed = ObservedWorld {
            driver_attached: true,
            virtual_device_visible: true,
            system_output_is_sound_zero: true,
            active_device_uid: Some(uid.clone()),
            active_sample_rate: Some(desired.sample_rate),
            active_buffer_frames: Some(desired.buffer_frames),
            connected_devices: vec![uid],
            last_resort_device: None,
        };
        Ok((desired, observed))
    }

    fn reopens_hardware(desired: &AppState, observed: &ObservedWorld) -> bool {
        reconcile(desired, observed)
            .iter()
            .any(|a| matches!(a, ReconcileAction::OpenHardwareDevice { .. }))
    }

    #[test]
    fn reconciler_never_claims_output_without_consent() -> Result<(), DomainError> {
        let desired = AppState::initial();
        let observed = ObservedWorld {
            driver_attached: false,
            virtual_device_visible: true,
            system_output_is_sound_zero: false,
            active_device_uid: None,
            active_sample_rate: None,
            active_buffer_frames: None,
            connected_devices: Vec::new(),
            last_resort_device: Some(DeviceUid::new("Speakers")?),
        };
        assert_eq!(reconcile(&desired, &observed), Vec::new());
        Ok(())
    }

    /// The selected headset goes in its case while the remembered fallback is another headset that is off.
    #[test]
    fn losing_every_remembered_device_plays_on_the_last_resort() -> Result<(), DomainError> {
        let (mut desired, mut observed) = granted_and_running("AirPods")?;
        let speakers = DeviceUid::new("Speakers")?;
        desired.fallback_device_uid = Some(DeviceUid::new("Sonos Ace")?);
        observed.connected_devices = vec![speakers.clone()];
        observed.last_resort_device = Some(speakers.clone());
        let open = |device_uid| ReconcileAction::OpenHardwareDevice {
            device_uid,
            sample_rate: desired.sample_rate,
            buffer_frames: desired.buffer_frames,
        };
        assert_eq!(
            reconcile(&desired, &observed),
            vec![open(speakers.clone())],
            "macOS output must stay on Sound Zero"
        );

        // A remembered device wins as soon as it is back.
        observed.active_device_uid = Some(speakers);
        assert_eq!(reconcile(&desired, &observed), Vec::new());
        for uid in ["Sonos Ace", "AirPods"] {
            let uid = DeviceUid::new(uid)?;
            observed.connected_devices.push(uid.clone());
            assert_eq!(reconcile(&desired, &observed), vec![open(uid)]);
        }
        Ok(())
    }

    #[test]
    fn reconciler_releases_system_output_when_no_output_is_left() -> Result<(), DomainError> {
        let (desired, mut observed) = granted_and_running("Babyface")?;
        observed.connected_devices.clear();
        let actions = reconcile(&desired, &observed);
        assert!(actions.contains(&ReconcileAction::RestoreSystemOutputFromSoundZero));
        assert!(actions.contains(&ReconcileAction::StopHardwareDevice));
        Ok(())
    }

    #[test]
    fn reconciler_reopens_hardware_only_when_rate_or_buffer_differ() -> Result<(), DomainError> {
        let (desired, observed) = granted_and_running("Babyface")?;
        assert_eq!(reconcile(&desired, &observed), Vec::new());

        let mut other_rate = observed.clone();
        other_rate.active_sample_rate = Some(SampleRate::HZ_96000);
        assert!(reopens_hardware(&desired, &other_rate));

        let mut other_buffer = observed;
        other_buffer.active_buffer_frames = Some(BufferFrames::F128);
        assert!(reopens_hardware(&desired, &other_buffer));
        Ok(())
    }
}
