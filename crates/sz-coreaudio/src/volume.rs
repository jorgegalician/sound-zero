//! Output device hardware volume: the device's own `kAudioDevicePropertyVolumeScalar`
//! (`AirPods`, built-in speakers, `AirPlay`, HDMI/`DisplayPort`). Audio interfaces get none: their
//! level controls are mixer faders (`TotalMix` and the like) or a physical knob, so the UI shows a
//! disabled slider. Sound Zero never applies digital gain for volume.
//! Thread: Main thread.

use crate::transport::{
    TRANSPORT_AIRPLAY, TRANSPORT_BLUETOOTH, TRANSPORT_BLUETOOTH_LE, TRANSPORT_BUILT_IN,
    TRANSPORT_DISPLAY_PORT, TRANSPORT_HDMI,
};

/// A device volume position in `0.0..=1.0` (the device's own taper, as macOS' slider shows it).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct VolumeScalar(f32);

impl VolumeScalar {
    /// Rejects NaN and values outside `0.0..=1.0`.
    pub fn new(v: f32) -> Option<Self> {
        (0.0..=1.0).contains(&v).then_some(Self(v))
    }

    pub fn get(self) -> f32 {
        self.0
    }
}

/// Which `VolumeScalar` elements carry a device's own volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareVolume {
    /// One control on the main element (0).
    Main,
    /// Per-channel controls on elements 1 and 2, moved together.
    Stereo,
}

impl HardwareVolume {
    /// Policy: only stereo-or-mono devices on a consumer transport whose volume is settable.
    /// Multi-channel or USB/Thunderbolt/PCI devices are interfaces → `None` (slider disabled).
    pub fn resolve(
        transport: u32,
        output_channels: u32,
        main_settable: bool,
        stereo_settable: bool,
    ) -> Option<Self> {
        let consumer = matches!(
            transport,
            TRANSPORT_BUILT_IN
                | TRANSPORT_BLUETOOTH
                | TRANSPORT_BLUETOOTH_LE
                | TRANSPORT_AIRPLAY
                | TRANSPORT_HDMI
                | TRANSPORT_DISPLAY_PORT
        );
        if !consumer || output_channels == 0 || output_channels > 2 {
            return None;
        }
        if main_settable {
            Some(Self::Main)
        } else if stereo_settable {
            Some(Self::Stereo)
        } else {
            None
        }
    }

    const fn elements(self) -> (u32, u32) {
        match self {
            Self::Main => (0, 1),
            Self::Stereo => (1, 2),
        }
    }
}

#[path = "mute.rs"]
mod mute;

pub use mute::{HardwareMute, MuteSettle, read_mute, set_mute_for_uid, sync_mute};

#[repr(C)]
#[derive(Default)]
struct RawVolumeProbe {
    transport: u32,
    main_settable: u32,
    stereo_settable: u32,
    mute_main_settable: u32,
    mute_stereo_settable: u32,
}

unsafe extern "C" {
    fn sz_ca_volume_probe(device_id: u32, out: *mut RawVolumeProbe);
    fn sz_ca_volume_get(device_id: u32, first: u32, count: u32, out_scalar: *mut f32) -> bool;
    fn sz_ca_volume_set(device_id: u32, first: u32, count: u32, scalar: f32) -> bool;
    fn sz_ca_session_configure_volume(session: *mut crate::RawSession, first: u32, count: u32);
    fn sz_ca_session_take_key_volume(session: *mut crate::RawSession, out_scalar: *mut f32)
    -> bool;
    fn sz_ca_session_take_applied_key_volume(
        session: *mut crate::RawSession,
        out_scalar: *mut f32,
    ) -> bool;
    fn sz_ca_session_publish_volume(session: *mut crate::RawSession, settable: bool, scalar: f32);

}

/// Probes a device (from `list_devices`) for hardware volume and mute controls the UI/keys may drive.
pub fn probe_controls(
    device_id: u32,
    output_channels: u32,
) -> (Option<HardwareVolume>, Option<HardwareMute>) {
    let mut raw = RawVolumeProbe::default();
    unsafe { sz_ca_volume_probe(device_id, &raw mut raw) };
    let hv = HardwareVolume::resolve(
        raw.transport,
        output_channels,
        raw.main_settable != 0,
        raw.stereo_settable != 0,
    );
    let hm = HardwareMute::resolve(
        raw.transport,
        output_channels,
        raw.mute_main_settable != 0,
        raw.mute_stereo_settable != 0,
    );
    (hv, hm)
}

