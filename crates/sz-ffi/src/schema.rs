//! `UiCommand` schema and atomic JSON state persistence for `sz-ffi`.
//! Thread: Main thread only.

use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use sz_coreaudio::plugin_pool::app_support_dir;
use sz_model::storage::{deserialize_and_migrate, serialize_state};
use sz_model::{AppState, PluginFormat};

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
    SetSecondaryOutput {
        enabled: bool,
        left_channel: u16,
        name: String,
    },
    AddSecondaryOutput {
        id: String,
        left_channel: u16,
        name: String,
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
    SetHardwareInput {
        enabled: bool,
        left_channel: u16,
        name: String,
    },
    AddPluginSlot {
        output_id: String,
        plugin_id: String,
        display_name: String,
        format: PluginFormat,
        bundle_path: Option<String>,
    },
    RemovePluginSlot {
        output_id: String,
        slot_index: usize,
    },
    TogglePluginSlotBypass {
        output_id: String,
        slot_index: usize,
    },
    MovePluginSlot {
        output_id: String,
        from_index: usize,
        to_index: usize,
    },
    OpenPluginEditor {
        output_id: String,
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
    /// Moves the output device's own hardware volume (never a digital gain).
    SetDeviceVolume {
        scalar: f32,
    },
    HandleSleep,
    HandleWake,
    PersistLiveState,
}

pub(crate) fn state_file_path() -> PathBuf {
    app_support_dir().join("state.json")
}

pub(crate) fn load_persisted_state() -> AppState {
    let path = state_file_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return AppState::initial();
    };
    deserialize_and_migrate(&raw).unwrap_or_else(|_| AppState::initial())
}

pub(crate) fn persist_state(state: &AppState) {
    let dir = app_support_dir();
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
