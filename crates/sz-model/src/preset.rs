//! Full-config and legacy chain-only preset definitions and serialization.
//! Thread: Main thread (pure functions — no I/O, no threads, no audio, no unsafe).

use crate::{
    AppState, DeviceUid, DomainError, InputNode, OutputNode, PluginSlot, validate_routing,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sz_protocol::BufferFrames;

/// Full audio routing, device, and session configuration captured by a preset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetConfig {
    /// Selected output device UID when the preset was saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_device_uid: Option<DeviceUid>,
    /// Preferred hardware buffer size.
    pub buffer_frames: BufferFrames,
    /// Global plug-in bypass state.
    #[serde(default)]
    pub global_bypass: bool,
    /// System audio and hardware input pairs (with chains and bypass states).
    pub inputs: Vec<InputNode>,
    /// Primary and all secondary outputs (with routing, gains, mirror, monitor mode, bypass, chains).
    pub outputs: Vec<OutputNode>,
}

impl PresetConfig {
    /// Captures the current routing, device, and audio settings from `state`.
    pub fn from_state(state: &AppState) -> Self {
        Self {
            selected_device_uid: state.selected_device_uid.clone(),
            buffer_frames: state.buffer_frames,
            global_bypass: state.global_bypass,
            inputs: state.inputs.clone(),
            outputs: state.outputs.clone(),
        }
    }

    /// Validates all routing invariants on the captured inputs and outputs.
    pub fn validate(&self) -> Result<(), DomainError> {
        validate_routing(&self.inputs, &self.outputs)
    }

    /// Primary output's plug-in chain.
    pub fn primary_slots(&self) -> &[PluginSlot] {
        self.outputs
            .iter()
            .find(|o| o.is_primary)
            .map_or(&[], |o| o.chain.as_slice())
    }
}

/// Payload stored inside a saved preset.
/// Making legacy chain-only and full-config mutually exclusive prevents duplicated or divergent
/// `slots` vs `config.outputs[primary].chain` state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetData {
    /// Legacy chain-only preset (pre-full-config): replaces Primary's plug-in chain only.
    LegacyChain(Vec<PluginSlot>),
    /// Full session routing, device, buffer, global bypass, and plug-in chains.
    Full(PresetConfig),
}

/// Named saved preset (either a migrated legacy chain-only preset or a full-config preset).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainPreset {
    pub name: String,
    pub data: PresetData,
}

impl ChainPreset {
    /// Captures the full routing, device, and audio configuration from `state`.
    pub fn from_state(name: impl Into<String>, state: &AppState) -> Self {
        Self {
            name: name.into(),
            data: PresetData::Full(PresetConfig::from_state(state)),
        }
    }

    /// Creates a legacy chain-only preset (used for backwards-compatible fixtures & migrations).
    pub fn legacy_chain(name: impl Into<String>, slots: Vec<PluginSlot>) -> Self {
        Self {
            name: name.into(),
            data: PresetData::LegacyChain(slots),
        }
    }

    /// Full-config payload, or `None` for a legacy chain-only preset.
    pub fn config(&self) -> Option<&PresetConfig> {
        match &self.data {
            PresetData::Full(cfg) => Some(cfg),
            PresetData::LegacyChain(_) => None,
        }
    }

    /// Primary output's plug-in chain slots for either preset format.
    pub fn primary_slots(&self) -> &[PluginSlot] {
        match &self.data {
            PresetData::LegacyChain(slots) => slots.as_slice(),
            PresetData::Full(cfg) => cfg.primary_slots(),
        }
    }

    /// Returns `true` if this preset is a legacy chain-only preset.
    pub fn is_legacy(&self) -> bool {
        matches!(self.data, PresetData::LegacyChain(_))
    }

    /// Validates preset name and (for full-config presets) all routing invariants.
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.name.trim().is_empty() {
            return Err(DomainError::EmptyIdentifier("preset_name"));
        }
        if let PresetData::Full(cfg) = &self.data {
            cfg.validate()?;
        }
        Ok(())
    }

    /// Strips private plug-in bundle paths and opaque state blobs from all chains in this preset
    /// (used when building shareable diagnostics reports).
    pub fn strip_private_plugin_data(&mut self) {
        let strip = |slots: &mut Vec<PluginSlot>| {
            for slot in slots {
                slot.bundle_path = None;
                slot.state_b64 = None;
            }
        };
        match &mut self.data {
            PresetData::LegacyChain(slots) => strip(slots),
            PresetData::Full(cfg) => {
                for inp in &mut cfg.inputs {
                    strip(&mut inp.chain);
                }
                for out in &mut cfg.outputs {
                    strip(&mut out.chain);
                }
            }
        }
    }
}

#[derive(Serialize, Deserialize)]
struct RawChainPreset {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    slots: Option<Vec<PluginSlot>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    config: Option<PresetConfig>,
}

impl Serialize for ChainPreset {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let raw = match &self.data {
            PresetData::LegacyChain(slots) => RawChainPreset {
                name: self.name.clone(),
                slots: Some(slots.clone()),
                config: None,
            },
            PresetData::Full(cfg) => RawChainPreset {
                name: self.name.clone(),
                slots: None,
                config: Some(cfg.clone()),
            },
        };
        raw.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ChainPreset {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawChainPreset::deserialize(deserializer)?;
        let data = match raw.config {
            Some(cfg) => PresetData::Full(cfg),
            None => PresetData::LegacyChain(raw.slots.unwrap_or_default()),
        };
        Ok(Self {
            name: raw.name,
            data,
        })
    }
}
