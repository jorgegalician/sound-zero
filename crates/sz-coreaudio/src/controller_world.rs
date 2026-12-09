//! `LiveController` → `ObservedWorld` snapshot for the reconciler.
//! Thread: Main thread only.

use super::LiveController;
use crate::AudioSession;
use sz_model::DeviceUid;
use sz_model::reconciler::ObservedWorld;
use sz_protocol::SampleRate;

impl LiveController {
    pub(super) fn observe_world(&self, connected_devices: Vec<DeviceUid>) -> ObservedWorld {
        let t = self.session.as_ref().map(AudioSession::telemetry);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let active_rate = t.map(|x| SampleRate::clamp(x.sample_rate as u32));
        ObservedWorld {
            driver_attached: self.session.is_some(),
            virtual_device_visible: self.session.is_some(),
            system_output_is_sound_zero: self.claim_output && self.session.is_some(),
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
