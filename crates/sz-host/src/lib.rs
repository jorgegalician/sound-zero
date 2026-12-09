//! Native macOS Audio Unit (`AudioToolbox`) and MIT Steinberg VST3 (`pluginterfaces` v3.8.1)
//! plug-in host (zero JUCE). Implements `sz_engine::AudioProcessor` for RT execution.
//! Thread: Load/scan/state/drop on Main or Worker thread; `process_rt` on Audio thread.

pub mod safe_mode;
pub mod scanner;

use core::ffi::{CStr, c_char};
use serde::{Deserialize, Serialize};
use std::ffi::CString;
use sz_engine::AudioProcessor;
use sz_protocol::SampleRate;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostFormat {
    AudioUnit,
    Vst3,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub format: HostFormat,
    pub au_type: u32,
    pub au_subtype: u32,
    pub au_manufacturer: u32,
    pub bundle_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    InvalidPluginId(String),
    InvalidBundlePath,
    OpenFailed { format: HostFormat, code: i32 },
    BlockedBySafeMode(String),
}

#[repr(C)]
pub(crate) struct RawPluginDesc {
    pub format: u32,
    pub au_type: u32,
    pub au_subtype: u32,
    pub au_manufacturer: u32,
    pub id: [c_char; 256],
    pub name: [c_char; 256],
    pub vendor: [c_char; 256],
    pub bundle_path: [c_char; 512],
}

#[repr(C)]
struct RawAuInstance {
    _private: [u8; 0],
}

#[repr(C)]
struct RawVst3Instance {
    _private: [u8; 0],
}

unsafe extern "C" {
    pub(crate) fn sz_au_count_plugins() -> u32;
    pub(crate) fn sz_au_list_plugins(out_list: *mut RawPluginDesc, max_count: u32) -> u32;
    fn sz_au_open(
        au_type: u32,
        au_subtype: u32,
        au_manufacturer: u32,
        sample_rate: f64,
        max_frames: u32,
        out_inst: *mut *mut RawAuInstance,
    ) -> i32;
    fn sz_au_process_rt(inst: *mut RawAuInstance, left: *mut f32, right: *mut f32, frames: u32);
    fn sz_au_latency_frames(inst: *const RawAuInstance) -> u32;
    fn sz_au_get_state(
        inst: *mut RawAuInstance,
        out_data: *mut *mut u8,
        out_len: *mut usize,
    ) -> bool;
    fn sz_au_set_state(inst: *mut RawAuInstance, data: *const u8, len: usize) -> bool;
    fn sz_au_set_param(inst: *mut RawAuInstance, param_id: u32, value: f32) -> bool;
    fn sz_au_open_editor(inst: *mut RawAuInstance, title: *const c_char) -> bool;
    fn sz_au_close_editor(inst: *mut RawAuInstance);
    fn sz_au_close(inst: *mut RawAuInstance);
    fn sz_au_free_bytes(ptr: *mut u8);

    pub(crate) fn sz_vst3_scan_bundle(
        bundle_path: *const c_char,
        out_list: *mut RawPluginDesc,
        max_count: u32,
    ) -> u32;
    fn sz_vst3_open(
        bundle_path: *const c_char,
        tuid_hex: *const c_char,
        sample_rate: f64,
        max_frames: u32,
        out_inst: *mut *mut RawVst3Instance,
    ) -> i32;
    fn sz_vst3_process_rt(inst: *mut RawVst3Instance, left: *mut f32, right: *mut f32, frames: u32);
    fn sz_vst3_latency_frames(inst: *const RawVst3Instance) -> u32;
    fn sz_vst3_get_state(
        inst: *mut RawVst3Instance,
        out_data: *mut *mut u8,
        out_len: *mut usize,
    ) -> bool;
    fn sz_vst3_set_state(inst: *mut RawVst3Instance, data: *const u8, len: usize) -> bool;
    fn sz_vst3_param_count(inst: *const RawVst3Instance) -> u32;
    fn sz_vst3_param_info(
        inst: *const RawVst3Instance,
        index: u32,
        out_id: *mut u32,
        out_title: *mut c_char,
        title_cap: usize,
    ) -> bool;
    fn sz_vst3_perform_edit(inst: *mut RawVst3Instance, param_id: u32, value: f64) -> bool;
    fn sz_vst3_open_editor(inst: *mut RawVst3Instance, title: *const c_char) -> bool;
    fn sz_vst3_close_editor(inst: *mut RawVst3Instance);
    fn sz_vst3_close(inst: *mut RawVst3Instance);
    fn sz_vst3_free_bytes(ptr: *mut u8);
}

pub(crate) fn c_str(buf: &[c_char]) -> String {
    let cs = unsafe { CStr::from_ptr(buf.as_ptr()) };
    cs.to_string_lossy().into_owned()
}

