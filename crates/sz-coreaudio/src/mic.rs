//! Safe wrapper around `csrc/sz_ca_mic.c`: a microphone beside the playing device (D58).
//! Thread: Main thread only.

use crate::{AudioSession, RawSession};
use core::ffi::c_char;
use core::ptr::NonNull;
use std::ffi::CString;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MicStats {
    pub rate: f64,
    pub callbacks: u64,
    /// Times its audio arrived too late to play.
    pub misses: u64,
    pub latency_us: u32,
}

#[repr(C)]
struct RawMic {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn sz_ca_mic_start(uid: *const c_char, left: u16, out_mic: *mut *mut RawMic) -> i32;
    fn sz_ca_mic_stop(mic: *mut RawMic);
    fn sz_ca_mic_status(mic: *const RawMic, out: *mut MicStats);
    fn sz_ca_session_set_mic(session: *mut RawSession, index: u32, mic: *mut RawMic);
    fn sz_ca_session_set_input_active(session: *mut RawSession, active: bool);
    fn sz_ca_input_device_in_use() -> bool;
}

/// An open microphone. Drop it only once no session reads it.
#[derive(Debug)]
pub(crate) struct Mic(NonNull<RawMic>);

impl Mic {
    /// The error is the code of `sz_ca_mic_start`.
    pub(crate) fn open(uid: &str, left: u16) -> Result<Self, i32> {
        let uid = CString::new(uid).map_err(|_| -10)?;
        let mut raw = core::ptr::null_mut();
        let code = unsafe { sz_ca_mic_start(uid.as_ptr(), left, &raw mut raw) };
        NonNull::new(raw)
            .filter(|_| code == 0)
            .map(Self)
            .ok_or(code)
    }

    pub(crate) fn stats(&self) -> MicStats {
        let mut out = MicStats::default();
        unsafe { sz_ca_mic_status(self.0.as_ptr(), &raw mut out) };
        out
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        unsafe { sz_ca_mic_stop(self.0.as_ptr()) }
    }
}

impl AudioSession {
    /// What hardware input `index` hears. When this returns, the previous one is no longer read.
    pub(crate) fn set_mic(&mut self, index: usize, mic: Option<&Mic>) {
        let raw = mic.map_or(core::ptr::null_mut(), |m| m.0.as_ptr());
        if let Ok(index) = u32::try_from(index) {
            unsafe { sz_ca_session_set_mic(self.raw, index, raw) }
        }
    }

    /// Shows or hides the Sound Zero input device.
    pub(crate) fn set_input_active(&mut self, active: bool) {
        unsafe { sz_ca_session_set_input_active(self.raw, active) }
    }
}

/// Whether any app is recording from the Sound Zero input device.
pub(crate) fn input_device_in_use() -> bool {
    unsafe { sz_ca_input_device_in_use() }
}
