//! Narrow `extern "C"` FFI bridge between the live Rust core (`LiveController`, `sz-model`,
//! `sz-host`) and the native macOS `SwiftUI` app (`app/`).
//! Thread: Main thread only.

mod command_events;
mod commands;
pub mod control_server;
mod schema;
mod tick;

use crate::commands::apply_ui_command;
use crate::control_server::ControlServer;
use crate::schema::{UiCommand, load_persisted_state, persist_state};
use crate::tick::{
    DRIVER_PATH, TelemetryDto, UiSync, build_tick_json, collect_device_dtos, is_driver_installed,
};
use core::ffi::{CStr, c_char};
use std::ffi::CString;
use sz_coreaudio::controller::LiveController;
use sz_coreaudio::plugin_pool::app_support_dir;
use sz_host::safe_mode::{
    clear_active_plugins_sentinel, install_rt_crash_guard, take_crashed_plugin_id,
};
use sz_host::scanner::{list_au_plugins, list_vst3_plugins_safe};
use sz_model::reducer::{Event, reduce};

/// Opaque live application handle owned by the `SwiftUI` host on the Main thread.
#[derive(Debug)]
pub struct SzApp {
    controller: LiveController,
    control_server: Option<ControlServer>,
    ui_sync: UiSync,
    quit_requested: bool,
}

#[unsafe(no_mangle)]
pub extern "C" fn sz_app_new() -> *mut SzApp {
    let loaded = load_persisted_state();
    let mut ui_sync = UiSync::default();
    ui_sync.storage_error = loaded.as_ref().err().cloned();
    let mut state = loaded.unwrap_or_else(|_| sz_model::AppState::initial());
    // Invariant I7: if a plug-in crashed the previous launch mid-load, UI/state call, or RT
    // render, `loading_plugin.txt` identifies that exact plug-in so we blocklist only it.
    // Discard any legacy `active_plugins.txt` without over-blocklisting healthy plug-ins.
    let support_dir = app_support_dir();
    clear_active_plugins_sentinel(&support_dir);
    if let Some(plugin_id) = take_crashed_plugin_id(&support_dir)
        && let Ok((next, _)) = reduce(&state, Event::RecordPluginCrash { plugin_id })
    {
        state = next;
        if let Err(e) = persist_state(&state) {
            ui_sync.storage_error = Some(e);
        }
    }
    install_rt_crash_guard(&support_dir);
    let claim = state.consent == sz_model::ConsentState::Granted;
    let mut controller = LiveController::new(state, claim);
    if claim {
        let _ = controller.tick();
    }
    let sock_path = std::env::var("SZ_CONTROL_SOCK")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map_or_else(
            || app_support_dir().join("control.sock"),
            std::path::PathBuf::from,
        );
    let control_server = ControlServer::start_at(sock_path).ok();
    Box::into_raw(Box::new(SzApp {
        controller,
        control_server,
        ui_sync,
        quit_requested: false,
    }))
}

/// # Safety
/// `app` must be a valid pointer returned by `sz_app_new` and not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_app_free(app: *mut SzApp) {
    if !app.is_null() {
        let boxed = unsafe { Box::from_raw(app) };
        let live_snapshot = boxed.controller.snapshot_state_with_live_plugins();
        if let Err(e) = persist_state(&live_snapshot) {
            eprintln!("{e}");
        }
        clear_active_plugins_sentinel(&app_support_dir());
        drop(boxed);
    }
}

/// Full snapshot for `control.sock` clients (`szctl status` / command replies).
fn full_tick_json(a: &mut SzApp) -> Option<String> {
    build_tick_json(&mut a.controller, &mut a.ui_sync, a.quit_requested, false)
}

fn build_diagnostics_value(a: &SzApp) -> serde_json::Value {
    let snap = a.controller.snapshot_readonly();
    let live_state = a.controller.snapshot_state_with_live_plugins();
    serde_json::json!({
        "product": "Sound Zero",
        "version": env!("CARGO_PKG_VERSION"),
        "driver_installed": is_driver_installed(),
        "driver_path": DRIVER_PATH,
        "active_device_uid": snap.active_device_uid,
        "last_error": snap.last_error.or_else(||a.ui_sync.storage_error.clone()),
        "recovery_events":snap.recovery_events,
        "telemetry": TelemetryDto::from_session(&snap.telemetry),
        "devices": collect_device_dtos(),
        "state": live_state,
    })
}

fn dispatch(a: &mut SzApp, cmd: UiCommand) -> Result<(), String> {
    let volume = matches!(cmd, UiCommand::SetAppVolume { .. });
    let result = apply_ui_command(&mut a.controller, cmd);
    if volume && result.is_ok() {
        a.ui_sync.pending_save = Some(std::time::Instant::now());
    }
    if let Err(ref err) = result {
        a.ui_sync.command_error = Some(err.clone());
    } else {
        a.ui_sync.command_error = None;
    }
    result
}

fn drain_control_requests(a: &mut SzApp) {
    while let Some(req) = a.control_server.as_ref().and_then(ControlServer::try_recv) {
        let reply = handle_control_json(a, &req.raw_json);
        let _ = req.reply.send(reply);
    }
}

