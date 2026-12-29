//! What can happen to the state, and what the host must do about it.

use crate::{
    AppVolume, ChainOwner, ChainPreset, DeviceAssignment, DeviceUid, InputDevice, InputId,
    OutputId, PluginSlot,
};
use serde::{Deserialize, Serialize};
use sz_protocol::{BufferFrames, ChannelPair, MonitorMode, RouteGain, SampleRate};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    GrantSystemAudioConsent {
        device_uid: DeviceUid,
    },
    SelectDevice {
        device_uid: DeviceUid,
    },
    SetSampleRate(SampleRate),
    SetBufferFrames(BufferFrames),
    SetGlobalBypass(bool),
    SetOutputBypass {
        output_id: OutputId,
        bypassed: bool,
    },
    AddHardwareInput {
        id: InputId,
        name: String,
        /// `None` = the interface that is playing.
        device: Option<InputDevice>,
        channels: ChannelPair,
    },
    RemoveInput {
        id: InputId,
    },
    SetInputChannels {
        input_id: InputId,
        channels: ChannelPair,
    },
    SetInputDevice {
        input_id: InputId,
        name: String,
        device: Option<InputDevice>,
        channels: ChannelPair,
    },
    SetInputBypass {
        input_id: InputId,
        bypassed: bool,
    },
    AddSecondaryOutput {
        id: OutputId,
        name: String,
        channels: ChannelPair,
        sources: Vec<InputId>,
        mirror_primary: bool,
    },
    SetOutputMirror {
        output_id: OutputId,
        mirror_primary: bool,
    },
    RemoveSecondaryOutput {
        id: OutputId,
    },
    SetOutputChannels {
        output_id: OutputId,
        channels: ChannelPair,
    },
    SetOutputSource {
        output_id: OutputId,
        input_id: InputId,
        enabled: bool,
    },
    SetRouteGain {
        output_id: OutputId,
        input_id: InputId,
        gain: RouteGain,
    },
    SetOutputMonitorMode {
        output_id: OutputId,
        mode: MonitorMode,
    },
    ClearOutputChain {
        output_id: OutputId,
    },
    SavePreset(ChainPreset),
    DeletePreset {
        name: String,
    },
    DuplicatePreset {
        source_name: String,
        new_name: String,
    },
    ApplyPreset {
        preset_name: String,
        output_id: OutputId,
        /// Connected output devices when known by the host; `None` applies saved device directly.
        connected_devices: Option<Vec<DeviceUid>>,
        /// Currently active output device (preserved as fallback when switching devices).
        active_device_uid: Option<DeviceUid>,
    },
    AddPluginSlot {
        owner: ChainOwner,
        slot: PluginSlot,
    },
    RemovePluginSlot {
        owner: ChainOwner,
        slot_index: usize,
    },
    TogglePluginSlotBypass {
        owner: ChainOwner,
        slot_index: usize,
    },
    MovePluginSlot {
        owner: ChainOwner,
        from_index: usize,
        to_index: usize,
    },
    RecordPluginCrash {
        plugin_id: String,
    },
    UnblockPlugin {
        plugin_id: String,
    },
    RecordLearnedSafetyOffset {
        device_uid: DeviceUid,
        safety_frames: u32,
    },
    WorldDeviceDisconnected {
        device_uid: DeviceUid,
    },
    SetAppVolume {
        app_id: String,
        volume: AppVolume,
    },
    SetAppFavorite {
        app_id: String,
        favorite: bool,
    },
    SetAppMuted {
        app_id: String,
        muted: bool,
    },
    SetInputArmed {
        input_id: InputId,
        armed: bool,
    },
    SetInputSendChannels {
        input_id: InputId,
        /// `None` follows the input's own pair.
        channels: Option<ChannelPair>,
    },
    SetInputSendGain {
        input_id: InputId,
        /// `None` disconnects the input from the Sound Zero input device.
        gain: Option<RouteGain>,
    },
    SetInputMonitorMode {
        input_id: InputId,
        mode: MonitorMode,
    },
    SetSlotNickname {
        owner: ChainOwner,
        slot_index: usize,
        /// Blank goes back to the plug-in's own name.
        nickname: String,
    },
    SetPluginFavorite {
        plugin_id: String,
        favorite: bool,
    },
    SetKeepHeadphonesHq(bool),
    SetDevicePreset {
        device_uid: DeviceUid,
        /// `None` leaves the device without an automatic preset.
        assignment: Option<DeviceAssignment>,
    },
    WorldCoreAudioRestarted,
    /// Audio is about to move to this output.
    WorldDeviceOpening {
        device_uid: DeviceUid,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    RetrySelectedDevice,
    RebuildAudioGraph,
    /// Only route or send gains moved: the running graph takes them live, no rebuild (D32).
    UpdateRouteGains,
    ClaimSystemOutput,
    PersistState,
    ReconnectDriver,
    FallbackToDevice(DeviceUid),
}
