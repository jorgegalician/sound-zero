//! Narrow `extern "C"` FFI bridge between the live Rust core (`LiveController`, `sz-model`,
//! `sz-host`) and the native macOS `SwiftUI` app (`app/`).
//! Thread: Main thread only.

mod commands;
mod schema;

use crate::commands::apply_ui_command;
use crate::schema::{UiCommand, load_persisted_state, persist_state};
use core::ffi::{CStr, c_char};
use serde::Serialize;
use std::ffi::CString;
use std::path::Path;
use sz_coreaudio::controller::LiveController;
use sz_coreaudio::list_devices;
use sz_coreaudio::plugin_pool::app_support_dir;
use sz_host::safe_mode::take_crashed_plugin_id;
use sz_host::scanner::{list_au_plugins, list_vst3_plugins_safe, scan_vst3_bundle_in_process};
use sz_model::AppState;
use sz_model::reducer::{Event, reduce};

/// Opaque live application handle owned by the `SwiftUI` host on the Main thread.
#[derive(Debug)]
pub struct SzApp {
    controller: LiveController,
}

#[derive(Serialize)]
struct DeviceDto {
    uid: String,
    name: String,
    output_channels: u32,
    input_channels: u32,
    output_pair_names: Vec<String>,
    input_pair_names: Vec<String>,
    nominal_sample_rate: f64,
    is_default_output: bool,
    is_built_in: bool,
}

#[derive(Serialize)]
struct MeterDto {
    left_channel: u16,
    right_channel: u16,
    peak_dbfs: f32,
    lufs_short: f32,
}

#[derive(Serialize)]
struct TelemetryDto {
    sample_rate: f64,
    buffer_frames: u32,
    applied_safety_frames: u32,
    callbacks: u64,
    late_callbacks: u64,
    driver_holding: bool,
    driver_io_running: bool,
}

#[derive(Serialize)]
struct TickPayload<'a> {
    state: &'a AppState,
    active_device_uid: Option<String>,
    devices: Vec<DeviceDto>,
    telemetry: TelemetryDto,
    meters: Vec<MeterDto>,
    recovery_events: Vec<String>,
    last_error: Option<String>,
    driver_installed: bool,
}

fn is_driver_installed() -> bool {
    Path::new("/Library/Audio/Plug-Ins/HAL/SoundZero.driver").exists()
}

#[unsafe(no_mangle)]
pub extern "C" fn sz_app_new() -> *mut SzApp {
    let mut state = load_persisted_state();
    // Invariant I7: if a plug-in crashed the previous launch mid-load, block it automatically.
    if let Some(crashed_id) = take_crashed_plugin_id(&app_support_dir())
        && let Ok((next, _)) = reduce(
            &state,
            Event::RecordPluginCrash {
                plugin_id: crashed_id,
            },
        )
    {
        state = next;
        persist_state(&state);
    }
    let claim = state.consent == sz_model::ConsentState::Granted;
    let mut controller = LiveController::new(state, claim);
    if claim {
        let _ = controller.tick();
    }
    Box::into_raw(Box::new(SzApp { controller }))
}

/// # Safety
/// `app` must be a valid pointer returned by `sz_app_new` and not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_app_free(app: *mut SzApp) {
    if !app.is_null() {
        let boxed = unsafe { Box::from_raw(app) };
        let live_snapshot = boxed.controller.snapshot_state_with_live_plugins();
        persist_state(&live_snapshot);
        drop(boxed);
    }
}

/// Ticks the live controller and returns a UTF-8 JSON snapshot for `SwiftUI`.
/// Caller must free the returned string via `sz_string_free`.
///
/// # Safety
/// `app` must be a valid non-null pointer from `sz_app_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_app_tick_json(app: *mut SzApp) -> *mut c_char {
    let Some(a) = (unsafe { app.as_mut() }) else {
        return core::ptr::null_mut();
    };
    let snap = a.controller.tick();
    let devices = list_devices()
        .into_iter()
        .map(|d| DeviceDto {
            uid: d.uid,
            name: d.name,
            output_channels: d.output_channels,
            input_channels: d.input_channels,
            output_pair_names: d.output_pair_names,
            input_pair_names: d.input_pair_names,
            nominal_sample_rate: d.nominal_sample_rate,
            is_default_output: d.is_default_output,
            is_built_in: d.is_built_in,
        })
        .collect();
    let meters = snap
        .meters
        .into_iter()
        .map(|m| MeterDto {
            left_channel: m.channels.left(),
            right_channel: m.channels.right(),
            peak_dbfs: m.peak_dbfs,
            lufs_short: m.lufs_short,
        })
        .collect();
    let payload = TickPayload {
        state: a.controller.state(),
        active_device_uid: snap.active_device_uid,
        devices,
        telemetry: TelemetryDto {
            sample_rate: snap.telemetry.sample_rate,
            buffer_frames: snap.telemetry.buffer_frames,
            applied_safety_frames: snap.telemetry.applied_safety_frames,
            callbacks: snap.telemetry.callbacks,
            late_callbacks: snap.telemetry.late_callbacks,
            driver_holding: snap.telemetry.driver_holding != 0,
            driver_io_running: snap.telemetry.driver_io_running != 0,
        },
        meters,
        recovery_events: snap.recovery_events,
        last_error: snap.last_error,
        driver_installed: is_driver_installed(),
    };
    let Ok(json) = serde_json::to_string(&payload) else {
        return core::ptr::null_mut();
    };
    CString::new(json).map_or(core::ptr::null_mut(), CString::into_raw)
}

