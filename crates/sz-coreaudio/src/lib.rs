//! Safe Rust wrapper around the macOS `CoreAudio` & Mach IPC bridge (`csrc/sz_ca_engine.c`,
//! `csrc/sz_mach_link.c`).
//! Thread: Control/Main thread only (the C bridge runs the real-time `CoreAudio` `IOProc`).

use core::ffi::{CStr, c_char};
use std::ffi::CString;
use sz_protocol::{AttachStatus, BufferFrames, ChannelPair};

#[repr(C)]
struct RawDeviceInfo {
    device_id: u32,
    output_channels: u32,
    input_channels: u32,
    nominal_sample_rate: f64,
    is_default_output: u32,
    is_built_in: u32,
    uid: [c_char; 256],
    name: [c_char; 256],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SessionTelemetry {
    pub callbacks: u64,
    pub late_callbacks: u64,
    pub silent_frames: u64,
    pub min_margin_frames: i64,
    pub sample_rate: f64,
    pub buffer_frames: u32,
    pub applied_safety_frames: u32,
    pub peak_left: f32,
    pub peak_right: f32,
    pub driver_holding: u32,
    pub driver_io_running: u32,
}

#[repr(C)]
struct RawSession {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn sz_ca_list_devices(out_list: *mut RawDeviceInfo, max_count: u32) -> u32;
    fn sz_ca_probe_attach(out_owner_uid: *mut u32) -> i32;
    fn sz_ca_session_start(
        device_uid: *const c_char,
        requested_buffer_frames: u32,
        primary_left_ch: u16,
        has_secondary: u32,
        secondary_left_ch: u16,
        out_session: *mut *mut RawSession,
    ) -> i32;
    fn sz_ca_session_stop(session: *mut RawSession);
    fn sz_ca_session_claim_system_output(session: *mut RawSession) -> bool;
    fn sz_ca_session_restore_system_output(session: *mut RawSession);
    fn sz_ca_session_set_bypass(session: *mut RawSession, global_bypass: u32);
    fn sz_ca_session_snapshot_telemetry(session: *const RawSession, out: *mut SessionTelemetry);
    fn sz_ca_install_stop_signals();
    fn sz_ca_stop_requested() -> bool;
}

/// Installs SIGINT/SIGTERM handlers so CLI tools cleanly restore system output on Ctrl-C.
pub fn install_stop_signals() {
    unsafe { sz_ca_install_stop_signals() }
}

/// Returns true once SIGINT or SIGTERM has been received.
pub fn stop_requested() -> bool {
    unsafe { sz_ca_stop_requested() }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioDeviceInfo {
    pub device_id: u32,
    pub uid: String,
    pub name: String,
    pub output_channels: u32,
    pub input_channels: u32,
    pub nominal_sample_rate: f64,
    pub is_default_output: bool,
    pub is_built_in: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreAudioError {
    InvalidDeviceUid,
    DriverNotInstalled,
    DriverNoReply,
    DriverRejected(AttachStatus, u32),
    DeviceNotFound,
    NoOutputChannels,
    CoreAudioStartFailed(i32),
}

fn c_buf_to_string(buf: &[c_char]) -> String {
    // SAFETY: C bridge always NUL-terminates `uid` and `name`.
    let cstr = unsafe { CStr::from_ptr(buf.as_ptr()) };
    cstr.to_string_lossy().into_owned()
}

/// Lists all real macOS audio devices (excludes `Sound Zero`).
pub fn list_devices() -> Vec<AudioDeviceInfo> {
    const MAX_DEVICES: usize = 64;
    let mut raw: Vec<RawDeviceInfo> = (0..MAX_DEVICES)
        .map(|_| RawDeviceInfo {
            device_id: 0,
            output_channels: 0,
            input_channels: 0,
            nominal_sample_rate: 0.0,
            is_default_output: 0,
            is_built_in: 0,
            uid: [0; 256],
            name: [0; 256],
        })
        .collect();

    #[allow(clippy::cast_possible_truncation)]
    let count = unsafe { sz_ca_list_devices(raw.as_mut_ptr(), MAX_DEVICES as u32) } as usize;
    raw.into_iter()
        .take(count)
        .map(|d| AudioDeviceInfo {
            device_id: d.device_id,
            uid: c_buf_to_string(&d.uid),
            name: c_buf_to_string(&d.name),
            output_channels: d.output_channels,
            input_channels: d.input_channels,
            nominal_sample_rate: d.nominal_sample_rate,
            is_default_output: d.is_default_output != 0,
            is_built_in: d.is_built_in != 0,
        })
        .collect()
}

/// Probes attaching to `com.soundzero.driver` and immediately detaches.
pub fn probe_driver_attach() -> Result<(), CoreAudioError> {
    let mut owner_uid: u32 = 0;
    let code = unsafe { sz_ca_probe_attach(&raw mut owner_uid) };
    map_start_code(code, owner_uid)
}

fn map_start_code(code: i32, owner_uid: u32) -> Result<(), CoreAudioError> {
    match code {
        0 => Ok(()),
        -1 => Err(CoreAudioError::DriverNotInstalled),
        -2 => Err(CoreAudioError::DriverNoReply),
        -10 => Err(CoreAudioError::DeviceNotFound),
        -11 => Err(CoreAudioError::NoOutputChannels),
        1..=4 => {
            #[allow(clippy::cast_sign_loss)]
            let st = AttachStatus::from_u32(code as u32);
            Err(CoreAudioError::DriverRejected(st, owner_uid))
        }
        other => Err(CoreAudioError::CoreAudioStartFailed(other)),
    }
}

/// Live end-to-end audio session (`SoundZero.driver` -> physical interface).
/// Cleanly restores system output and detaches from the driver on `Drop`.
#[derive(Debug)]
pub struct AudioSession {
    raw: *mut RawSession,
}

impl AudioSession {
    pub fn start(
        device_uid: &str,
        buffer_frames: BufferFrames,
        primary: ChannelPair,
        secondary: Option<ChannelPair>,
    ) -> Result<Self, CoreAudioError> {
        let c_uid = CString::new(device_uid).map_err(|_| CoreAudioError::InvalidDeviceUid)?;
        let mut raw: *mut RawSession = core::ptr::null_mut();
        let (has_sec, sec_left) = match secondary {
            Some(pair) => (1u32, pair.left()),
            None => (0u32, 0u16),
        };
        let code = unsafe {
            sz_ca_session_start(
                c_uid.as_ptr(),
                buffer_frames.frames(),
                primary.left(),
                has_sec,
                sec_left,
                &raw mut raw,
            )
        };
        map_start_code(code, 0)?;
        Ok(Self { raw })
    }

    /// Switches macOS default output to `Sound Zero` (call ONLY after explicit user consent, I5).
    pub fn claim_system_output(&mut self) -> bool {
        unsafe { sz_ca_session_claim_system_output(self.raw) }
    }

    /// Restores macOS default output immediately.
    pub fn restore_system_output(&mut self) {
        unsafe { sz_ca_session_restore_system_output(self.raw) }
    }

    pub fn set_global_bypass(&mut self, bypassed: bool) {
        unsafe { sz_ca_session_set_bypass(self.raw, u32::from(bypassed)) }
    }

    pub fn telemetry(&self) -> SessionTelemetry {
        let mut out = SessionTelemetry::default();
        unsafe { sz_ca_session_snapshot_telemetry(self.raw, &raw mut out) }
        out
    }
}

impl Drop for AudioSession {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { sz_ca_session_stop(self.raw) }
            self.raw = core::ptr::null_mut();
        }
    }
}
