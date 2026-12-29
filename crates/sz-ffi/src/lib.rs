//! Narrow `extern "C"` FFI bridge between the live Rust core (`LiveController`, `sz-model`,
//! `sz-host`) and the native macOS `SwiftUI` app (`app/`).
//! Thread: Main thread only.

mod command_events;
mod commands;
pub mod control_dispatch;
pub mod control_server;
mod diagnostics;
mod schema;
mod settings_file;
mod tick;

use crate::commands::apply_ui_command;
use crate::control_dispatch::{build_diagnostics_value, handle_control_json};
use crate::control_server::ControlServer;
use crate::schema::UiCommand;
use crate::settings_file::persist_state;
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

/// The version `tools/build/version.sh` gave this build, or the workspace version in tests.
pub(crate) const APP_VERSION: &str = match option_env!("SZ_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// Opaque live application handle owned by the `SwiftUI` host on the Main thread.
/// Drop order matters: `controller` detaches from the driver before `control_server` removes
/// `control.sock` and `_instance_lock` releases `control.sock.lock`.
#[derive(Debug)]
pub struct SzApp {
    pub(crate) controller: LiveController,
    control_server: Option<ControlServer>,
    _instance_lock: Option<std::fs::File>,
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
            _instance_lock: None,
            socket_path,
            ui_sync,
            quit_requested: false,
        })
    }

    pub fn drain_control(&mut self) {
        drain_control_requests(self);
    }
}

fn default_control_sock(support_dir: &std::path::Path) -> PathBuf {
    std::env::var("SZ_CONTROL_SOCK")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map_or_else(|| support_dir.join("control.sock"), PathBuf::from)
}

/// Acquires the exclusive `control.sock.lock` before touching `state.json`, crash sentinels, or
/// `CoreAudio` so a second app launch (even from a different bundle path) cannot coexist with a
/// live instance or hijack the driver on a transient heartbeat stall (D27).
fn start_live_app(support_dir: PathBuf, sock_path: PathBuf) -> Option<SzApp> {
    let instance_lock = match control_server::acquire_startup_lock(&sock_path) {
        Ok(file) => Some(file),
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => return None,
        Err(_) => None,
    };
    let control_server = match ControlServer::start_locked(sock_path.clone(), None) {
        Ok(server) => Some(server),
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => return None,
        Err(_) => None,
    };
    let mut ui_sync = UiSync::default();
    let (mut state, storage_error) = settings_file::load_or_recover(&support_dir);
    ui_sync.storage_error = storage_error;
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
        let loaded = controller.state().clone();
        let _ = controller.tick();
        // Opening the device can load its preset, and no later tick would notice the difference.
        if *controller.state() != loaded {
            ui_sync.pending_save = Some(std::time::Instant::now());
        }
    }
    ui_sync.revision = 1;
    Some(SzApp {
        controller,
        control_server,
        _instance_lock: instance_lock,
        socket_path: sock_path,
        ui_sync,
        quit_requested: false,
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn sz_app_new() -> *mut SzApp {
    let support_dir = schema::state_dir();
    let sock_path = default_control_sock(&support_dir);
    start_live_app(support_dir, sock_path)
        .map_or(core::ptr::null_mut(), |app| Box::into_raw(Box::new(app)))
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
    a.controller.request_loudness();
    build_tick_json(&mut a.controller, &mut a.ui_sync, a.quit_requested, false)
}

pub(crate) fn dispatch(a: &mut SzApp, cmd: UiCommand) -> Result<(), String> {
    let slider_drag = commands::is_slider_drag(&cmd);
    let panel_closed = matches!(cmd, UiCommand::PersistLiveState);
    let result = apply_ui_command(&mut a.controller, cmd);
    // A failed command can still have changed the state (the output did not open).
    a.ui_sync.revision = a.ui_sync.revision.max(1).saturating_add(1);
    if slider_drag && result.is_ok() {
        a.ui_sync.pending_save = Some(std::time::Instant::now());
    }
    if panel_closed && result.is_ok() {
        // The user has seen any storage message, and saving works.
        a.ui_sync.storage_error = None;
    }
    // The controller reports an output that will not open itself, and only until a retry works.
    a.ui_sync.command_error = result
        .as_ref()
        .err()
        .filter(|e| a.controller.output_error() != Some(e.as_str()))
        .cloned();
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

/// For user export. Caller frees via `sz_string_free`.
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

/// # Safety
/// `ptr` must be null or a pointer returned by `sz_app_*_json`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = unsafe { CString::from_raw(ptr) };
    }
}

/// Held by a test that starts a child process and by the test that needs `control.sock.lock`
/// released at once: a child holds a copy of every open file until its program is loaded.
#[cfg(test)]
fn no_child_process_starting() -> std::sync::MutexGuard<'static, ()> {
    static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    STARTING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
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

    #[test]
    fn duplicate_launch_is_rejected_before_touching_state_or_sentinels() -> Result<(), String> {
        let _alone = no_child_process_starting();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_micros())
            % 1_000_000;
        let dir = PathBuf::from(format!("/tmp/sz-si-{}-{nonce}", std::process::id()));
        let sock = dir.join("control.sock");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

        let first = start_live_app(dir.clone(), sock.clone())
            .ok_or_else(|| "first instance must acquire control.sock.lock".to_owned())?;
        assert!(
            first.control_server.is_some(),
            "first instance must bind control.sock"
        );
        let sentinel = dir.join("loading_plugin.txt");
        std::fs::write(&sentinel, "au:test:1:2").map_err(|e| e.to_string())?;

        assert!(
            start_live_app(dir.clone(), sock.clone()).is_none(),
            "second instance must fail before mutating sentinels or attaching to CoreAudio"
        );
        assert!(
            sentinel.exists(),
            "rejected duplicate launch must not consume or clear crash sentinels"
        );
        assert!(
            std::os::unix::net::UnixStream::connect(&sock).is_ok(),
            "first instance control socket must remain reachable"
        );

        drop(first);
        let relaunched = start_live_app(dir.clone(), sock.clone())
            .ok_or_else(|| "relaunch after clean drop must acquire lock".to_owned())?;
        drop(relaunched);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
