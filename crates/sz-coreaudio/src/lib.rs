//! Safe Rust wrapper around the macOS `CoreAudio` & Mach IPC bridge in `csrc/`, connecting the
//! real-time `IOProc` directly to `sz_engine::CompiledGraph` via wait-free `TripleBuffer` handoff.
//! Thread: Control/Main thread for API calls; `rt_process_trampoline` runs on Audio thread.

mod client_gains;
pub mod clients;
pub mod controller;
pub mod device;
pub mod graph_compiler;
pub mod handoff;
mod mic;
pub mod plugin_pool;

pub use crate::device::{AudioDeviceInfo, device_info_generation, list_devices};
use crate::handoff::TripleBuffer;
use core::ffi::{c_char, c_void};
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
const MAX_OUT_CHANNELS: usize = 32;
const SEND_CHANNELS: usize = sz_protocol::INPUT_DEVICE_CHANNELS as usize;

type RtProcessFn = unsafe extern "C" fn(
    user_ctx: *mut c_void,
    sys_left: *const f32,
    sys_right: *const f32,
    hw_in_lefts: *const *const f32,
    hw_in_rights: *const *const f32,
    hw_in_count: u32,
    out_channels: *const *mut f32,
    out_channel_count: u32,
    send_channels: *const *mut f32,
    send_channel_count: u32,
    frames: u32,
);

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
    pub active_callbacks: u64,
    pub startup_missing_frames: u64,
    pub invalid_blocks: u64,
    pub output_gaps: u64,
    pub overloads: u64,
    pub render_overruns: u64,
    pub max_render_us: u64,
    pub max_block_frames: u64,
    pub min_block_frames: u64,
    pub clock_retries: u64,
    pub clock_resets: u64,
    pub plugin_latency_frames: u64,
    pub deadline_misses: u64,
    pub min_slack_us: u64,
    pub margin_histogram: [u64; 16],
    pub driver_sample_rate: f64,
    pub hardware_safety_frames: u64,
    pub session_id: u64,
    pub recovery_count: u64,
    pub total_missing_frames: u64,
    pub total_invalid_blocks: u64,
    pub total_deadline_misses: u64,
    pub total_output_gaps: u64,
    pub main_latency_frames: u64,
}

#[repr(C)]
struct RawSession {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn sz_ca_probe_attach(out_owner_uid: *mut u32) -> i32;
    fn sz_ca_session_start(
        device_uid: *const c_char,
        requested_buffer_frames: u32,
        protect_clients: bool,
        hw_in_left_channels: *const u16,
        hw_in_count: u32,
        rt_callback: RtProcessFn,
        rt_ctx: *mut c_void,
        out_session: *mut *mut RawSession,
    ) -> i32;
    fn sz_ca_session_protect_clients(s: *mut RawSession, enabled: bool);
    fn sz_ca_session_stop(session: *mut RawSession);
    fn sz_ca_session_claim_system_output(session: *mut RawSession, saved: *const u32) -> bool;
    fn sz_ca_session_restore_system_output(session: *mut RawSession);
    fn sz_ca_session_disarm_restore(session: *mut RawSession, saved: *mut u32);
    fn sz_ca_session_set_requested_safety(session: *mut RawSession, safety_frames: u32);
    fn sz_ca_session_set_plugin_latency(session: *mut RawSession, plugin_latency_frames: u32);
    fn sz_ca_session_take_shortfall(session: *mut RawSession) -> u32;
    fn sz_ca_session_take_world_events(session: *mut RawSession) -> u32;
    fn sz_ca_session_snapshot_telemetry(session: *const RawSession, out: *mut SessionTelemetry);
    fn sz_ca_install_stop_signals();
    fn sz_ca_stop_requested() -> bool;
}

/// Installs SIGINT/SIGTERM handlers so CLI tools cleanly restore system output on Ctrl-C.
pub fn install_stop_signals() {
    unsafe { sz_ca_install_stop_signals() }
}

