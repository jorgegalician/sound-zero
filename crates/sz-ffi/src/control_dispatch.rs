//! `control.sock` JSON-RPC dispatcher, allowlist, and capabilities discovery (D8, D15, D18, D23).
//! Thread: Main thread only (single writer — Invariant I6).

use crate::schema::UiCommand;
use crate::settings_file::persist_state;
use crate::tick::{
    CONTROL_PROTOCOL_VERSION, DRIVER_PATH, TelemetryDto, collect_device_dtos, is_driver_installed,
};
use crate::{SzApp, dispatch, full_tick_json};

pub(crate) const ALLOWED_CONTROL_COMMANDS: &[&str] = &[
    "GrantConsentAndStart",
    "SelectDevice",
    "SetBufferFrames",
    "SetGlobalBypass",
    "SetOutputBypass",
    "AddSecondaryOutput",
    "RemoveSecondaryOutput",
    "SetOutputChannels",
    "SetOutputSource",
    "SetOutputMirror",
    "SetRouteGain",
    "SetOutputMonitorMode",
    "ClearOutputChain",
    "AddHardwareInput",
    "RemoveInput",
    "SetInputChannels",
    "SetInputDevice",
    "SetInputBypass",
    "RemovePluginSlot",
    "TogglePluginSlotBypass",
    "MovePluginSlot",
    "SaveChainPreset",
    "DuplicateChainPreset",
    "ApplyChainPreset",
    "DeleteChainPreset",
    "SetAppVolume",
    "SetAppFavorite",
    "SetAppMuted",
    "SetDeviceVolume",
    "SetDeviceMute",
    "SetInputArm",
    "SetInputSendChannels",
    "SetInputSendGain",
    "SetInputMonitorMode",
    "RenamePluginSlot",
    "SetPluginFavorite",
    "SetDevicePreset",
    "SetKeepHeadphonesHq",
    "PersistLiveState",
];

/// Allowlist of safe remote-control commands accepted over `control.sock` (Invariant I5, I7 & I8).
/// Still refuses arbitrary third-party plug-in loading (`AddPluginSlot`), unblocking
/// (`UnblockPlugin`), and native editor window spawning (`OpenPluginEditor`) over IPC.
pub(crate) fn is_allowed_over_control_sock(cmd: &UiCommand) -> bool {
    matches!(
        cmd,
        UiCommand::GrantConsentAndStart { .. }
            | UiCommand::SelectDevice { .. }
            | UiCommand::SetBufferFrames { .. }
            | UiCommand::SetGlobalBypass { .. }
            | UiCommand::SetOutputBypass { .. }
            | UiCommand::AddSecondaryOutput { .. }
            | UiCommand::RemoveSecondaryOutput { .. }
            | UiCommand::SetOutputChannels { .. }
            | UiCommand::SetOutputSource { .. }
            | UiCommand::SetOutputMirror { .. }
            | UiCommand::SetRouteGain { .. }
            | UiCommand::SetOutputMonitorMode { .. }
            | UiCommand::ClearOutputChain { .. }
            | UiCommand::AddHardwareInput { .. }
            | UiCommand::RemoveInput { .. }
            | UiCommand::SetInputChannels { .. }
            | UiCommand::SetInputDevice { .. }
            | UiCommand::SetInputBypass { .. }
            | UiCommand::RemovePluginSlot { .. }
            | UiCommand::TogglePluginSlotBypass { .. }
            | UiCommand::MovePluginSlot { .. }
            | UiCommand::SaveChainPreset { .. }
            | UiCommand::DuplicateChainPreset { .. }
            | UiCommand::ApplyChainPreset { .. }
            | UiCommand::DeleteChainPreset { .. }
            | UiCommand::SetAppVolume { .. }
            | UiCommand::SetAppFavorite { .. }
            | UiCommand::SetAppMuted { .. }
            | UiCommand::SetDeviceVolume { .. }
            | UiCommand::SetDeviceMute { .. }
            | UiCommand::SetInputArm { .. }
            | UiCommand::SetInputSendChannels { .. }
            | UiCommand::SetInputSendGain { .. }
            | UiCommand::SetInputMonitorMode { .. }
            | UiCommand::RenamePluginSlot { .. }
            | UiCommand::SetPluginFavorite { .. }
            | UiCommand::SetDevicePreset { .. }
            | UiCommand::SetKeepHeadphonesHq { .. }
            | UiCommand::PersistLiveState
    )
}

pub(crate) fn build_diagnostics_value(a: &SzApp) -> serde_json::Value {
    let snap = a.controller.snapshot_readonly();
    serde_json::json!({
        "product": "Sound Zero",
        "build_number": option_env!("SZ_BUILD_NUMBER"),
        "source_revision": option_env!("SZ_REVISION"),
        "version": crate::APP_VERSION,
        "control_protocol_version": CONTROL_PROTOCOL_VERSION,
        "revision": a.ui_sync.revision,
        "driver_installed": is_driver_installed(),
        "driver_path": DRIVER_PATH,
        "active_device_uid": snap.active_device_uid,
        "last_error": snap.last_error.or_else(|| a.ui_sync.storage_error.clone()),
        "recovery_events": snap.recovery_events,
        "telemetry": TelemetryDto::from_session(&snap.telemetry),
        "devices": collect_device_dtos(),
        "audio_timeline": crate::diagnostics::timeline(&a.controller.audio_incidents()),
        "state": crate::diagnostics::report_state(a.controller.state()),
    })
}

pub(crate) fn build_capabilities_value(a: &SzApp) -> serde_json::Value {
    serde_json::json!({
        "product": "Sound Zero",
        "build_number": option_env!("SZ_BUILD_NUMBER"),
        "source_revision": option_env!("SZ_REVISION"),
        "app_version": crate::APP_VERSION,
        "control_protocol_version": CONTROL_PROTOCOL_VERSION,
        "schema_version": sz_model::CURRENT_SCHEMA_VERSION,
        "revision": a.ui_sync.revision.max(1),
        "socket_path": a.socket_path.to_string_lossy(),
        "data_dir": a.controller.data_dir().to_string_lossy(),
        "driver_installed": is_driver_installed(),
        "supported_ops": ["capabilities", "status", "diagnostics", "command", "quit"],
        "allowed_commands": ALLOWED_CONTROL_COMMANDS,
        "monitor_modes": ["stereo", "mono", "left", "right", "side"],
        "route_gain": {
            "min_db": sz_protocol::MIN_ROUTE_GAIN_DB,
            "max_db": sz_protocol::MAX_ROUTE_GAIN_DB,
            "supports_mute": true,
            "unity_db": 0
        },
        "max_hardware_inputs": sz_model::MAX_HARDWARE_INPUTS,
        "features": [
            "rack",
            "matrix",
            "route_gain",
            "monitor_mode",
            "default_preset",
            "full_config_presets",
            "apps",
            "revision_wait"
        ]
    })
}

pub(crate) fn handle_control_json(a: &mut SzApp, raw: &str) -> String {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return r#"{"ok":false,"error":"invalid JSON request"}"#.to_owned();
    };
    let op = val
        .get("op")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    match op {
        "capabilities" => {
            let data = build_capabilities_value(a);
            serde_json::json!({"ok": true, "data": data}).to_string()
        }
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
            if let Err(e) = persist_state(a.controller.data_dir(), &live) {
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
        _ => r#"{"ok":false,"error":"unknown op (expected capabilities|status|diagnostics|command|quit)"}"#
            .to_owned(),
    }
}
