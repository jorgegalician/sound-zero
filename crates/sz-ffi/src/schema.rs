//! `UiCommand` schema and atomic JSON state persistence for `sz-ffi`.
//! Thread: Main thread only.

use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use sz_model::storage::{deserialize_and_migrate, serialize_state};
use sz_model::{AppState, ChainOwner, PluginFormat};
use sz_protocol::{MonitorMode, RouteGain};

fn default_primary_output_id() -> String {
    "primary".to_owned()
}

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd")]
pub(crate) enum UiCommand {
    GrantConsentAndStart {
        device_uid: String,
        claim_system_output: bool,
    },
    SelectDevice {
        device_uid: String,
    },
    SetBufferFrames {
        frames: u32,
    },
    SetGlobalBypass {
        bypassed: bool,
    },
    SetOutputBypass {
        output_id: String,
        bypassed: bool,
    },
    AddSecondaryOutput {
        id: String,
        left_channel: u16,
        name: String,
        #[serde(default)]
        mirror_primary: bool,
    },
    RemoveSecondaryOutput {
        id: String,
    },
    SetOutputChannels {
        output_id: String,
        left_channel: u16,
    },
    SetOutputSource {
        output_id: String,
        input_id: String,
        enabled: bool,
    },
    SetOutputMirror {
        output_id: String,
        mirror_primary: bool,
    },
    SetRouteGain {
        output_id: String,
        input_id: String,
        gain: RouteGain,
    },
    SetOutputMonitorMode {
        output_id: String,
        mode: MonitorMode,
    },
    ClearOutputChain {
        output_id: String,
    },
    /// Adds a hardware input pair; it plays through the primary output until unticked there.
    AddHardwareInput {
        id: String,
        left_channel: u16,
        name: String,
    },
    RemoveInput {
        id: String,
    },
    SetInputChannels {
        input_id: String,
        left_channel: u16,
    },
    SetInputBypass {
        input_id: String,
        bypassed: bool,
    },
    AddPluginSlot {
        chain: ChainOwner,
        plugin_id: String,
        display_name: String,
        format: PluginFormat,
        bundle_path: Option<String>,
    },
    RemovePluginSlot {
        chain: ChainOwner,
        slot_index: usize,
    },
    TogglePluginSlotBypass {
        chain: ChainOwner,
        slot_index: usize,
    },
    MovePluginSlot {
        chain: ChainOwner,
        from_index: usize,
        to_index: usize,
    },
    OpenPluginEditor {
        chain: ChainOwner,
        slot_index: usize,
    },
    SaveChainPreset {
        name: String,
    },
    DuplicateChainPreset {
        source_name: String,
        new_name: String,
    },
    ApplyChainPreset {
        name: String,
        #[serde(default = "default_primary_output_id")]
        output_id: String,
    },
    DeleteChainPreset {
        name: String,
    },
    UnblockPlugin {
        plugin_id: String,
    },
    /// Per-app volume, 0..1 (attenuates only).
    SetAppVolume {
        app_id: String,
        volume: f32,
    },
    SetAppFavorite {
        app_id: String,
        favorite: bool,
    },
    /// Silences an app while keeping its volume for unmute.
    SetAppMuted {
        app_id: String,
        muted: bool,
    },
    /// Moves the output device's own hardware volume (never a digital gain).
    SetDeviceVolume {
        scalar: f32,
    },
    /// Toggles the output device's own hardware mute control (consumer outputs only).
    SetDeviceMute {
        muted: bool,
    },
    HandleSleep,
    HandleWake,
    PersistLiveState,
}

/// Where `state.json` lives. Unit tests get a per-process temp dir so a test that dispatches a
/// command can never overwrite the user's real state.
pub(crate) fn state_dir() -> PathBuf {
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!("sound-zero-ffi-test-{}", std::process::id()))
    }
    #[cfg(not(test))]
    {
        sz_coreaudio::plugin_pool::app_support_dir()
    }
}

pub(crate) fn load(path: &std::path::Path) -> Result<AppState, String> {
    match fs::read_to_string(path) {
        Ok(raw) => deserialize_and_migrate(&raw)
            .map_err(|e| format!("Settings could not be loaded ({e:?}). Original left untouched.")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(AppState::initial()),
        Err(e) => Err(format!("Cannot read settings: {e}")),
    }
}

pub(crate) fn persist_state(dir: &std::path::Path, state: &AppState) -> Result<(), String> {
    let dst = dir.join("state.json");
    fs::create_dir_all(dir).map_err(|e| format!("Cannot create settings directory: {e}"))?;
    // Refuse to replace an unreadable or newer schema, including on clean quit.
    load(&dst)?;
    let json = serialize_state(state).map_err(|e| format!("Invalid settings: {e:?}"))?;
    let tmp = dir.join(format!("state.{}.tmp", std::process::id()));
    fs::write(&tmp, json)
        .and_then(|()| fs::rename(&tmp, &dst))
        .map_err(|e| format!("Cannot save settings: {e}"))
}

#[test]
fn rejects_future_and_damaged_settings() -> Result<(), String> {
    let p = state_dir().join("broken.json");
    fs::create_dir_all(state_dir()).map_err(|e| e.to_string())?;
    for raw in ["{", r#"{"schema_version":99999}"#] {
        fs::write(&p, raw).map_err(|e| e.to_string())?;
        assert!(load(&p).is_err());
        assert_eq!(fs::read_to_string(&p).ok().as_deref(), Some(raw));
    }
    Ok(())
}
