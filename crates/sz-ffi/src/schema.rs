//! `UiCommand` schema and data directory for `sz-ffi`.
//! Thread: Main thread only.

use serde::Deserialize;
use std::path::PathBuf;
use sz_model::{ChainOwner, DevicePreset, InputDevice, PluginFormat};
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
    /// Adds a hardware input pair. One of the playing interface also plays through the primary
    /// output; a microphone of another `device` does not, because the user would hear themselves.
    AddHardwareInput {
        id: String,
        left_channel: u16,
        name: String,
        #[serde(default)]
        device: Option<InputDevice>,
    },
    /// Moves an input to a pair of another device; `device: null` is whatever interface plays.
    SetInputDevice {
        input_id: String,
        name: String,
        device: Option<InputDevice>,
        left_channel: u16,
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
    /// A disarmed hardware input is silent everywhere, whatever preset loads.
    SetInputArm {
        input_id: String,
        armed: bool,
    },
    /// Where an input arrives on the Sound Zero input device; without a channel it keeps its own.
    SetInputSendChannels {
        input_id: String,
        left_channel: Option<u16>,
    },
    /// The input's level on the Sound Zero input device; without a gain it is disconnected.
    SetInputSendGain {
        input_id: String,
        gain: Option<RouteGain>,
    },
    SetInputMonitorMode {
        input_id: String,
        mode: MonitorMode,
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
    /// A blank name goes back to the plug-in's own.
    RenamePluginSlot {
        chain: ChainOwner,
        slot_index: usize,
        nickname: String,
    },
    SetPluginFavorite {
        plugin_id: String,
        favorite: bool,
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
    /// `preset: null` leaves the device without an automatic preset.
    SetDevicePreset {
        device_uid: String,
        device_name: String,
        preset: Option<DevicePreset>,
    },
    SetKeepHeadphonesHq {
        keep: bool,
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
