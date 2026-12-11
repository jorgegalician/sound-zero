//! Deterministic state reducer: `(AppState, Event) -> Result<(AppState, Vec<Effect>), DomainError>`.
//! Thread: Main thread (pure function).

#[path = "reducer_ops.rs"]
mod ops;

use crate::{
    AppState, ChainPreset, ConsentState, DeviceUid, DomainError, InputId, InputKind, InputNode,
    OutputId, OutputNode, PluginSlot, PluginSlotStatus,
};
use serde::{Deserialize, Serialize};
use sz_protocol::{BufferFrames, ChannelPair, SampleRate};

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
        channels: ChannelPair,
    },
    RemoveInput {
        id: InputId,
    },
    AddSecondaryOutput {
        id: OutputId,
        name: String,
        channels: ChannelPair,
        sources: Vec<InputId>,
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
    SavePreset(ChainPreset),
    DeletePreset {
        name: String,
    },
    DuplicatePreset {
        source_name: String,
        new_name: String,
    },
    ApplyPresetToOutput {
        preset_name: String,
        output_id: OutputId,
    },
    AddPluginSlot {
        output_id: OutputId,
        slot: PluginSlot,
    },
    RemovePluginSlot {
        output_id: OutputId,
        slot_index: usize,
    },
    TogglePluginSlotBypass {
        output_id: OutputId,
        slot_index: usize,
    },
    MovePluginSlot {
        output_id: OutputId,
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
    WorldCoreAudioRestarted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    RebuildAudioGraph,
    ClaimSystemOutput,
    PersistState,
    ReconnectDriver,
    FallbackToDevice(DeviceUid),
}

/// Applies `event` to `state`, guaranteeing all `AppState::validate()` invariants hold.
#[allow(clippy::too_many_lines)]
pub fn reduce(state: &AppState, event: Event) -> Result<(AppState, Vec<Effect>), DomainError> {
    let mut next = state.clone();
    let mut effects = Vec::new();

    match event {
        Event::GrantSystemAudioConsent { device_uid } => {
            next.consent = ConsentState::Granted;
            next.selected_device_uid = Some(device_uid);
            effects.push(Effect::ClaimSystemOutput);
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SelectDevice { device_uid } => {
            if next.consent != ConsentState::Granted {
                return Err(DomainError::ConsentRequired);
            }
            if next.selected_device_uid.as_ref() != Some(&device_uid) {
                next.fallback_device_uid = next.selected_device_uid.take();
                next.selected_device_uid = Some(device_uid);
                effects.push(Effect::RebuildAudioGraph);
                effects.push(Effect::PersistState);
            }
        }
        Event::SetSampleRate(sr) => {
            next.sample_rate = sr;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SetBufferFrames(bf) => {
            next.buffer_frames = bf;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SetGlobalBypass(bypassed) => {
            next.global_bypass = bypassed;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SetOutputBypass {
            output_id,
            bypassed,
        } => {
            let out = next
                .outputs
                .iter_mut()
                .find(|o| o.id == output_id)
                .ok_or_else(|| DomainError::UnknownOutput(output_id.as_str().to_owned()))?;
            out.bypassed = bypassed;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::AddHardwareInput { id, name, channels } => {
            if next.inputs.iter().any(|i| i.id == id) {
                return Err(DomainError::DuplicateInputId(id.as_str().to_owned()));
            }
            next.inputs.push(InputNode {
                id,
                name,
                kind: InputKind::Hardware { channels },
                chain: Vec::new(),
            });
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::RemoveInput { id } => {
            if id == InputId::system() {
                return Err(DomainError::CannotRemoveSystemInput);
            }
            let before = next.inputs.len();
            next.inputs.retain(|i| i.id != id);
            if next.inputs.len() == before {
                return Err(DomainError::UnknownInput(id.as_str().to_owned()));
            }
            for out in &mut next.outputs {
                out.sources.retain(|s| s != &id);
            }
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::AddSecondaryOutput {
            id,
            name,
            channels,
            sources,
        } => {
            for existing in &next.outputs {
                if existing.id == id {
                    return Err(DomainError::DuplicateOutputId(id.as_str().to_owned()));
                }
                if existing.channels.overlaps(channels) {
                    return Err(DomainError::OverlappingOutputChannels {
                        first: existing.channels,
                        second: channels,
                    });
                }
            }
            for src in &sources {
                if !next.inputs.iter().any(|i| &i.id == src) {
                    return Err(DomainError::UnknownInput(src.as_str().to_owned()));
                }
            }
            next.outputs.push(OutputNode {
                id,
                name,
                channels,
                is_primary: false,
                bypassed: false,
                sources,
                chain: Vec::new(),
            });
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::RemoveSecondaryOutput { id } => {
            let idx = next
                .outputs
                .iter()
                .position(|o| o.id == id)
                .ok_or_else(|| DomainError::UnknownOutput(id.as_str().to_owned()))?;
            if next.outputs.get(idx).is_some_and(|o| o.is_primary) {
                return Err(DomainError::CannotRemovePrimaryOutput);
            }
            next.outputs.remove(idx);
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SetOutputChannels {
            output_id,
            channels,
        } => {
            if !next.outputs.iter().any(|o| o.id == output_id) {
                return Err(DomainError::UnknownOutput(output_id.as_str().to_owned()));
            }
            for other in &next.outputs {
                if other.id != output_id && other.channels.overlaps(channels) {
                    return Err(DomainError::OverlappingOutputChannels {
                        first: other.channels,
                        second: channels,
                    });
                }
            }
            if let Some(out) = next.outputs.iter_mut().find(|o| o.id == output_id) {
                out.channels = channels;
            }
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SetOutputSource {
            output_id,
            input_id,
            enabled,
        } => {
            if !next.inputs.iter().any(|i| i.id == input_id) {
                return Err(DomainError::UnknownInput(input_id.as_str().to_owned()));
            }
            let out = next
                .outputs
                .iter_mut()
                .find(|o| o.id == output_id)
                .ok_or_else(|| DomainError::UnknownOutput(output_id.as_str().to_owned()))?;
            if enabled {
                if !out.sources.contains(&input_id) {
                    out.sources.push(input_id);
                }
            } else {
                out.sources.retain(|s| s != &input_id);
            }
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SavePreset(preset) => {
            next.presets.retain(|p| p.name != preset.name);
            next.presets.push(preset);
            effects.push(Effect::PersistState);
        }
        Event::DuplicatePreset {
            source_name,
            new_name,
        } => {
            let src = next
                .presets
                .iter()
                .find(|p| p.name == source_name)
                .ok_or_else(|| DomainError::UnknownPreset(source_name.clone()))?
                .clone();
            next.presets.retain(|p| p.name != new_name);
            next.presets.push(ChainPreset {
                name: new_name,
                slots: src.slots,
            });
            effects.push(Effect::PersistState);
        }
        Event::ApplyPresetToOutput {
            preset_name,
            output_id,
        } => {
            let slots: Vec<PluginSlot> = next
                .presets
                .iter()
                .find(|p| p.name == preset_name)
                .ok_or_else(|| DomainError::UnknownPreset(preset_name.clone()))?
                .slots
                .iter()
                .map(|slot| {
                    let mut cloned = slot.clone();
                    if next.blocked_plugin_ids.contains(&cloned.plugin_id) {
                        cloned.status = PluginSlotStatus::BlockedBySafeMode;
                    }
                    cloned
                })
                .collect();
            let out = next
                .outputs
                .iter_mut()
                .find(|o| o.id == output_id)
                .ok_or_else(|| DomainError::UnknownOutput(output_id.as_str().to_owned()))?;
            out.chain = slots;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::RecordPluginCrash { plugin_id } => {
            ops::record_plugin_crash(&mut next, &mut effects, &plugin_id);
        }
        Event::UnblockPlugin { plugin_id } => {
            ops::unblock_plugin(&mut next, &mut effects, &plugin_id);
        }
        Event::RecordLearnedSafetyOffset {
            device_uid,
            safety_frames,
        } => {
            let clamped = sz_protocol::SafetyOffsetFrames::clamp(safety_frames).frames();
            let prev = next
                .learned_safety_offsets
                .insert(device_uid.as_str().to_owned(), clamped);
            if prev != Some(clamped) {
                effects.push(Effect::PersistState);
            }
        }
        Event::WorldDeviceDisconnected { device_uid } => {
            if next.selected_device_uid.as_ref() == Some(&device_uid) {
                if let Some(fb) = next.fallback_device_uid.clone() {
                    next.selected_device_uid = Some(fb.clone());
                    effects.push(Effect::FallbackToDevice(fb));
                } else {
                    next.selected_device_uid = None;
                }
                effects.push(Effect::RebuildAudioGraph);
            }
        }
        Event::WorldCoreAudioRestarted => {
            effects.push(Effect::ReconnectDriver);
            effects.push(Effect::RebuildAudioGraph);
        }
        Event::AddPluginSlot { output_id, slot } => {
            ops::add_plugin_slot(&mut next, &mut effects, &output_id, slot)?;
        }
        Event::RemovePluginSlot {
            output_id,
            slot_index,
        } => ops::remove_plugin_slot(&mut next, &mut effects, &output_id, slot_index)?,
        Event::TogglePluginSlotBypass {
            output_id,
            slot_index,
        } => ops::toggle_plugin_slot_bypass(&mut next, &mut effects, &output_id, slot_index)?,
        Event::MovePluginSlot {
            output_id,
            from_index,
            to_index,
        } => ops::move_plugin_slot(&mut next, &mut effects, &output_id, from_index, to_index)?,
        Event::DeletePreset { name } => ops::delete_preset(&mut next, &mut effects, &name),
    }

    next.validate()?;
    Ok((next, effects))
}

#[cfg(test)]
#[path = "reducer_tests.rs"]
mod tests;
