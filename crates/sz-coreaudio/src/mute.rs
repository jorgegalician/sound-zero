//! Output device hardware mute (`kAudioDevicePropertyMute`) and Mute-key mirror (`SZ_OBJ_MUTE`).
//! Mirrors the device's own mute control using the same consumer-device policy as `HardwareVolume`
//! (audio interfaces keep `None`, D10/D11/D30).
//! Thread: Main thread.

use super::{HardwareVolume, VOLUME_SETTLE_WINDOW, probe_controls};
use std::time::Instant;

/// Which `kAudioDevicePropertyMute` elements carry a consumer device's own mute control.
/// Probed independently of `HardwareVolume`: e.g., `AirPods` Pro expose stereo volume (1, 2)
/// alongside a single main mute control (0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareMute {
    /// One control on the main element (0).
    Main,
    /// Per-channel controls on elements 1 and 2, toggled together.
    Stereo,
}

impl HardwareMute {
    pub fn resolve(
        transport: u32,
        output_channels: u32,
        main_settable: bool,
        stereo_settable: bool,
    ) -> Option<Self> {
        HardwareVolume::resolve(transport, output_channels, main_settable, stereo_settable).map(
            |hv| match hv {
                HardwareVolume::Main => Self::Main,
                HardwareVolume::Stereo => Self::Stereo,
            },
        )
    }

    const fn elements(self) -> (u32, u32) {
        match self {
            Self::Main => (0, 1),
            Self::Stereo => (1, 2),
        }
    }
}

/// Result of one mute poll (`sz_ca_mute_sync_t`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MuteSync {
    None,
    Written(bool),
    Mirrored(bool),
    Settling,
    Busy(bool),
}

unsafe extern "C" {
    fn sz_ca_mute_get(device_id: u32, first: u32, count: u32, out_muted: *mut bool) -> bool;
    fn sz_ca_mute_set(device_id: u32, first: u32, count: u32, muted: bool) -> bool;
    fn sz_ca_session_configure_mute(session: *mut crate::RawSession, first: u32, count: u32);
    fn sz_ca_session_sync_mute(
        session: *mut crate::RawSession,
        first: u32,
        count: u32,
        settling: bool,
        out_muted: *mut bool,
    ) -> u32;
    fn sz_ca_session_publish_mute(session: *mut crate::RawSession, settable: bool, muted: bool);
    fn sz_ca_session_apply_mute(
        session: *mut crate::RawSession,
        first: u32,
        count: u32,
        muted: bool,
    ) -> bool;
}

/// Current mute state of `device_id`.
pub fn read_mute(device_id: u32, hm: HardwareMute) -> Option<bool> {
    let (first, count) = hm.elements();
    let mut muted = false;
    unsafe { sz_ca_mute_get(device_id, first, count, &raw mut muted) }.then_some(muted)
}

pub(super) fn write_mute(device_id: u32, hm: HardwareMute, muted: bool) -> bool {
    let (first, count) = hm.elements();
    unsafe { sz_ca_mute_set(device_id, first, count, muted) }
}

impl crate::AudioSession {
    /// Configures hardware mute elements so the `CoreAudio` listener queue can forward the Mute key
    /// immediately without waiting for the UI tick.
    pub fn configure_mute(&mut self, hm: Option<HardwareMute>) {
        let (first, count) = hm.map_or((0, 0), HardwareMute::elements);
        unsafe { sz_ca_session_configure_mute(self.raw, first, count) }
    }

    /// Applies or collects a Mute-key press, else mirrors hardware mute into the RT ramp. Never
    /// interferes with a transition the listener queue has in progress (D31).
    fn poll_mute(&mut self, hm: Option<HardwareMute>, settling: bool) -> MuteSync {
        let (first, count) = hm.map_or((0, 0), HardwareMute::elements);
        let mut muted = false;
        let code =
            unsafe { sz_ca_session_sync_mute(self.raw, first, count, settling, &raw mut muted) };
        match code {
            1 => MuteSync::Written(muted),
            2 => MuteSync::Mirrored(muted),
            3 => MuteSync::Settling,
            4 => MuteSync::Busy(muted),
            _ => MuteSync::None,
        }
    }

