//! Safe Rust wrapper around the macOS `CoreAudio` & Mach IPC bridge (`csrc/sz_ca_engine.c`,
//! `csrc/sz_ca_devices.c`, `csrc/sz_mach_link.c`), connecting the real-time `IOProc` directly
//! to `sz_engine::CompiledGraph` via wait-free `TripleBuffer` handoff.
//! Thread: Control/Main thread for API calls; `rt_process_trampoline` runs on Audio thread.

pub mod clients;
pub mod controller;
pub mod graph_compiler;
pub mod handoff;
pub mod plugin_pool;
pub mod volume;

use crate::handoff::TripleBuffer;
use core::ffi::{CStr, c_char, c_void};
use core::slice;
use std::ffi::CString;
use sz_engine::CompiledGraph;
use sz_protocol::{AttachStatus, BufferFrames, ChannelPair};

pub const WORLD_EVT_DEVICES_CHANGED: u32 = 1 << 0;
pub const WORLD_EVT_DEVICE_DIED: u32 = 1 << 1;
pub const WORLD_EVT_RATE_CHANGED: u32 = 1 << 2;
pub const WORLD_EVT_DEFAULT_CHANGED: u32 = 1 << 3;
pub const WORLD_EVT_STREAM_CONFIG_CHANGED: u32 = 1 << 4;

const MAX_HW_INPUTS: usize = 4;
const MAX_OUT_CHANNELS: usize = 16;

type RtProcessFn = unsafe extern "C" fn(
    user_ctx: *mut c_void,
    sys_left: *const f32,
    sys_right: *const f32,
    hw_in_lefts: *const *const f32,
    hw_in_rights: *const *const f32,
    hw_in_count: u32,
    out_channels: *const *mut f32,
    out_channel_count: u32,
    frames: u32,
);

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
    pub requested_safety_frames: u32,
    pub driver_holding: u32,
    pub driver_io_running: u32,
    pub input_channel_count: u32,
    pub output_channel_count: u32,
    pub is_wireless: u32,
}

#[repr(C)]
struct RawSession {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn sz_ca_list_devices(out_list: *mut RawDeviceInfo, max_count: u32) -> u32;
    fn sz_ca_device_list_generation() -> u64;
    fn sz_ca_get_channel_name(
        device_id: u32,
        is_input: bool,
        one_based_channel: u32,
        out_buf: *mut c_char,
        cap: u32,
    ) -> bool;
    fn sz_ca_probe_attach(out_owner_uid: *mut u32) -> i32;
    fn sz_ca_session_start(
        device_uid: *const c_char,
        requested_buffer_frames: u32,
        hw_in_left_channels: *const u16,
        hw_in_count: u32,
        rt_callback: RtProcessFn,
        rt_ctx: *mut c_void,
        out_session: *mut *mut RawSession,
    ) -> i32;
    fn sz_ca_session_stop(session: *mut RawSession);
    fn sz_ca_session_claim_system_output(session: *mut RawSession) -> bool;
    fn sz_ca_session_restore_system_output(session: *mut RawSession);
    fn sz_ca_session_disarm_restore(session: *mut RawSession);
    fn sz_ca_session_set_requested_safety(session: *mut RawSession, safety_frames: u32);
    fn sz_ca_session_set_plugin_latency(session: *mut RawSession, plugin_latency_frames: u32);
    fn sz_ca_session_take_world_events(session: *mut RawSession) -> u32;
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
    pub output_pair_names: Vec<String>,
    pub input_pair_names: Vec<String>,
    pub nominal_sample_rate: f64,
    pub is_default_output: bool,
    pub is_built_in: bool,
    /// `Some` when the device has its own volume the UI may drive (see `volume::HardwareVolume`).
    pub hardware_volume: Option<volume::HardwareVolume>,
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
    let cstr = unsafe { CStr::from_ptr(buf.as_ptr()) };
    cstr.to_string_lossy().into_owned()
}

