//! Deterministic state reducer: `(AppState, Event) -> Result<(AppState, Vec<Effect>), DomainError>`.
//! Thread: Main thread (pure function).

#[path = "reducer_nodes.rs"]
mod nodes;
#[path = "reducer_ops.rs"]
mod ops;

use crate::{
    AppState, AppVolume, ChainOwner, ChainPreset, ConsentState, DeviceUid, DomainError, InputId,
    OutputId, PluginSlot, PluginSlotStatus,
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
    SetInputChannels {
        input_id: InputId,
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
            nodes::add_hardware_input(&mut next, &mut effects, id, name, channels)?;
        }
        Event::RemoveInput { id } => nodes::remove_input(&mut next, &mut effects, &id)?,
        Event::SetInputChannels { input_id, channels } => {
            nodes::set_input_channels(&mut next, &mut effects, &input_id, channels)?;
        }
        Event::SetInputBypass { input_id, bypassed } => {
            nodes::input_mut(&mut next, &input_id)?.bypassed = bypassed;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::AddSecondaryOutput {
            id,
            name,
            channels,
            sources,
            mirror_primary,
        } => nodes::add_secondary_output(
            &mut next,
            &mut effects,
            nodes::NewOutput {
                id,
                name,
                channels,
                sources,
                mirror_primary,
            },
        )?,
        Event::SetOutputMirror {
            output_id,
            mirror_primary,
        } => {
            let out = next
                .outputs
                .iter_mut()
                .find(|o| o.id == output_id)
                .ok_or_else(|| DomainError::UnknownOutput(output_id.as_str().to_owned()))?;
            out.mirror_primary = mirror_primary;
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
        Event::AddPluginSlot { owner, slot } => {
            ops::add_plugin_slot(&mut next, &mut effects, &owner, slot)?;
        }
        Event::RemovePluginSlot { owner, slot_index } => {
            ops::remove_plugin_slot(&mut next, &mut effects, &owner, slot_index)?;
        }
        Event::TogglePluginSlotBypass { owner, slot_index } => {
            ops::toggle_plugin_slot_bypass(&mut next, &mut effects, &owner, slot_index)?;
        }
        Event::MovePluginSlot {
            owner,
            from_index,
            to_index,
        } => ops::move_plugin_slot(&mut next, &mut effects, &owner, from_index, to_index)?,
        Event::DeletePreset { name } => ops::delete_preset(&mut next, &mut effects, &name),
        Event::SetAppVolume { app_id, volume } => {
            nodes::set_app_volume(&mut next, &mut effects, app_id, volume)?;
        }
        Event::SetAppFavorite { app_id, favorite } => {
            nodes::set_app_favorite(&mut next, &mut effects, app_id, favorite)?;
        }
    }

    next.validate()?;
    Ok((next, effects))
}

#[cfg(test)]
#[path = "reducer_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "reducer_input_tests.rs"]
mod input_tests;