/// Probes a device (from `list_devices`) for a volume the UI may drive.
pub fn probe(device_id: u32, output_channels: u32) -> Option<HardwareVolume> {
    probe_controls(device_id, output_channels).0
}

/// Current position (the louder channel for `Stereo`).
pub fn read(device_id: u32, hv: HardwareVolume) -> Option<VolumeScalar> {
    let (first, count) = hv.elements();
    let mut v = 0.0_f32;
    let ok = unsafe { sz_ca_volume_get(device_id, first, count, &raw mut v) };
    if ok { VolumeScalar::new(v) } else { None }
}

fn write(device_id: u32, hv: HardwareVolume, v: VolumeScalar) -> bool {
    let (first, count) = hv.elements();
    unsafe { sz_ca_volume_set(device_id, first, count, v.get()) }
}

impl crate::AudioSession {
    /// Configures the output device's hardware volume elements so the `CoreAudio` listener queue
    /// can forward volume-key presses immediately without waiting for the 20 Hz UI timer.
    pub fn configure_volume(&mut self, hv: Option<HardwareVolume>) {
        let (first, count) = hv.map_or((0, 0), HardwareVolume::elements);
        unsafe { sz_ca_session_configure_volume(self.raw, first, count) }
    }

    /// The level the volume keys (or Control Center) set on `Sound Zero` since the last call
    /// (fallback when not already forwarded by the `CoreAudio` listener queue).
    pub fn take_key_volume(&mut self) -> Option<VolumeScalar> {
        let mut v = 0.0_f32;
        let changed = unsafe { sz_ca_session_take_key_volume(self.raw, &raw mut v) };
        if changed { VolumeScalar::new(v) } else { None }
    }

    /// The level the `CoreAudio` listener queue already forwarded to the output device since the
    /// last call, so the Main thread can arm `VolumeSettle` and mirror it to the UI/HUD.
    pub fn take_applied_key_volume(&mut self) -> Option<VolumeScalar> {
        let mut v = 0.0_f32;
        let applied = unsafe { sz_ca_session_take_applied_key_volume(self.raw, &raw mut v) };
        if applied { VolumeScalar::new(v) } else { None }
    }

    /// Mirrors the output device's volume into the driver's volume control; `None` makes the
    /// keys inert (audio interfaces, or a device whose volume could not be read).
    pub fn publish_volume(&mut self, v: Option<VolumeScalar>) {
        let scalar = v.map_or(1.0, VolumeScalar::get);
        unsafe { sz_ca_session_publish_volume(self.raw, v.is_some(), scalar) }
    }
}

use std::time::{Duration, Instant};

/// Short settle window after key/slider writes so async Bluetooth AVRCP readbacks don't bounce.
pub(super) const VOLUME_SETTLE_WINDOW: Duration = Duration::from_millis(250);

/// Tracks recent key/slider writes so async Bluetooth readback bounce is suppressed briefly.
#[derive(Debug, Default, Clone, Copy)]
pub struct VolumeSettle {
    until: Option<Instant>,
    written: Option<VolumeScalar>,
}

impl VolumeSettle {
    pub fn record_write(&mut self, v: VolumeScalar) {
        self.until = Some(Instant::now() + VOLUME_SETTLE_WINDOW);
        self.written = Some(v);
    }

    pub fn clear(&mut self) {
        self.until = None;
        self.written = None;
    }

    pub fn peek_target(&self) -> Option<VolumeScalar> {
        if self.until.is_some_and(|t| Instant::now() < t) {
            self.written
        } else {
            None
        }
    }

    fn active_target(&mut self) -> Option<VolumeScalar> {
        if self.until.is_some_and(|t| Instant::now() < t) {
            self.written
        } else {
            self.until = None;
            self.written = None;
            None
        }
    }
}

