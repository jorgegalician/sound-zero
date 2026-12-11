//! `LiveController` side of the volume keys: hands the running session to `volume::sync_keys`.
//! Thread: Main thread only.

use super::LiveController;
use crate::volume::{self, HardwareVolume, VolumeScalar};

impl LiveController {
    /// Configures hardware volume elements on the active session for immediate listener forwarding.
    pub(super) fn configure_session_volume(
        &mut self,
        devices: &[crate::AudioDeviceInfo],
        uid: &str,
    ) {
        if let Some(ref mut sess) = self.session {
            let hv = devices
                .iter()
                .find(|d| d.uid == uid)
                .and_then(|d| d.hardware_volume);
            sess.configure_volume(hv);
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
}