fn query_pair_names(device_id: u32, is_input: bool, channel_count: u32) -> Vec<String> {
    let pairs = (channel_count / 2).min(16);
    let mut out = Vec::with_capacity(pairs as usize);
    for pair in 0..pairs {
        let l_ch = pair * 2 + 1;
        let r_ch = pair * 2 + 2;
        let mut l_buf = [0 as c_char; 128];
        let mut r_buf = [0 as c_char; 128];
        let has_l =
            unsafe { sz_ca_get_channel_name(device_id, is_input, l_ch, l_buf.as_mut_ptr(), 128) };
        let has_r =
            unsafe { sz_ca_get_channel_name(device_id, is_input, r_ch, r_buf.as_mut_ptr(), 128) };
        let label = match (has_l, has_r) {
            (true, true) => {
                let l = c_buf_to_string(&l_buf).trim().to_owned();
                let r = c_buf_to_string(&r_buf).trim().to_owned();
                format!("{l_ch}/{r_ch} · {l} / {r}")
            }
            (true, false) => format!("{l_ch}/{r_ch} · {}", c_buf_to_string(&l_buf).trim()),
            _ => format!("Ch {l_ch}/{r_ch}"),
        };
        out.push(label);
    }
    out
}

/// Monotonic counter bumped by `CoreAudio` whenever the device list or default output changes.
/// Callers cache `list_devices()` and re-enumerate only when this value moves.
pub fn device_list_generation() -> u64 {
    unsafe { sz_ca_device_list_generation() }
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
            output_pair_names: query_pair_names(d.device_id, false, d.output_channels),
            input_pair_names: query_pair_names(d.device_id, true, d.input_channels),
            nominal_sample_rate: d.nominal_sample_rate,
            is_default_output: d.is_default_output != 0,
            is_built_in: d.is_built_in != 0,
            hardware_volume: volume::probe(d.device_id, d.output_channels),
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

/// Zero-allocation RT trampoline called on the `CoreAudio` `IOProc` thread.
unsafe extern "C" fn rt_process_trampoline(
    user_ctx: *mut c_void,
    sys_left: *const f32,
    sys_right: *const f32,
    hw_in_lefts: *const *const f32,
    hw_in_rights: *const *const f32,
    hw_in_count: u32,
    out_channels: *const *mut f32,
    out_channel_count: u32,
    frames: u32,
) {
    if user_ctx.is_null() || sys_left.is_null() || sys_right.is_null() || frames == 0 {
        return;
    }
    let n = frames as usize;
    let sys_l = unsafe { slice::from_raw_parts(sys_left, n) };
    let sys_r = unsafe { slice::from_raw_parts(sys_right, n) };

    let hw_n = (hw_in_count as usize).min(MAX_HW_INPUTS);
    let mut hw_pairs: [(&[f32], &[f32]); MAX_HW_INPUTS] = [(&[], &[]); MAX_HW_INPUTS];
    if hw_n > 0 && !hw_in_lefts.is_null() && !hw_in_rights.is_null() {
        let lp = unsafe { slice::from_raw_parts(hw_in_lefts, hw_n) };
        let rp = unsafe { slice::from_raw_parts(hw_in_rights, hw_n) };
        for i in 0..hw_n {
            if let (Some(&l_ptr), Some(&r_ptr), Some(dst)) =
                (lp.get(i), rp.get(i), hw_pairs.get_mut(i))
                && !l_ptr.is_null()
                && !r_ptr.is_null()
            {
                *dst = unsafe {
                    (
                        slice::from_raw_parts(l_ptr, n),
                        slice::from_raw_parts(r_ptr, n),
                    )
                };
            }
        }
    }

    let out_n = (out_channel_count as usize).min(MAX_OUT_CHANNELS);
    let mut out_slices: [&mut [f32]; MAX_OUT_CHANNELS] = core::array::from_fn(|_| &mut [][..]);
    if out_n > 0 && !out_channels.is_null() {
        let ptrs = unsafe { slice::from_raw_parts(out_channels, out_n) };
        for i in 0..out_n {
            if let (Some(&p), Some(dst)) = (ptrs.get(i), out_slices.get_mut(i))
                && !p.is_null()
            {
                *dst = unsafe { slice::from_raw_parts_mut(p, n) };
            }
        }
    }

    let graph_buf = unsafe { &*(user_ctx.cast::<TripleBuffer<CompiledGraph>>()) };
    if let (Some(hw_slice), Some(out_slice)) = (hw_pairs.get(..hw_n), out_slices.get_mut(..out_n)) {
        unsafe {
            let _ = graph_buf.with_current_rt(|graph| {
                graph.process_block_rt(sys_l, sys_r, hw_slice, out_slice);
            });
        }
    }
}

/// Live end-to-end audio session (`SoundZero.driver` + hardware inputs -> `CompiledGraph` -> outputs).
/// Cleanly stops `CoreAudio` IO, restores system output, and detaches from the driver on `Drop`.
#[derive(Debug)]
pub struct AudioSession {
    raw: *mut RawSession,
    /// Stable heap allocation read by the RT `IOProc`; dropped AFTER `sz_ca_session_stop`.
    graph_buf: Box<TripleBuffer<CompiledGraph>>,
}

impl AudioSession {
    pub fn start(
        device_uid: &str,
        buffer_frames: BufferFrames,
        hw_inputs: &[ChannelPair],
        initial_graph: CompiledGraph,
    ) -> Result<Self, CoreAudioError> {
        let c_uid = CString::new(device_uid).map_err(|_| CoreAudioError::InvalidDeviceUid)?;
        let mut graph_buf = Box::new(TripleBuffer::new(initial_graph));
        let mut hw_lefts = [0_u16; MAX_HW_INPUTS];
        let hw_n = hw_inputs.len().min(MAX_HW_INPUTS);
        for (dst, pair) in hw_lefts.iter_mut().zip(hw_inputs.iter()).take(hw_n) {
            *dst = pair.left();
        }

        let mut raw: *mut RawSession = core::ptr::null_mut();
        #[allow(clippy::cast_possible_truncation)]
        let code = unsafe {
            sz_ca_session_start(
                c_uid.as_ptr(),
                buffer_frames.frames(),
                hw_lefts.as_ptr(),
                hw_n as u32,
                rt_process_trampoline,
                (&raw mut *graph_buf).cast::<c_void>(),
                &raw mut raw,
            )
        };
        map_start_code(code, 0)?;
        Ok(Self { raw, graph_buf })
    }

    /// Wait-free publish of a new immutable `CompiledGraph` to the RT audio thread.
    pub fn publish_graph(&mut self, graph: CompiledGraph) {
        unsafe {
            self.graph_buf.publish(graph);
        }
    }

    pub fn claim_system_output(&mut self) -> bool {
        unsafe { sz_ca_session_claim_system_output(self.raw) }
    }

    pub fn restore_system_output(&mut self) {
        unsafe { sz_ca_session_restore_system_output(self.raw) }
    }

    /// Keeps macOS default output claimed across an in-place session reopen.
    pub fn disarm_restore_on_drop(&mut self) {
        unsafe { sz_ca_session_disarm_restore(self.raw) }
    }

    pub fn set_requested_safety(&mut self, safety_frames: u32) {
        unsafe { sz_ca_session_set_requested_safety(self.raw, safety_frames) }
    }

    pub fn set_plugin_latency(&mut self, plugin_latency_frames: u32) {
        unsafe { sz_ca_session_set_plugin_latency(self.raw, plugin_latency_frames) }
    }

    pub fn take_world_events(&mut self) -> u32 {
        unsafe { sz_ca_session_take_world_events(self.raw) }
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
        // `self.graph_buf` is dropped here, strictly AFTER `AudioDeviceStop` completed.
    }
}
