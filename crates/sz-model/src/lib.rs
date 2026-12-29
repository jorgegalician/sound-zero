//! Pure domain model for Sound Zero: state, commands, world events, reducer, reconciler,
//! and schema-versioned state migrations.
//! Thread: Main thread (pure).

#![forbid(unsafe_code)]

pub mod app_list;
pub use app_list::AppVolume;
pub mod device_preset;
pub use device_preset::{DeviceAssignment, DevicePreset};
mod error;
pub mod input_device;
mod input_send;
pub use error::DomainError;
pub use input_device::{DisarmedMic, InputDevice};
pub use input_send::InputSend;
pub mod preset;
pub use preset::{ChainPreset, PresetConfig, PresetData};
pub mod reconciler;
pub mod reducer;
mod routing_rules;
pub(crate) use routing_rules::validate_routing;
pub mod storage;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use sz_protocol::{BufferFrames, ChannelPair, MonitorMode, RouteGain, SampleRate};

pub const CURRENT_SCHEMA_VERSION: u32 = 1;

/// Hardware inputs the IO layer can capture at once (`SZ_MAX_HW_INPUTS` in the C bridge).
pub const MAX_HARDWARE_INPUTS: usize = 4;

/// User consent to take over macOS system sound output (Invariant I5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConsentState {
    Unclaimed,
    Granted,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct DeviceUid(String);