/// One tick of the volume-keys mirror: a key press moves the device's own volume, then the
/// device's volume (whoever moved it) is published back so the macOS HUD and slider agree.
/// Returns the device volume for the UI. Without a session the keys cannot reach the app.
pub fn sync_keys(
    session: Option<&mut crate::AudioSession>,
    device: Option<(u32, HardwareVolume)>,
    settle: &mut VolumeSettle,
) -> Option<VolumeScalar> {
    let Some(session) = session else {
        return if let Some(target) = settle.active_target() {
            device.map(|_| target)
        } else {
            device.and_then(|(id, hv)| read(id, hv))
        };
    };
    session.configure_volume(device.map(|(_, hv)| hv));
    let key = session.take_key_volume();
    let applied = session.take_applied_key_volume();
    let now = if let Some(k) = key {
        device.and_then(|(id, hv)| {
            if write(id, hv, k) {
                settle.record_write(k);
                Some(k)
            } else {
                settle.until = None;
                read(id, hv)
            }
        })
    } else if let Some(k) = applied {
        settle.record_write(k);
        device.map(|_| k)
    } else if let Some(target) = settle.active_target() {
        device.map(|_| target)
    } else {
        device.and_then(|(id, hv)| read(id, hv))
    };
    session.publish_volume(now);
    now
}

/// Sets the hardware volume of the device with `uid`. Errors when the device is gone or is an
/// interface without a trusted volume control. Raising volume above 0 also unmutes a muted output;
/// returns `Ok(true)` when a hardware mute control was cleared.
pub fn set_for_uid(uid: &str, v: VolumeScalar) -> Result<bool, String> {
    let (device_id, channels) = crate::devices::output_for_uid(uid)?;
    let (hv, hm) = probe_controls(device_id, channels);
    let hv =
        hv.ok_or_else(|| "output device has no hardware volume; use its own control".to_owned())?;
    if !write(device_id, hv, v) {
        return Err("CoreAudio rejected the volume change".to_owned());
    }
    let unmuted = if v.get() > 0.0
        && let Some(hm) = hm
    {
        mute::write_mute(device_id, hm, false)
    } else {
        false
    };
    Ok(unmuted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::fourcc;

    #[test]
    fn airpods_and_built_in_get_volume() {
        assert_eq!(
            HardwareVolume::resolve(TRANSPORT_BLUETOOTH, 2, false, true),
            Some(HardwareVolume::Stereo)
        );
        assert_eq!(
            HardwareVolume::resolve(TRANSPORT_BUILT_IN, 2, true, true),
            Some(HardwareVolume::Main)
        );
        assert_eq!(
            HardwareVolume::resolve(TRANSPORT_BLUETOOTH_LE, 1, true, false),
            Some(HardwareVolume::Main)
        );
    }

    #[test]
    fn interfaces_never_get_volume() {
        let usb = fourcc(*b"usb ");
        let thunderbolt = fourcc(*b"thun");
        assert_eq!(HardwareVolume::resolve(usb, 2, true, true), None);
        assert_eq!(HardwareVolume::resolve(thunderbolt, 2, true, true), None);
        // A consumer transport with more than one pair is treated as an interface.
        assert_eq!(HardwareVolume::resolve(TRANSPORT_HDMI, 8, true, true), None);
    }

    #[test]
    fn unsettable_volume_is_none() {
        assert_eq!(
            HardwareVolume::resolve(TRANSPORT_BLUETOOTH, 2, false, false),
            None
        );
    }

    #[test]
    fn scalar_rejects_out_of_range_and_nan() {
        assert!(VolumeScalar::new(f32::NAN).is_none());
        assert!(VolumeScalar::new(-0.01).is_none());
        assert!(VolumeScalar::new(1.01).is_none());
        assert_eq!(VolumeScalar::new(0.5).map(VolumeScalar::get), Some(0.5));
    }

    #[test]
    fn sync_keys_without_session_guards_settle_when_device_is_none() {
        let mut settle = VolumeSettle::default();
        if let Some(v) = VolumeScalar::new(0.6) {
            settle.record_write(v);
            assert_eq!(settle.peek_target(), Some(v));
            assert_eq!(sync_keys(None, None, &mut settle), None);
            assert_eq!(
                sync_keys(None, Some((42, HardwareVolume::Main)), &mut settle),
                Some(v)
            );
            settle.clear();
            assert_eq!(settle.peek_target(), None);
        }
    }
}