/// Dispatches a JSON-encoded UI command. Returns `0` on success, negative on error.
///
/// # Safety
/// `app` and `cmd_json` must be valid non-null pointers (`cmd_json` NUL-terminated UTF-8).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_app_dispatch_json(app: *mut SzApp, cmd_json: *const c_char) -> i32 {
    let (Some(a), false) = (unsafe { app.as_mut() }, cmd_json.is_null()) else {
        return -1;
    };
    let Ok(raw) = (unsafe { CStr::from_ptr(cmd_json) }).to_str() else {
        return -2;
    };
    let Ok(cmd) = serde_json::from_str::<UiCommand>(raw) else {
        return -3;
    };
    if apply_ui_command(&mut a.controller, cmd).is_ok() {
        0
    } else {
        -4
    }
}

/// Returns JSON array of installed AU & VST3 effects matching optional `filter` WITHOUT
/// calling `dlopen` on any third-party binary (Invariant I7).
///
/// # Safety
/// `filter` may be null or a valid NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_app_list_plugins_json(filter: *const c_char) -> *mut c_char {
    let needle = if filter.is_null() {
        None
    } else {
        unsafe { CStr::from_ptr(filter) }
            .to_str()
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_lowercase)
    };

    let mut plugins = Vec::new();
    for d in list_au_plugins()
        .into_iter()
        .chain(list_vst3_plugins_safe())
    {
        let keep = needle.as_ref().is_none_or(|q| {
            d.name.to_lowercase().contains(q) || d.vendor.to_lowercase().contains(q)
        });
        if keep {
            plugins.push(d);
        }
    }
    plugins.sort_by_key(|a| a.name.to_lowercase());
    let Ok(json) = serde_json::to_string(&plugins) else {
        return core::ptr::null_mut();
    };
    CString::new(json).map_or(core::ptr::null_mut(), CString::into_raw)
}

/// Returns a pretty-printed JSON diagnostics report (telemetry, active graph, driver status,
/// connected devices, safe-mode blocklist) for user export. Caller frees via `sz_string_free`.
///
/// # Safety
/// `app` must be a valid non-null pointer from `sz_app_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_app_diagnostics_json(app: *mut SzApp) -> *mut c_char {
    let Some(a) = (unsafe { app.as_mut() }) else {
        return core::ptr::null_mut();
    };
    let snap = a.controller.tick();
    let live_state = a.controller.snapshot_state_with_live_plugins();
    let devices: Vec<DeviceDto> = list_devices()
        .into_iter()
        .map(|d| DeviceDto {
            uid: d.uid,
            name: d.name,
            output_channels: d.output_channels,
            input_channels: d.input_channels,
            output_pair_names: d.output_pair_names,
            input_pair_names: d.input_pair_names,
            nominal_sample_rate: d.nominal_sample_rate,
            is_default_output: d.is_default_output,
            is_built_in: d.is_built_in,
        })
        .collect();
    let report = serde_json::json!({
        "product": "Sound Zero",
        "version": env!("CARGO_PKG_VERSION"),
        "driver_installed": is_driver_installed(),
        "driver_path": "/Library/Audio/Plug-Ins/HAL/SoundZero.driver",
        "active_device_uid": snap.active_device_uid,
        "last_error": snap.last_error,
        "telemetry": {
            "sample_rate": snap.telemetry.sample_rate,
            "buffer_frames": snap.telemetry.buffer_frames,
            "applied_safety_frames": snap.telemetry.applied_safety_frames,
            "callbacks": snap.telemetry.callbacks,
            "late_callbacks": snap.telemetry.late_callbacks,
            "driver_holding": snap.telemetry.driver_holding != 0,
            "driver_io_running": snap.telemetry.driver_io_running != 0,
        },
        "devices": devices,
        "state": live_state,
    });
    let Ok(json) = serde_json::to_string_pretty(&report) else {
        return core::ptr::null_mut();
    };
    CString::new(json).map_or(core::ptr::null_mut(), CString::into_raw)
}

/// Runs inside an isolated child process (`SoundZero --sz-scan-vst3 <bundle>`) to safely
/// probe a single `.vst3` bundle and emit JSON descriptors to stdout (Invariant I7).
///
/// # Safety
/// `bundle_path` must be a valid NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_app_run_vst3_scan_child(bundle_path: *const c_char) -> i32 {
    if bundle_path.is_null() {
        return 2;
    }
    let Ok(path) = (unsafe { CStr::from_ptr(bundle_path) }).to_str() else {
        return 2;
    };
    let found = scan_vst3_bundle_in_process(Path::new(path));
    match serde_json::to_string(&found) {
        Ok(json) => {
            println!("{json}");
            0
        }
        Err(_) => 3,
    }
}

/// Frees a C string returned by `sz_app_tick_json` or `sz_app_list_plugins_json`.
///
/// # Safety
/// `ptr` must be null or a pointer returned by `sz_app_*_json`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = unsafe { CString::from_raw(ptr) };
    }
}