    pub fn publish_mute(&mut self, muted: Option<bool>) {
        unsafe { sz_ca_session_publish_mute(self.raw, muted.is_some(), muted.unwrap_or(false)) }
    }

    /// Clickless mute transition coordinated with `ca_io_proc`'s 12 ms smoothstep ramp.
    pub fn apply_hardware_mute(&mut self, hm: HardwareMute, muted: bool) -> bool {
        let (first, count) = hm.elements();
        unsafe { sz_ca_session_apply_mute(self.raw, first, count, muted) }
    }
}

/// Short settle window after Mute-key / command writes so async Bluetooth readback does not bounce.
#[derive(Debug, Default, Clone, Copy)]
pub struct MuteSettle {
    until: Option<Instant>,
    written: Option<bool>,
}

impl MuteSettle {
    pub fn record_write(&mut self, muted: bool) {
        self.until = Some(Instant::now() + VOLUME_SETTLE_WINDOW);
        self.written = Some(muted);
    }

    pub fn clear(&mut self) {
        self.until = None;
        self.written = None;
    }

    pub fn peek_target(&self) -> Option<bool> {
        if self.until.is_some_and(|t| Instant::now() < t) {
            self.written
        } else {
            None
        }
    }

    fn active_target(&mut self) -> Option<bool> {
        if self.until.is_some_and(|t| Instant::now() < t) {
            self.written
        } else {
            self.until = None;
            self.written = None;
            None
        }
    }
}

/// One tick of the mute-key mirror. Without an active session, returns `None` so idle power-saving
/// amp mute (e.g. Apple Silicon speakers with no IO running) is not reported as user-muted.
pub fn sync_mute(
    session: Option<&mut crate::AudioSession>,
    device: Option<(u32, HardwareMute)>,
    settle: &mut MuteSettle,
) -> Option<bool> {
    let session = session?;
    let hm = device.map(|(_, hm)| hm);
    session.configure_mute(hm);
    let target = settle.active_target();
    let now = match session.poll_mute(hm, target.is_some()) {
        // The fade is still running: show its target, publish once it lands.
        MuteSync::Busy(m) => return Some(m),
        MuteSync::Written(m) => {
            settle.record_write(m);
            Some(m)
        }
        MuteSync::Mirrored(m) => {
            settle.clear();
            Some(m)
        }
        MuteSync::Settling => target,
        MuteSync::None => None,
    };
    session.publish_mute(now);
    now
}

/// Sets the hardware mute state of the device with `uid`.
pub fn set_mute_for_uid(uid: &str, muted: bool) -> Result<(), String> {
    let (device_id, channels) = crate::devices::output_for_uid(uid)?;
    let (_, hm) = probe_controls(device_id, channels);
    let hm = hm.ok_or_else(|| "output device has no hardware mute control".to_owned())?;
    if write_mute(device_id, hm, muted) {
        Ok(())
    } else {
        Err("CoreAudio rejected the mute change".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{TRANSPORT_BLUETOOTH, TRANSPORT_BUILT_IN, fourcc};

    #[test]
    fn airpods_and_speakers_resolve_mute_independently_of_interfaces() {
        assert_eq!(
            HardwareMute::resolve(TRANSPORT_BLUETOOTH, 2, true, false),
            Some(HardwareMute::Main)
        );
        assert_eq!(
            HardwareMute::resolve(TRANSPORT_BUILT_IN, 2, true, false),
            Some(HardwareMute::Main)
        );
        assert_eq!(HardwareMute::resolve(fourcc(*b"usb "), 2, true, true), None);
        assert_eq!(
            HardwareMute::resolve(TRANSPORT_BLUETOOTH, 2, false, false),
            None
        );
    }

    #[test]
    fn sync_mute_without_session_returns_none() {
        let mut settle = MuteSettle::default();
        settle.record_write(true);
        assert_eq!(settle.peek_target(), Some(true));
        assert_eq!(
            sync_mute(None, Some((42, HardwareMute::Main)), &mut settle),
            None
        );
        settle.clear();
        assert_eq!(settle.peek_target(), None);
    }
}
