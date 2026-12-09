//! Pure domain model for Sound Zero: state, commands, world events, reducer, reconciler,
//! and schema-versioned state migrations.
//! Thread: Main thread (pure functions — no I/O, no threads, no audio, no unsafe).

#![forbid(unsafe_code)]

pub mod reconciler;
pub mod reducer;
pub mod storage;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use sz_protocol::{BufferFrames, ChannelPair, SampleRate};

pub const CURRENT_SCHEMA_VERSION: u32 = 1;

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

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputNode {
    pub id: OutputId,
    pub name: String,
    pub channels: ChannelPair,
    pub is_primary: bool,
    pub bypassed: bool,
    pub sources: Vec<InputId>,
    pub chain: Vec<PluginSlot>,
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
            }],
            outputs: vec![OutputNode {
                id: OutputId::primary(),
                name: "Primary".to_owned(),
                channels: ChannelPair::PAIR_1_2,
                is_primary: true,
                bypassed: false,
                sources: vec![InputId::system()],
                chain: Vec::new(),
            }],
            presets: Vec::new(),
            blocked_plugin_ids: Vec::new(),
            learned_safety_offsets: BTreeMap::new(),
        }
    }

    /// Checks all structural invariants on `AppState`.
    /// Every transition from `reducer::reduce` must preserve `validate().is_ok()`.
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
        }

        // Hardware input channel pairs must not duplicate input IDs.
        for (i, a) in self.inputs.iter().enumerate() {
            for b in self.inputs.iter().skip(i + 1) {
                if a.id == b.id {
                    return Err(DomainError::DuplicateInputId(a.id.as_str().to_owned()));
                }
            }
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
    OverlappingOutputChannels {
        first: ChannelPair,
        second: ChannelPair,
    },
    ConsentRequired,
    PluginBlockedBySafeMode(String),
}