pub(crate) fn raw_desc_to_owned(raw: &RawPluginDesc) -> PluginDescriptor {
    PluginDescriptor {
        id: c_str(&raw.id),
        name: c_str(&raw.name),
        vendor: c_str(&raw.vendor),
        format: if raw.format == 0 {
            HostFormat::AudioUnit
        } else {
            HostFormat::Vst3
        },
        au_type: raw.au_type,
        au_subtype: raw.au_subtype,
        au_manufacturer: raw.au_manufacturer,
        bundle_path: c_str(&raw.bundle_path),
    }
}

enum BackendHandle {
    Au(*mut RawAuInstance),
    Vst3(*mut RawVst3Instance),
}

// SAFETY: Audio rendering (`process_rt`) runs strictly on the single Audio thread while
// UI/state calls (`open_editor`, `get_state_bytes`, `set_state_bytes`) run strictly on the Main
// thread, which AU and VST3 plugins synchronize internally by specification.
unsafe impl Send for BackendHandle {}
unsafe impl Sync for BackendHandle {}

/// Live native AU or VST3 effect instance implementing `sz_engine::AudioProcessor`.
pub struct HostedPlugin {
    descriptor: PluginDescriptor,
    handle: BackendHandle,
}

impl core::fmt::Debug for HostedPlugin {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("HostedPlugin")
            .field("descriptor", &self.descriptor)
            .field("latency_frames", &self.latency_frames())
            .finish_non_exhaustive()
    }
}

impl HostedPlugin {
    /// Instantiates and prepares an AU or VST3 effect for `sample_rate` and `max_frames`.
    pub fn open(
        desc: &PluginDescriptor,
        sample_rate: SampleRate,
        max_frames: u32,
    ) -> Result<Self, HostError> {
        let sr = f64::from(sample_rate.hz());
        match desc.format {
            HostFormat::AudioUnit => {
                let mut raw: *mut RawAuInstance = core::ptr::null_mut();
                let code = unsafe {
                    sz_au_open(
                        desc.au_type,
                        desc.au_subtype,
                        desc.au_manufacturer,
                        sr,
                        max_frames,
                        &raw mut raw,
                    )
                };
                if code != 0 || raw.is_null() {
                    return Err(HostError::OpenFailed {
                        format: HostFormat::AudioUnit,
                        code,
                    });
                }
                Ok(Self {
                    descriptor: desc.clone(),
                    handle: BackendHandle::Au(raw),
                })
            }
            HostFormat::Vst3 => {
                let hex = desc
                    .id
                    .strip_prefix("vst3:")
                    .ok_or_else(|| HostError::InvalidPluginId(desc.id.clone()))?;
                let c_path = CString::new(desc.bundle_path.as_str())
                    .map_err(|_| HostError::InvalidBundlePath)?;
                let c_hex =
                    CString::new(hex).map_err(|_| HostError::InvalidPluginId(desc.id.clone()))?;
                let mut raw: *mut RawVst3Instance = core::ptr::null_mut();
                let code = unsafe {
                    sz_vst3_open(
                        c_path.as_ptr(),
                        c_hex.as_ptr(),
                        sr,
                        max_frames,
                        &raw mut raw,
                    )
                };
                if code != 0 || raw.is_null() {
                    return Err(HostError::OpenFailed {
                        format: HostFormat::Vst3,
                        code,
                    });
                }
                Ok(Self {
                    descriptor: desc.clone(),
                    handle: BackendHandle::Vst3(raw),
                })
            }
        }
    }

    pub fn descriptor(&self) -> &PluginDescriptor {
        &self.descriptor
    }

    pub fn get_state_bytes(&self) -> Option<Vec<u8>> {
        let mut ptr: *mut u8 = core::ptr::null_mut();
        let mut len: usize = 0;
        match self.handle {
            BackendHandle::Au(inst) => {
                if !unsafe { sz_au_get_state(inst, &raw mut ptr, &raw mut len) }
                    || ptr.is_null()
                    || len == 0
                {
                    return None;
                }
                let out = unsafe { core::slice::from_raw_parts(ptr, len) }.to_vec();
                unsafe { sz_au_free_bytes(ptr) };
                Some(out)
            }
            BackendHandle::Vst3(inst) => {
                if !unsafe { sz_vst3_get_state(inst, &raw mut ptr, &raw mut len) }
                    || ptr.is_null()
                    || len == 0
                {
                    return None;
                }
                let out = unsafe { core::slice::from_raw_parts(ptr, len) }.to_vec();
                unsafe { sz_vst3_free_bytes(ptr) };
                Some(out)
            }
        }
    }