pub fn stop_requested() -> bool {
    unsafe { sz_ca_stop_requested() }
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

unsafe extern "C" fn rt_process_trampoline(
    user_ctx: *mut c_void,
    sys_left: *const f32,
    sys_right: *const f32,
    hw_in_lefts: *const *const f32,
    hw_in_rights: *const *const f32,
    hw_in_count: u32,
    out_channels: *const *mut f32,
    out_channel_count: u32,
    send_channels: *const *mut f32,
    send_channel_count: u32,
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
    let mut out_slices: [&mut [f32]; MAX_OUT_CHANNELS] =
        unsafe { channel_slices(out_channels, out_n, n) };
    let send_n = (send_channel_count as usize).min(SEND_CHANNELS);
    let mut send_slices: [&mut [f32]; SEND_CHANNELS] =
        unsafe { channel_slices(send_channels, send_n, n) };

    let graph_buf = unsafe { &*(user_ctx.cast::<TripleBuffer<CompiledGraph>>()) };
    if let (Some(hw_slice), Some(out_slice)) = (hw_pairs.get(..hw_n), out_slices.get_mut(..out_n)) {
        unsafe {
            let _ = graph_buf.with_current_rt(|graph| {
                graph.process_block_rt(sys_l, sys_r, hw_slice, out_slice);
                if let Some(sends) = send_slices.get_mut(..send_n) {
                    graph.render_sends_rt(sends);
                }
            });
        }
    }
}

/// # Safety
/// `channels` is null or holds `count` pointers, each null or to `frames` floats nothing else uses.
unsafe fn channel_slices<'a, const N: usize>(
    channels: *const *mut f32,
    count: usize,
    frames: usize,
) -> [&'a mut [f32]; N] {
    let mut slices: [&mut [f32]; N] = core::array::from_fn(|_| &mut [][..]);
    if channels.is_null() {
        return slices;
    }
    let ptrs = unsafe { slice::from_raw_parts(channels, count) };
    for (&p, dst) in ptrs.iter().zip(&mut slices) {
        if !p.is_null() {
            *dst = unsafe { slice::from_raw_parts_mut(p, frames) };
        }
    }
    slices
}

/// `Drop` stops `CoreAudio` IO, restores system output, and detaches from the driver.
#[derive(Debug)]
pub struct AudioSession {
    gains: client_gains::GainWorker,
    raw: *mut RawSession,
    /// Stable heap allocation read by the RT `IOProc`; dropped AFTER `sz_ca_session_stop`.
    graph_buf: Box<TripleBuffer<CompiledGraph>>,
}

impl AudioSession {
    pub fn start(
        device_uid: &str,
        buffer_frames: BufferFrames,
        hw_inputs: &[Option<ChannelPair>],
        initial_graph: CompiledGraph,
        protect_clients: bool,
    ) -> Result<Self, CoreAudioError> {
        let c_uid = CString::new(device_uid).map_err(|_| CoreAudioError::InvalidDeviceUid)?;
        let mut graph_buf = Box::new(TripleBuffer::new(initial_graph));
        // `u16::MAX` is a channel no device has: silent until a microphone is attached (D58).
        let mut hw_lefts = [u16::MAX; MAX_HW_INPUTS];
        let hw_n = hw_inputs.len().min(MAX_HW_INPUTS);
        for (dst, pair) in hw_lefts.iter_mut().zip(hw_inputs.iter()).take(hw_n) {
            *dst = pair.map_or(u16::MAX, ChannelPair::left);
        }

        let mut raw: *mut RawSession = core::ptr::null_mut();
        #[allow(clippy::cast_possible_truncation)]
        let code = unsafe {
            sz_ca_session_start(
                c_uid.as_ptr(),
                buffer_frames.frames(),
                protect_clients,
                hw_lefts.as_ptr(),
                hw_n as u32,
                rt_process_trampoline,
                (&raw mut *graph_buf).cast::<c_void>(),
                &raw mut raw,
            )
        };
        map_start_code(code, 0)?;
        Ok(Self {
            raw,
            graph_buf,
            gains: client_gains::GainWorker::default(),
        })
    }

    pub fn publish_graph(&mut self, graph: CompiledGraph) {
        unsafe {
            self.graph_buf.publish(graph);
        }
    }

    pub fn claim_system_output(&mut self, saved: [u32; 2]) -> bool {
        unsafe { sz_ca_session_claim_system_output(self.raw, saved.as_ptr()) }
    }

    pub fn restore_system_output(&mut self) {
        unsafe { sz_ca_session_restore_system_output(self.raw) }
    }

    /// Keeps macOS default output claimed across an in-place session reopen.
    pub fn disarm_restore_on_drop(&mut self) -> [u32; 2] {
        let mut saved = [0; 2];
        unsafe { sz_ca_session_disarm_restore(self.raw, saved.as_mut_ptr()) };
        saved
    }

    pub fn set_requested_safety(&mut self, safety_frames: u32) {
        unsafe { sz_ca_session_set_requested_safety(self.raw, safety_frames) }
    }

    pub fn set_plugin_latency(&mut self, plugin_latency_frames: u32) {
        unsafe { sz_ca_session_set_plugin_latency(self.raw, plugin_latency_frames) }
    }

    pub fn protect_clients(&mut self, enabled: bool) {
        unsafe { sz_ca_session_protect_clients(self.raw, enabled) }
    }
    pub fn take_shortfall(&mut self) -> u32 {
        unsafe { sz_ca_session_take_shortfall(self.raw) }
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
            self.gains.stop();
            unsafe { sz_ca_session_stop(self.raw) }
            self.raw = core::ptr::null_mut();
        }
        // `self.graph_buf` is dropped here, strictly AFTER `AudioDeviceStop` completed.
    }
}
