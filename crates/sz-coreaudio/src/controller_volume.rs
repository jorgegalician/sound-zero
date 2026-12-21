//! `LiveController` side of the volume & mute keys: hands the running session to `volume::sync_*`.
//! Thread: Main thread only.

use super::LiveController;
use crate::volume::{self, HardwareMute, HardwareVolume, VolumeScalar};

impl LiveController {
    /// Configures hardware volume & mute elements on the active session for immediate listener forwarding.
    pub(super) fn configure_session_volume(
        &mut self,
        devices: &[crate::AudioDeviceInfo],
        uid: &str,
    ) {
        if let Some(ref mut sess) = self.session {
            let dev = devices.iter().find(|d| d.uid == uid);
            sess.configure_volume(dev.and_then(|d| d.hardware_volume));
            sess.configure_mute(dev.and_then(|d| d.hardware_mute));
        }
    }

    /// Applies pending volume-key presses to `device` and returns its current volume.
    pub fn sync_device_volume(
        &mut self,
        device: Option<(u32, HardwareVolume)>,
    ) -> Option<VolumeScalar> {
        volume::sync_keys(self.session.as_mut(), device, &mut self.volume_settle)
    }

    /// Read-only device volume snapshot for `control.sock` (`szctl`) respecting recent settle writes.
    pub fn read_device_volume_readonly(
        &self,
        device: Option<(u32, HardwareVolume)>,
    ) -> Option<VolumeScalar> {
        if let Some(target) = self.volume_settle.peek_target() {
            return device.map(|_| target);
        }
        device.and_then(|(id, hv)| volume::read(id, hv))
    }

    /// Records a UI slider write so async Bluetooth readback doesn't bounce it back.
    pub fn note_volume_written(&mut self, v: VolumeScalar) {
        self.volume_settle.record_write(v);
        if let Some(ref mut sess) = self.session {
            sess.publish_volume(Some(v));
        }
    }

    /// Applies pending Mute-key presses to `device` and mirrors hardware mute back to the driver.
    pub fn sync_device_mute(&mut self, device: Option<(u32, HardwareMute)>) -> Option<bool> {
        volume::sync_mute(self.session.as_mut(), device, &mut self.mute_settle)
    }

    /// Read-only device mute snapshot for `control.sock` (`szctl`) respecting recent settle writes.
    pub fn read_device_mute_readonly(&self, device: Option<(u32, HardwareMute)>) -> Option<bool> {
        self.session.as_ref()?;
        if let Some(target) = self.mute_settle.peek_target() {
            return device.map(|_| target);
        }
        device.and_then(|(id, hm)| volume::read_mute(id, hm))
    }

    /// Records a mute command write so async Bluetooth readback doesn't bounce it back.
    pub fn note_mute_written(&mut self, muted: bool) {
        self.mute_settle.record_write(muted);
        if let Some(ref mut sess) = self.session {
            sess.publish_mute(Some(muted));
        }
    }

    /// Clicklessly sets hardware mute on `uid`, coordinating with the live RT ramp when active.
    pub fn set_device_mute(&mut self, uid: &str, muted: bool) -> Result<(), String> {
        let (device_id, channels) = crate::devices::output_for_uid(uid)?;
        let (_, hm) = volume::probe_controls(device_id, channels);
        let hm = hm.ok_or_else(|| "output device has no hardware mute control".to_owned())?;
        let ok = if self.active_uid.as_ref().is_some_and(|u| u.as_str() == uid)
            && let Some(ref mut sess) = self.session
        {
            sess.apply_hardware_mute(hm, muted)
        } else {
            volume::set_mute_for_uid(uid, muted).is_ok()
        };
        if !ok {
            return Err("CoreAudio rejected the mute change".to_owned());
        }
        self.note_mute_written(muted);
        Ok(())
    }

    /// Sets hardware volume on `uid`; raising above 0 also clicklessly clears any active mute.
    pub fn set_device_volume(&mut self, uid: &str, v: VolumeScalar) -> Result<(), String> {
        let (device_id, channels) = crate::devices::output_for_uid(uid)?;
        let (_, hm) = volume::probe_controls(device_id, channels);
        let was_muted =
            v.get() > 0.0 && hm.is_some_and(|m| volume::read_mute(device_id, m) == Some(true));
        if was_muted
            && let Some(hm) = hm
            && self.active_uid.as_ref().is_some_and(|u| u.as_str() == uid)
            && let Some(ref mut sess) = self.session
            && sess.apply_hardware_mute(hm, false)
        {
            self.note_mute_written(false);
        }
        let unmuted = volume::set_for_uid(uid, v)?;
        self.note_volume_written(v);
        if unmuted || was_muted {
            self.note_mute_written(false);
        }
        Ok(())
    }
}