impl DeviceUid {
    pub fn new(uid: impl Into<String>) -> Result<Self, DomainError> {
        let s = uid.into();
        if s.trim().is_empty() {
            return Err(DomainError::EmptyIdentifier("device_uid"));
        }
        Ok(Self(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct InputId(String);

impl InputId {
    pub fn system() -> Self {
        Self("system".to_owned())
    }

    pub fn new(id: impl Into<String>) -> Result<Self, DomainError> {
        let s = id.into();
        if s.trim().is_empty() {
            return Err(DomainError::EmptyIdentifier("input_id"));
        }
        Ok(Self(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OutputId(String);

impl OutputId {
    pub fn primary() -> Self {
        Self("primary".to_owned())
    }

    pub fn new(id: impl Into<String>) -> Result<Self, DomainError> {
        let s = id.into();
        if s.trim().is_empty() {
            return Err(DomainError::EmptyIdentifier("output_id"));
        }
        Ok(Self(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChainOwner {
    Output(OutputId),
    Input(InputId),
}

impl ChainOwner {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Output(id) => id.as_str(),
            Self::Input(id) => id.as_str(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginFormat {
    AudioUnit,
    Vst3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginSlotStatus {
    Healthy,
    Bypassed,
    Failed,
    BlockedBySafeMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSlot {
    pub plugin_id: String,
    pub display_name: String,
    /// The user's own name for this slot, shown instead of `display_name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    pub format: PluginFormat,
    pub status: PluginSlotStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_b64: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputKind {
    /// macOS system audio entering via `SoundZero.driver`.
    System,
    Hardware {
        channels: ChannelPair,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputNode {
    pub id: InputId,
    pub name: String,
    pub kind: InputKind,
    /// Set for an input of a device other than the playing one (D58).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<InputDevice>,
    pub chain: Vec<PluginSlot>,
    /// Skips this input's own chain (the outputs still receive its raw signal).
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub bypassed: bool,
    #[serde(default, skip_serializing_if = "input_send::is_default")]
    pub send: InputSend,
    /// Which side of the input is used, after its chain: `Left` puts a microphone wired to one
    /// channel on both. Outputs and the Sound Zero input device both get the result.
    #[serde(default, skip_serializing_if = "MonitorMode::is_default")]
    pub monitor_mode: MonitorMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputNode {
    pub id: OutputId,
    pub name: String,
    pub channels: ChannelPair,
    pub is_primary: bool,
    pub bypassed: bool,
    pub sources: Vec<InputId>,
    /// Per-connection attenuation/mute for connected `sources` (D21).
    /// Missing entry for a connected source means unity (`0 dB`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub source_gains: BTreeMap<InputId, RouteGain>,
    pub chain: Vec<PluginSlot>,
    /// Plays the primary output's signal after the primary's chain (then its own chain) instead
    /// of mixing `sources`. Never set on the primary itself.
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub mirror_primary: bool,
    /// Per-output stereo audition monitoring mode (D22). Omitted when `Stereo`.
    #[serde(default, skip_serializing_if = "MonitorMode::is_default")]
    pub monitor_mode: MonitorMode,
}

impl OutputNode {
    /// Returns the route gain for `input_id`, or `None` when not connected.
    pub fn route_gain(&self, input_id: &InputId) -> Option<RouteGain> {
        if !self.sources.contains(input_id) {
            return None;
        }
        Some(
            self.source_gains
                .get(input_id)
                .copied()
                .unwrap_or(RouteGain::UNITY),
        )
    }
}

/// The desired state: single source of truth, persisted as is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppState {
    pub schema_version: u32,
    pub consent: ConsentState,
    pub selected_device_uid: Option<DeviceUid>,
    pub fallback_device_uid: Option<DeviceUid>,
    pub sample_rate: SampleRate,
    pub buffer_frames: BufferFrames,
    pub global_bypass: bool,
    pub inputs: Vec<InputNode>,
    pub outputs: Vec<OutputNode>,
    pub presets: Vec<ChainPreset>,
    pub blocked_plugin_ids: Vec<String>,
    /// Learned tightest glitch-free safety offset (frames) keyed by hardware `device_uid`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub learned_safety_offsets: BTreeMap<String, u32>,
    /// Per-app volume keyed by the app's bundle id; apps not listed play at full scale.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub app_volumes: BTreeMap<String, AppVolume>,
    /// Bundle ids starred to stay in the APPS list while silent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub favorite_apps: Vec<String>,
    /// Bundle ids silenced by their mute button; their `app_volumes` entry is kept for unmute.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub muted_apps: Vec<String>,
    /// Hardware input pairs whose Arm button is off: silent everywhere. They stay outside presets,
    /// so loading one never opens a microphone (D51).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disarmed_inputs: Vec<ChannelPair>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disarmed_mics: Vec<DisarmedMic>,
    /// Plug-in ids listed first in the plug-in search.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub favorite_plugins: Vec<String>,
    /// Never let a Bluetooth headset's microphone be the Mac's input while it plays (D53).
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub keep_headphones_hq: bool,
    /// The preset that loads when audio moves to a device (D52).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub device_presets: BTreeMap<DeviceUid, DeviceAssignment>,
    /// The device audio last moved to. Reopening the same one never loads a preset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_device: Option<DeviceUid>,
    /// The device of a preset the user has just loaded, until audio moves.
    #[serde(skip)]
    pub awaited_device: Option<DeviceUid>,
}

impl AppState {
    /// First run: `Unclaimed` (Invariant I5), System input to outputs 1/2.
    pub fn initial() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            consent: ConsentState::Unclaimed,
            selected_device_uid: None,
            fallback_device_uid: None,
            sample_rate: SampleRate::HZ_48000,
            buffer_frames: BufferFrames::F64,
            global_bypass: false,
            inputs: vec![InputNode {
                id: InputId::system(),
                name: "System Audio".to_owned(),
                kind: InputKind::System,
                device: None,
                chain: Vec::new(),
                bypassed: false,
                send: InputSend::default(),
                monitor_mode: MonitorMode::Stereo,
            }],
            outputs: vec![OutputNode {
                id: OutputId::primary(),
                name: "Primary".to_owned(),
                channels: ChannelPair::PAIR_1_2,
                is_primary: true,
                bypassed: false,
                sources: vec![InputId::system()],
                source_gains: BTreeMap::new(),
                chain: Vec::new(),
                mirror_primary: false,
                monitor_mode: MonitorMode::Stereo,
            }],
            presets: Vec::new(),
            blocked_plugin_ids: Vec::new(),
            learned_safety_offsets: BTreeMap::new(),
            app_volumes: BTreeMap::new(),
            favorite_apps: Vec::new(),
            muted_apps: Vec::new(),
            disarmed_inputs: Vec::new(),
            disarmed_mics: Vec::new(),
            favorite_plugins: Vec::new(),
            keep_headphones_hq: false,
            device_presets: BTreeMap::new(),
            last_device: None,
            awaited_device: None,
        }
    }

    pub fn chain(&self, owner: &ChainOwner) -> Option<&[PluginSlot]> {
        match owner {
            ChainOwner::Output(id) => self
                .outputs
                .iter()
                .find(|o| &o.id == id)
                .map(|o| &o.chain[..]),
            ChainOwner::Input(id) => self
                .inputs
                .iter()
                .find(|i| &i.id == id)
                .map(|i| &i.chain[..]),
        }
    }

    /// Inputs first, then outputs.
    pub fn chains_mut(&mut self) -> impl Iterator<Item = (ChainOwner, &mut Vec<PluginSlot>)> {
        self.inputs
            .iter_mut()
            .map(|i| (ChainOwner::Input(i.id.clone()), &mut i.chain))
            .chain(
                self.outputs
                    .iter_mut()
                    .map(|o| (ChainOwner::Output(o.id.clone()), &mut o.chain)),
            )
    }

    /// Every transition from `reducer::reduce` must keep this `Ok`.
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.schema_version != CURRENT_SCHEMA_VERSION {
            return Err(DomainError::UnsupportedSchema(self.schema_version));
        }
        validate_routing(&self.inputs, &self.outputs)?;
        for preset in &self.presets {
            preset.validate()?;
        }
        Ok(())
    }
}
