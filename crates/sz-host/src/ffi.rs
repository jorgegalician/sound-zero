//! Raw C ABI declarations for native AU (`sz_au_host.c`) and MIT VST3 (`sz_vst3_host.cpp`).

use core::ffi::c_char;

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
pub(crate) struct RawAuInstance {
    _private: [u8; 0],
}

#[repr(C)]
pub(crate) struct RawVst3Instance {
    _private: [u8; 0],
}

unsafe extern "C" {
    pub(crate) fn sz_au_count_plugins() -> u32;
    pub(crate) fn sz_au_list_plugins(out_list: *mut RawPluginDesc, max_count: u32) -> u32;
    pub(crate) fn sz_au_open(
        au_type: u32,
        au_subtype: u32,
        au_manufacturer: u32,
        sample_rate: f64,
        max_frames: u32,
        out_inst: *mut *mut RawAuInstance,
    ) -> i32;
    pub(crate) fn sz_au_process_rt(
        inst: *mut RawAuInstance,
        left: *mut f32,
        right: *mut f32,
        frames: u32,
    ) -> bool;
    pub(crate) fn sz_au_latency_frames(inst: *const RawAuInstance) -> u32;
    pub(crate) fn sz_au_get_state(
        inst: *mut RawAuInstance,
        out_data: *mut *mut u8,
        out_len: *mut usize,
    ) -> bool;
    pub(crate) fn sz_au_set_state(inst: *mut RawAuInstance, data: *const u8, len: usize) -> bool;
    pub(crate) fn sz_au_set_param(inst: *mut RawAuInstance, param_id: u32, value: f32) -> bool;
    pub(crate) fn sz_au_open_editor(inst: *mut RawAuInstance, title: *const c_char) -> bool;
    pub(crate) fn sz_au_close_editor(inst: *mut RawAuInstance);
    pub(crate) fn sz_au_close(inst: *mut RawAuInstance);
    pub(crate) fn sz_au_free_bytes(ptr: *mut u8);

    pub(crate) fn sz_vst3_scan_bundle(
        bundle_path: *const c_char,
        out_list: *mut RawPluginDesc,
        max_count: u32,
    ) -> u32;
    pub(crate) fn sz_vst3_open(
        bundle_path: *const c_char,
        tuid_hex: *const c_char,
        sample_rate: f64,
        max_frames: u32,
        out_inst: *mut *mut RawVst3Instance,
    ) -> i32;
    pub(crate) fn sz_vst3_process_rt(
        inst: *mut RawVst3Instance,
        left: *mut f32,
        right: *mut f32,
        frames: u32,
    ) -> bool;
    pub(crate) fn sz_vst3_latency_frames(inst: *const RawVst3Instance) -> u32;
    pub(crate) fn sz_vst3_get_state(
        inst: *mut RawVst3Instance,
        out_data: *mut *mut u8,
        out_len: *mut usize,
    ) -> bool;
    pub(crate) fn sz_vst3_set_state(
        inst: *mut RawVst3Instance,
        data: *const u8,
        len: usize,
    ) -> bool;
    pub(crate) fn sz_vst3_param_count(inst: *const RawVst3Instance) -> u32;
    pub(crate) fn sz_vst3_param_info(
        inst: *const RawVst3Instance,
        index: u32,
        out_id: *mut u32,
        out_title: *mut c_char,
        title_cap: usize,
    ) -> bool;
    pub(crate) fn sz_vst3_perform_edit(
        inst: *mut RawVst3Instance,
        param_id: u32,
        value: f64,
    ) -> bool;
    pub(crate) fn sz_vst3_open_editor(inst: *mut RawVst3Instance, title: *const c_char) -> bool;
    pub(crate) fn sz_vst3_close_editor(inst: *mut RawVst3Instance);
    pub(crate) fn sz_vst3_close(inst: *mut RawVst3Instance);
    pub(crate) fn sz_vst3_free_bytes(ptr: *mut u8);

    pub(crate) fn sz_crash_guard_init(sentinel_path: *const c_char);
    pub(crate) fn sz_crash_guard_set_rt_plugin(plugin_id: *const c_char);
}