/// Allowlist of safe remote-control commands accepted over `control.sock` (Invariant I5 & I8).
/// Consent (`GrantConsentAndStart`) is accepted because the socket is owner-only `0600`: only the
/// owner's own `szctl start` can send it (D15). Per-app volume and favourites are accepted for
/// `szctl apps` (D18): they only attenuate. Still refuses arbitrary plugin loading
/// (`AddPluginSlot`), unblocking, and UI editor commands over IPC.
fn is_allowed_over_control_sock(cmd: &UiCommand) -> bool {
    matches!(
        cmd,
        UiCommand::GrantConsentAndStart { .. }
            | UiCommand::SelectDevice { .. }
            | UiCommand::SetBufferFrames { .. }
            | UiCommand::SetGlobalBypass { .. }
            | UiCommand::SetOutputBypass { .. }
            | UiCommand::SetDeviceVolume { .. }
            | UiCommand::SetAppVolume { .. }
            | UiCommand::SetAppFavorite { .. }
            | UiCommand::TogglePluginSlotBypass { .. }
            | UiCommand::SaveChainPreset { .. }
            | UiCommand::DuplicateChainPreset { .. }
            | UiCommand::ApplyChainPreset { .. }
            | UiCommand::DeleteChainPreset { .. }
            | UiCommand::PersistLiveState
    )
}

fn handle_control_json(a: &mut SzApp, raw: &str) -> String {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return r#"{"ok":false,"error":"invalid JSON request"}"#.to_owned();
    };
    let op = val
        .get("op")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    match op {
        "status" => match full_tick_json(a)
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        {
            Some(data) => serde_json::json!({"ok": true, "data": data}).to_string(),
            None => r#"{"ok":false,"error":"failed to serialize status"}"#.to_owned(),
        },
        "diagnostics" => {
            let data = build_diagnostics_value(a);
            serde_json::json!({"ok": true, "data": data}).to_string()
        }
        "quit" => {
            let live = a.controller.snapshot_state_with_live_plugins();
            if let Err(e) = persist_state(&live) {
                return serde_json::json!({"ok":false,"error":e}).to_string();
            }
            a.quit_requested = true;
            r#"{"ok":true,"data":{"quitting":true}}"#.to_owned()
        }
        "command" => {
            let Some(payload) = val.get("payload") else {
                return r#"{"ok":false,"error":"missing payload"}"#.to_owned();
            };
            match serde_json::from_value::<UiCommand>(payload.clone()) {
                Ok(cmd) => {
                    if !is_allowed_over_control_sock(&cmd) {
                        return r#"{"ok":false,"error":"command not permitted over control.sock"}"#
                            .to_owned();
                    }
                    match dispatch(a, cmd) {
                        Ok(()) => match full_tick_json(a)
                            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                        {
                            Some(data) => serde_json::json!({"ok": true, "data": data}).to_string(),
                            None => r#"{"ok":true}"#.to_owned(),
                        },
                        Err(e) => serde_json::json!({"ok": false, "error": e}).to_string(),
                    }
                }
                Err(e) => serde_json::json!({"ok": false, "error": e.to_string()}).to_string(),
            }
        }
        _ => r#"{"ok":false,"error":"unknown op (expected status|diagnostics|command|quit)"}"#
            .to_owned(),
    }
}

/// Ticks the live controller, drains local `control.sock` requests on the Main thread (I6),
/// and returns a UTF-8 JSON tick for `SwiftUI` in which `state`/`devices` are `null` when
/// unchanged since the previous call. Caller frees via `sz_string_free`.
///
/// # Safety
/// `app` must be a valid non-null pointer from `sz_app_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_app_tick_json(app: *mut SzApp) -> *mut c_char {
    let Some(a) = (unsafe { app.as_mut() }) else {
        return core::ptr::null_mut();
    };
    drain_control_requests(a);
    let Some(json) = build_tick_json(&mut a.controller, &mut a.ui_sync, a.quit_requested, true)
    else {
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
    if dispatch(a, cmd).is_ok() { 0 } else { -4 }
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
    let report = build_diagnostics_value(a);
    let Ok(json) = serde_json::to_string_pretty(&report) else {
        return core::ptr::null_mut();
    };
    CString::new(json).map_or(core::ptr::null_mut(), CString::into_raw)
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

#[cfg(test)]
mod control_sock_tests {
    use super::*;

    fn parse(raw: &str) -> Option<UiCommand> {
        serde_json::from_str(raw).ok()
    }

    #[test]
    fn app_volume_and_favourites_are_allowed_but_plugin_loading_is_not() {
        for ok in [
            r#"{"cmd":"SetAppVolume","app_id":"com.apple.Music","volume":0.5}"#,
            r#"{"cmd":"SetAppFavorite","app_id":"com.apple.Music","favorite":true}"#,
        ] {
            assert!(
                parse(ok).is_some_and(|c| is_allowed_over_control_sock(&c)),
                "{ok}"
            );
        }
        let unblock = r#"{"cmd":"UnblockPlugin","plugin_id":"x"}"#;
        assert!(parse(unblock).is_some_and(|c| !is_allowed_over_control_sock(&c)));
    }
}
