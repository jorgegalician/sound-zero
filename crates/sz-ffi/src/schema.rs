//! `UiCommand` schema and atomic JSON state persistence for `sz-ffi`.
//! Thread: Main thread only.

use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use sz_model::storage::{deserialize_and_migrate, serialize_state};
use sz_model::{AppState, ChainOwner, PluginFormat};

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
        output_id: String,
    },
    DuplicateChainPreset {
        source_name: String,
        new_name: String,
    },
    ApplyChainPreset {
        name: String,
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
    /// Moves the output device's own hardware volume (never a digital gain).
    SetDeviceVolume {
        scalar: f32,
    },
    HandleSleep,
    HandleWake,
    PersistLiveState,
}

/// Where `state.json` lives. Unit tests get a per-process temp dir so a test that dispatches a
/// command can never overwrite the user's real state.
fn state_dir() -> PathBuf {
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!("sound-zero-ffi-test-{}", std::process::id()))
    }
    #[cfg(not(test))]
    {
        sz_coreaudio::plugin_pool::app_support_dir()
    }
}

pub(crate) fn state_file_path() -> PathBuf {
    state_dir().join("state.json")
}

pub(crate) fn load_persisted_state() -> AppState {
    let path = state_file_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return AppState::initial();
    };
    deserialize_and_migrate(&raw).unwrap_or_else(|_| AppState::initial())
}

pub(crate) fn persist_state(state: &AppState) {
    let dir = state_dir();
    let _ = fs::create_dir_all(&dir);
    let Ok(json) = serialize_state(state) else {
        return;
    };
    let tmp = dir.join("state.json.tmp");
    let dst = state_file_path();
    if fs::write(&tmp, json).is_ok() {
        let _ = fs::rename(&tmp, &dst);
    }
}
