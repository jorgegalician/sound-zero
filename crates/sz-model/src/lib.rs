//! Pure domain model for Sound Zero: state, commands, world events, reducer, reconciler,
//! and schema-versioned state migrations.
//! Thread: Main thread (pure functions — no I/O, no threads, no audio, no unsafe).

#![forbid(unsafe_code)]

pub mod app_list;
pub use app_list::AppVolume;
pub mod reconciler;
pub mod reducer;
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
    /// App has never been granted permission to claim system output.
    Unclaimed,
    /// User explicitly approved claiming system output.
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

/// Which node a plug-in chain belongs to: an output or an input.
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
    /// Hardware input channels on the active audio interface (e.g. Babyface mic/line).
    Hardware { channels: ChannelPair },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputNode {
    pub id: InputId,
    pub name: String,
    pub kind: InputKind,
    pub chain: Vec<PluginSlot>,
    /// Skips this input's own chain (the outputs still receive its raw signal).
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub bypassed: bool,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainPreset {
    pub name: String,
    pub slots: Vec<PluginSlot>,
}

/// Complete, serializable desired state of Sound Zero (single source of truth).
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
}

impl AppState {
    /// Initial first-run state: `Unclaimed` (Invariant I5), System input -> Primary 1/2 output.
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
                chain: Vec::new(),
                bypassed: false,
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
        }
    }

    /// Checks all structural invariants on `AppState`.
    /// Every transition from `reducer::reduce` must preserve `validate().is_ok()`.
    /// The plug-in chain owned by `owner`, if that node exists.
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

    /// Every chain with its owner: inputs first, then outputs.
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

    pub fn validate(&self) -> Result<(), DomainError> {
        if self.schema_version != CURRENT_SCHEMA_VERSION {
            return Err(DomainError::UnsupportedSchema(self.schema_version));
        }

        let primary_count = self.outputs.iter().filter(|o| o.is_primary).count();
        if primary_count != 1 {
            return Err(DomainError::InvalidPrimaryCount(primary_count));
        }

        // No overlapping output channel pairs on the interface.
        for (i, a) in self.outputs.iter().enumerate() {
            for b in self.outputs.iter().skip(i + 1) {
                if a.id == b.id {
                    return Err(DomainError::DuplicateOutputId(a.id.as_str().to_owned()));
                }
                if a.channels.overlaps(b.channels) {
                    return Err(DomainError::OverlappingOutputChannels {
                        first: a.channels,
                        second: b.channels,
                    });
                }
            }
            for src in &a.sources {
                if !self.inputs.iter().any(|inp| &inp.id == src) {
                    return Err(DomainError::UnknownInput(src.as_str().to_owned()));
                }
            }
            for src in a.source_gains.keys() {
                if !a.sources.contains(src) {
                    return Err(DomainError::RouteNotConnected {
                        output_id: a.id.as_str().to_owned(),
                        input_id: src.as_str().to_owned(),
                    });
                }
            }
        }

        // Input IDs are unique, and never reuse an output ID (chains are addressed by either).
        for (i, a) in self.inputs.iter().enumerate() {
            for b in self.inputs.iter().skip(i + 1) {
                if a.id == b.id {
                    return Err(DomainError::DuplicateInputId(a.id.as_str().to_owned()));
                }
            }
            if self.outputs.iter().any(|o| o.id.as_str() == a.id.as_str()) {
                return Err(DomainError::DuplicateInputId(a.id.as_str().to_owned()));
            }
        }

        let hardware: Vec<ChannelPair> = self
            .inputs
            .iter()
            .filter_map(|i| match i.kind {
                InputKind::Hardware { channels } => Some(channels),
                InputKind::System => None,
            })
            .collect();
        if hardware.len() > MAX_HARDWARE_INPUTS {
            return Err(DomainError::TooManyHardwareInputs(hardware.len()));
        }
        for (i, a) in hardware.iter().enumerate() {
            if let Some(b) = hardware.iter().skip(i + 1).find(|b| a.overlaps(**b)) {
                return Err(DomainError::OverlappingInputChannels {
                    first: *a,
                    second: *b,
                });
            }
        }

        if self
            .outputs
            .iter()
            .any(|o| o.is_primary && o.mirror_primary)
        {
            return Err(DomainError::PrimaryCannotMirror);
        }

        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainError {
    EmptyIdentifier(&'static str),
    UnsupportedSchema(u32),
    InvalidPrimaryCount(usize),
    DuplicateInputId(String),
    DuplicateOutputId(String),
    UnknownInput(String),
    UnknownOutput(String),
    UnknownPreset(String),
    CannotRemovePrimaryOutput,
    CannotRemoveSystemInput,
    PrimaryCannotMirror,
    OutputMirrorsPrimary(String),
    RouteNotConnected {
        output_id: String,
        input_id: String,
    },
    TooManyHardwareInputs(usize),
    OverlappingOutputChannels {
        first: ChannelPair,
        second: ChannelPair,
    },
    OverlappingInputChannels {
        first: ChannelPair,
        second: ChannelPair,
    },
    ConsentRequired,
    PluginBlockedBySafeMode(String),
}