    pub fn set_state_bytes(&self, bytes: &[u8]) -> bool {
        if bytes.is_empty() {
            return false;
        }
        match self.handle {
            BackendHandle::Au(inst) => unsafe {
                sz_au_set_state(inst, bytes.as_ptr(), bytes.len())
            },
            BackendHandle::Vst3(inst) => unsafe {
                sz_vst3_set_state(inst, bytes.as_ptr(), bytes.len())
            },
        }
    }

    /// Sets an Audio Unit parameter on the global scope (Main thread).
    pub fn set_au_param(&self, param_id: u32, value: f32) -> bool {
        match self.handle {
            BackendHandle::Au(inst) => unsafe { sz_au_set_param(inst, param_id, value) },
            BackendHandle::Vst3(_) => false,
        }
    }

    /// Lists `(param_id, title)` pairs exposed by a VST3 `IEditController`.
    pub fn vst3_params(&self) -> Vec<(u32, String)> {
        let BackendHandle::Vst3(inst) = self.handle else {
            return Vec::new();
        };
        let count = unsafe { sz_vst3_param_count(inst) };
        let mut out = Vec::with_capacity(count as usize);
        for idx in 0..count {
            let mut id = 0_u32;
            let mut title = [0 as c_char; 128];
            if unsafe { sz_vst3_param_info(inst, idx, &raw mut id, title.as_mut_ptr(), 128) } {
                out.push((id, c_str(&title)));
            }
        }
        out
    }

    /// Drives a VST3 parameter edit through `IEditController` + `IComponentHandler::performEdit`
    /// -> lock-free `IParameterChanges` ring -> `IAudioProcessor::process` (exact UI edit path).
    pub fn vst3_perform_edit(&self, param_id: u32, value_normalized: f64) -> bool {
        match self.handle {
            BackendHandle::Vst3(inst) => unsafe {
                sz_vst3_perform_edit(inst, param_id, value_normalized)
            },
            BackendHandle::Au(_) => false,
        }
    }

    /// Opens the plug-in's native macOS `NSWindow` editor on the Main thread.
    pub fn open_editor(&self, title: &str) -> bool {
        let Ok(c_title) = CString::new(title) else {
            return false;
        };
        match self.handle {
            BackendHandle::Au(inst) => unsafe { sz_au_open_editor(inst, c_title.as_ptr()) },
            BackendHandle::Vst3(inst) => unsafe { sz_vst3_open_editor(inst, c_title.as_ptr()) },
        }
    }

    /// Closes the plug-in's editor window if open (Main thread).
    pub fn close_editor(&self) {
        match self.handle {
            BackendHandle::Au(inst) => unsafe { sz_au_close_editor(inst) },
            BackendHandle::Vst3(inst) => unsafe { sz_vst3_close_editor(inst) },
        }
    }
}

/// Shared adapter letting `CompiledGraph` execute an `Arc<HostedPlugin>` on the Audio thread
/// while the Main thread retains handle access for opening native editor windows and saving state.
#[derive(Debug)]
pub struct SharedHostedProcessor(pub std::sync::Arc<HostedPlugin>);

impl AudioProcessor for SharedHostedProcessor {
    fn process_rt(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len().min(right.len());
        #[allow(clippy::cast_possible_truncation)]
        let n = frames as u32;
        if n == 0 {
            return;
        }
        match self.0.handle {
            BackendHandle::Au(inst) => unsafe {
                sz_au_process_rt(inst, left.as_mut_ptr(), right.as_mut_ptr(), n);
            },
            BackendHandle::Vst3(inst) => unsafe {
                sz_vst3_process_rt(inst, left.as_mut_ptr(), right.as_mut_ptr(), n);
            },
        }
    }

    fn latency_frames(&self) -> u32 {
        self.0.latency_frames()
    }
}

impl AudioProcessor for HostedPlugin {
    fn process_rt(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len().min(right.len());
        #[allow(clippy::cast_possible_truncation)]
        let n = frames as u32;
        if n == 0 {
            return;
        }
        match self.handle {
            BackendHandle::Au(inst) => unsafe {
                sz_au_process_rt(inst, left.as_mut_ptr(), right.as_mut_ptr(), n);
            },
            BackendHandle::Vst3(inst) => unsafe {
                sz_vst3_process_rt(inst, left.as_mut_ptr(), right.as_mut_ptr(), n);
            },
        }
    }

    fn latency_frames(&self) -> u32 {
        match self.handle {
            BackendHandle::Au(inst) => unsafe { sz_au_latency_frames(inst) },
            BackendHandle::Vst3(inst) => unsafe { sz_vst3_latency_frames(inst) },
        }
    }
}

impl Drop for HostedPlugin {
    fn drop(&mut self) {
        match self.handle {
            BackendHandle::Au(inst) => unsafe { sz_au_close(inst) },
            BackendHandle::Vst3(inst) => unsafe { sz_vst3_close(inst) },
        }
    }
}
