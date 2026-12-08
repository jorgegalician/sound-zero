//! Deterministic state reducer: `(AppState, Event) -> Result<(AppState, Vec<Effect>), DomainError>`.
//! Thread: Main thread (pure function).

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
    SavePreset(ChainPreset),
    ApplyPresetToOutput {
        preset_name: String,
        output_id: OutputId,
    },
    RecordPluginCrash {
        plugin_id: String,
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
        Event::SavePreset(preset) => {
            next.presets.retain(|p| p.name != preset.name);
            next.presets.push(preset);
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
            if !next.blocked_plugin_ids.contains(&plugin_id) {
                next.blocked_plugin_ids.push(plugin_id.clone());
            }
            for inp in &mut next.inputs {
                for slot in &mut inp.chain {
                    if slot.plugin_id == plugin_id {
                        slot.status = PluginSlotStatus::BlockedBySafeMode;
                    }
                }
            }
            for out in &mut next.outputs {
                for slot in &mut out.chain {
                    if slot.plugin_id == plugin_id {
                        slot.status = PluginSlotStatus::BlockedBySafeMode;
                    }
                }
            }
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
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
    }

    next.validate()?;
    Ok((next, effects))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn cannot_select_device_before_user_consent_i5() {
        let state = AppState::initial();
        let uid = DeviceUid::new("BabyfaceProFS");
        assert!(uid.is_ok());
        if let Ok(device_uid) = uid {
            let res = reduce(&state, Event::SelectDevice { device_uid });
            assert_eq!(res, Err(DomainError::ConsentRequired));
        }
    }

    #[test]
    fn secondary_output_on_babyface_outs_5_6_works_and_rejects_overlap() {
        let state = AppState::initial();
        let (state, _) = match OutputId::new("analyzer") {
            Ok(id) => match reduce(
                &state,
                Event::AddSecondaryOutput {
                    id,
                    name: "Analyzer 5/6".to_owned(),
                    channels: ChannelPair::PAIR_5_6,
                    sources: vec![InputId::system()],
                },
            ) {
                Ok(pair) => pair,
                Err(_) => return,
            },
            Err(_) => return,
        };
        assert_eq!(state.outputs.len(), 2);

        if let Ok(bad_id) = OutputId::new("overlap") {
            let err = reduce(
                &state,
                Event::AddSecondaryOutput {
                    id: bad_id,
                    name: "Bad".to_owned(),
                    channels: ChannelPair::PAIR_5_6,
                    sources: vec![InputId::system()],
                },
            );
            assert!(matches!(
                err,
                Err(DomainError::OverlappingOutputChannels { .. })
            ));
        }
    }

    proptest! {
        #[test]
        fn arbitrary_event_sequences_preserve_state_invariants(
            ops in proptest::collection::vec(0u8..8, 1..60),
        ) {
            let mut state = AppState::initial();
            for (idx, op) in ops.into_iter().enumerate() {
                let ev = match op {
                    0 => {
                        let Ok(device_uid) = DeviceUid::new("Babyface") else { continue };
                        Event::GrantSystemAudioConsent { device_uid }
                    }
                    1 => Event::SetGlobalBypass(idx % 2 == 0),
                    2 => Event::SetSampleRate(if idx % 2 == 0 { SampleRate::HZ_48000 } else { SampleRate::HZ_96000 }),
                    3 => Event::SetBufferFrames(if idx % 2 == 0 { BufferFrames::F64 } else { BufferFrames::F128 }),
                    4 => {
                        let Ok(id) = OutputId::new(format!("sec-{idx}")) else { continue };
                        let pair_left = u16::try_from((idx % 10) * 2).unwrap_or(2);
                        let Ok(channels) = ChannelPair::new(pair_left) else { continue };
                        Event::AddSecondaryOutput {
                            id,
                            name: "Secondary".to_owned(),
                            channels,
                            sources: vec![InputId::system()],
                        }
                    }
                    5 => {
                        let Ok(id) = InputId::new(format!("mic-{idx}")) else { continue };
                        Event::AddHardwareInput {
                            id,
                            name: "Mic".to_owned(),
                            channels: ChannelPair::PAIR_1_2,
                        }
                    }
                    6 => Event::RecordPluginCrash { plugin_id: "au.bad.plugin".to_owned() },
                    _ => Event::WorldCoreAudioRestarted,
                };

                if let Ok((next, _)) = reduce(&state, ev) {
                    prop_assert!(next.validate().is_ok());
                    state = next;
                }
            }
        }
    }
}
