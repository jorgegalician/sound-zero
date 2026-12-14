//! Narrow `extern "C"` FFI bridge between the live Rust core (`LiveController`, `sz-model`,
//! `sz-host`) and the native macOS `SwiftUI` app (`app/`).
//! Thread: Main thread only.

mod command_events;
mod commands;
pub mod control_dispatch;
pub mod control_server;
mod diagnostics;
mod schema;
mod tick;

use crate::commands::apply_ui_command;
use crate::control_dispatch::{build_diagnostics_value, handle_control_json};
use crate::control_server::ControlServer;
use crate::schema::{UiCommand, persist_state};
use crate::tick::{UiSync, build_tick_json};
use core::ffi::{CStr, c_char};
use std::ffi::CString;
use std::path::PathBuf;
use sz_coreaudio::controller::LiveController;
use sz_host::safe_mode::{
    clear_active_plugins_sentinel, install_rt_crash_guard, take_crashed_plugin_id,
};
use sz_host::scanner::{list_au_plugins, list_vst3_plugins_safe};
use sz_model::reducer::{Event, reduce};

/// Opaque live application handle owned by the `SwiftUI` host on the Main thread.
#[derive(Debug)]
pub struct SzApp {
    pub(crate) controller: LiveController,
    control_server: Option<ControlServer>,
    pub(crate) socket_path: PathBuf,
    pub(crate) ui_sync: UiSync,
    pub(crate) quit_requested: bool,
}

impl SzApp {
    /// Starts an isolated headless control instance backed by a disposable socket and data dir
    /// (for integration tests without touching the user's daily audio setup).
    pub fn new_isolated(
        state: sz_model::AppState,
        socket_path: PathBuf,
        data_dir: PathBuf,
    ) -> std::io::Result<Self> {
        let control_server = ControlServer::start_at(socket_path.clone())?;
        let mut ui_sync = UiSync::default();
        ui_sync.revision = 1;
        Ok(Self {
            controller: LiveController::new_with_data_dir(state, false, data_dir),
            control_server: Some(control_server),
            socket_path,
            ui_sync,
            quit_requested: false,
        })
    }

    /// Drains any pending `control.sock` requests on the caller thread.
    pub fn drain_control(&mut self) {
        drain_control_requests(self);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sz_app_new() -> *mut SzApp {
    let support_dir = schema::state_dir();
    let loaded = schema::load(&support_dir.join("state.json"));
    let mut ui_sync = UiSync::default();
    ui_sync.storage_error = loaded.as_ref().err().cloned();
    let mut state = loaded.unwrap_or_else(|_| sz_model::AppState::initial());
    // Invariant I7: if a plug-in crashed the previous launch mid-load, UI/state call, or RT
    // render, `loading_plugin.txt` identifies that exact plug-in so we blocklist only it.
    // Discard any legacy `active_plugins.txt` without over-blocklisting healthy plug-ins.
    clear_active_plugins_sentinel(&support_dir);
    if let Some(plugin_id) = take_crashed_plugin_id(&support_dir)
        && let Ok((next, _)) = reduce(&state, Event::RecordPluginCrash { plugin_id })
    {
        state = next;
        if let Err(e) = persist_state(&support_dir, &state) {
            ui_sync.storage_error = Some(e);
        }
    }
    install_rt_crash_guard(&support_dir);
    let claim = state.consent == sz_model::ConsentState::Granted;
    let mut controller = LiveController::new_with_data_dir(state, claim, support_dir);
    if claim {
        let _ = controller.tick();
    }
    let sock_path = std::env::var("SZ_CONTROL_SOCK")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map_or_else(
            || controller.data_dir().join("control.sock"),
            std::path::PathBuf::from,
        );
    let control_server = ControlServer::start_at(sock_path.clone()).ok();
    ui_sync.revision = 1;
    Box::into_raw(Box::new(SzApp {
        controller,
        control_server,
        socket_path: sock_path,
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
        if let Err(e) = persist_state(boxed.controller.data_dir(), &live_snapshot) {
            eprintln!("{e}");
        }
        clear_active_plugins_sentinel(boxed.controller.data_dir());
        drop(boxed);
    }
}

/// Full snapshot for `control.sock` clients (`szctl status` / command replies).
pub(crate) fn full_tick_json(a: &mut SzApp) -> Option<String> {
    build_tick_json(&mut a.controller, &mut a.ui_sync, a.quit_requested, false)
}

pub(crate) fn dispatch(a: &mut SzApp, cmd: UiCommand) -> Result<(), String> {
    let volume = matches!(cmd, UiCommand::SetAppVolume { .. });
    let result = apply_ui_command(&mut a.controller, cmd);
    if result.is_ok() {
        a.ui_sync.revision = a.ui_sync.revision.max(1).saturating_add(1);
    }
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
    use crate::control_dispatch::is_allowed_over_control_sock;

    fn parse(raw: &str) -> Option<UiCommand> {
        serde_json::from_str(raw).ok()
    }

    #[test]
    fn app_volume_mix_and_routing_are_allowed_but_plugin_loading_is_not() {
        for ok in [
            r#"{"cmd":"SetAppVolume","app_id":"com.apple.Music","volume":0.5}"#,
            r#"{"cmd":"SetAppFavorite","app_id":"com.apple.Music","favorite":true}"#,
            r#"{"cmd":"SetRouteGain","output_id":"primary","input_id":"system","gain":{"db":-6}}"#,
            r#"{"cmd":"SetRouteGain","output_id":"primary","input_id":"system","gain":"muted"}"#,
            r#"{"cmd":"SetOutputMonitorMode","output_id":"primary","mode":"side"}"#,
            r#"{"cmd":"ClearOutputChain","output_id":"primary"}"#,
            r#"{"cmd":"SetOutputMirror","output_id":"out-1","mirror_primary":false}"#,
        ] {
            assert!(
                parse(ok).is_some_and(|c| is_allowed_over_control_sock(&c)),
                "{ok}"
            );
        }
        for denied in [
            r#"{"cmd":"UnblockPlugin","plugin_id":"x"}"#,
            r#"{"cmd":"OpenPluginEditor","chain":{"Output":"primary"},"slot_index":0}"#,
            r#"{"cmd":"AddPluginSlot","chain":{"Output":"primary"},"plugin_id":"au:1:2:3","display_name":"EQ","format":"AudioUnit","bundle_path":null}"#,
        ] {
            assert!(
                parse(denied).is_some_and(|c| !is_allowed_over_control_sock(&c)),
                "{denied}"
            );
        }
    }
}
