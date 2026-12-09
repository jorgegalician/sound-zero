//! `LiveController` side of the volume keys: hands the running session to `volume::sync_keys`.
//! Thread: Main thread only.

use super::LiveController;
use crate::volume::{self, HardwareVolume, VolumeScalar};

impl LiveController {
    /// Applies pending volume-key presses to `device` and returns its current volume.
    pub fn sync_device_volume(
        &mut self,
        device: Option<(u32, HardwareVolume)>,
    ) -> Option<VolumeScalar> {
        volume::sync_keys(self.session.as_mut(), device)
    }
}
