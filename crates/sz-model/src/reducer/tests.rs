use super::{Effect, Event, reduce};
use crate::{
    AppState, ChainOwner, DeviceUid, DomainError, InputId, OutputId, PluginSlot, PluginSlotStatus,
};
use proptest::prelude::*;
use sz_protocol::{BufferFrames, ChannelPair, SampleRate};

fn apply(state: &mut AppState, event: Event) -> Result<Vec<Effect>, DomainError> {
    let (next, effects) = reduce(state, event)?;
    *state = next;
    Ok(effects)
}

fn secondary(id: &str, channels: ChannelPair) -> Result<Event, DomainError> {
    Ok(Event::AddSecondaryOutput {
        id: OutputId::new(id)?,
        name: id.to_owned(),
        channels,
        sources: vec![InputId::system()],
        mirror_primary: false,
    })
}

#[test]
fn state_with_an_unknown_schema_version_is_invalid() {
    let mut state = AppState::initial();
    state.schema_version = 99;
    assert_eq!(state.validate(), Err(DomainError::UnsupportedSchema(99)));
}

#[test]
fn cannot_select_device_before_user_consent_i5() -> Result<(), DomainError> {
    let device_uid = DeviceUid::new("BabyfaceProFS")?;
    assert_eq!(
        reduce(&AppState::initial(), Event::SelectDevice { device_uid }),
        Err(DomainError::ConsentRequired)
    );
    Ok(())
}

#[test]
fn two_outputs_never_share_a_channel_pair() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    apply(&mut state, secondary("analyzer", ChannelPair::PAIR_5_6)?)?;
    assert_eq!(state.outputs.len(), 2);
    assert!(matches!(
        reduce(&state, secondary("overlap", ChannelPair::PAIR_5_6)?),
        Err(DomainError::OverlappingOutputChannels { .. })
    ));

    let move_primary = |channels| Event::SetOutputChannels {
        output_id: OutputId::primary(),
        channels,
    };
    assert!(matches!(
        reduce(&state, move_primary(ChannelPair::PAIR_5_6)),
        Err(DomainError::OverlappingOutputChannels { .. })
    ));
    apply(&mut state, move_primary(ChannelPair::PAIR_3_4))?;
    assert_eq!(
        state.outputs.first().map(|o| o.channels),
        Some(ChannelPair::PAIR_3_4)
    );
    Ok(())
}

#[test]
fn a_hardware_input_can_feed_a_secondary_output() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    let mic = InputId::new("hw-in-1")?;
    apply(
        &mut state,
        Event::AddHardwareInput {
            id: mic.clone(),
            name: "Mic 1/2".to_owned(),
            device: None,
            channels: ChannelPair::PAIR_1_2,
        },
    )?;
    apply(&mut state, secondary("sec-1", ChannelPair::PAIR_5_6)?)?;
    apply(
        &mut state,
        Event::SetOutputSource {
            output_id: OutputId::new("sec-1")?,
            input_id: mic.clone(),
            enabled: true,
        },
    )?;
    assert_eq!(
        state.outputs.get(1).map(|o| o.sources.clone()),
        Some(vec![InputId::system(), mic])
    );
    Ok(())
}

#[test]
fn learned_safety_offset_is_stored_per_device() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    apply(
        &mut state,
        Event::RecordLearnedSafetyOffset {
            device_uid: DeviceUid::new("Babyface")?,
            safety_frames: 80,
        },
    )?;
    assert_eq!(state.learned_safety_offsets.get("Babyface"), Some(&80));
    Ok(())
}

#[test]
fn losing_the_selected_device_falls_back_to_the_previous_one() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    let first = DeviceUid::new("DevA")?;
    let second = DeviceUid::new("DevB")?;
    let select_second = Event::SelectDevice {
        device_uid: second.clone(),
    };
    apply(
        &mut state,
        Event::GrantSystemAudioConsent {
            device_uid: first.clone(),
        },
    )?;
    apply(&mut state, select_second.clone())?;
    assert_eq!(state.selected_device_uid, Some(second.clone()));
    assert_eq!(state.fallback_device_uid, Some(first.clone()));

    let before = state.clone();
    assert_eq!(
        apply(&mut state, select_second)?,
        [Effect::RetrySelectedDevice]
    );
    assert_eq!(state, before);

    apply(
        &mut state,
        Event::WorldDeviceDisconnected { device_uid: second },
    )?;
    assert_eq!(state.selected_device_uid, Some(first));
    Ok(())
}

#[test]
fn output_bypass_is_stored_on_the_output() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    apply(
        &mut state,
        Event::SetOutputBypass {
            output_id: OutputId::primary(),
            bypassed: true,
        },
    )?;
    assert_eq!(state.outputs.first().map(|o| o.bypassed), Some(true));
    Ok(())
}

#[test]
fn a_crash_blocks_the_plugin_until_it_is_unblocked() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    let plugin_id = "au:1".to_owned();
    let status = |s: &AppState| {
        let slot = s.outputs.first().and_then(|o| o.chain.first());
        slot.map(|slot| slot.status)
    };
    apply(
        &mut state,
        Event::AddPluginSlot {
            owner: ChainOwner::Output(OutputId::primary()),
            slot: PluginSlot {
                plugin_id: plugin_id.clone(),
                display_name: "EQ".to_owned(),
                nickname: None,
                format: crate::PluginFormat::AudioUnit,
                status: PluginSlotStatus::Healthy,
                bundle_path: None,
                state_b64: None,
            },
        },
    )?;
    apply(
        &mut state,
        Event::RecordPluginCrash {
            plugin_id: plugin_id.clone(),
        },
    )?;
    assert_eq!(state.blocked_plugin_ids, ["au:1"]);
    assert_eq!(status(&state), Some(PluginSlotStatus::BlockedBySafeMode));

    apply(&mut state, Event::UnblockPlugin { plugin_id })?;
    assert_eq!(state.blocked_plugin_ids, Vec::<String>::new());
    assert_eq!(status(&state), Some(PluginSlotStatus::Healthy));
    Ok(())
}

#[test]
fn only_secondary_outputs_and_hardware_inputs_can_be_removed() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    apply(&mut state, secondary("sec", ChannelPair::PAIR_5_6)?)?;
    apply(
        &mut state,
        Event::RemoveSecondaryOutput {
            id: OutputId::new("sec")?,
        },
    )?;
    assert_eq!(state.outputs.len(), 1);
    assert_eq!(
        reduce(
            &state,
            Event::RemoveSecondaryOutput {
                id: OutputId::primary()
            }
        ),
        Err(DomainError::CannotRemovePrimaryOutput)
    );
    assert_eq!(
        reduce(
            &state,
            Event::RemoveInput {
                id: InputId::system()
            }
        ),
        Err(DomainError::CannotRemoveSystemInput)
    );
    Ok(())
}

proptest! {
    #[test]
    fn arbitrary_event_sequences_preserve_state_invariants(
        ops in proptest::collection::vec(0u8..15, 1..60),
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
                        mirror_primary: false,
                    }
                }
                5 => {
                    let Ok(id) = InputId::new(format!("mic-{idx}")) else { continue };
                    Event::AddHardwareInput {
                        id,
                        name: "Mic".to_owned(),
                        device: None,
                        channels: ChannelPair::PAIR_1_2,
                    }
                }
                6 => Event::RecordPluginCrash { plugin_id: "au.bad.plugin".to_owned() },
                7 => Event::UnblockPlugin { plugin_id: "au.bad.plugin".to_owned() },
                8 => {
                    let Ok(device_uid) = DeviceUid::new("Babyface") else { continue };
                    Event::RecordLearnedSafetyOffset { device_uid, safety_frames: 96 }
                }
                9 => {
                    let pair_left = u16::try_from((idx % 6) * 2).unwrap_or(0);
                    let Ok(channels) = ChannelPair::new(pair_left) else { continue };
                    Event::SetOutputChannels { output_id: OutputId::primary(), channels }
                }
                10 => {
                    let Some(out) = state.outputs.get(idx % state.outputs.len()) else { continue };
                    Event::SetOutputMirror { output_id: out.id.clone(), mirror_primary: idx % 2 == 0 }
                }
                11 => {
                    let Some(input) = state.inputs.get(idx % state.inputs.len()) else { continue };
                    Event::SetInputBypass { input_id: input.id.clone(), bypassed: idx % 2 == 0 }
                }
                12 => {
                    let Some(input) = state.inputs.get(idx % state.inputs.len()) else { continue };
                    let Ok(channels) = ChannelPair::new(u16::try_from((idx % 4) * 2).unwrap_or(0)) else { continue };
                    Event::SetInputChannels { input_id: input.id.clone(), channels }
                }
                13 => {
                    let Some(input) = state.inputs.get(idx % state.inputs.len()) else { continue };
                    Event::AddPluginSlot {
                        owner: ChainOwner::Input(input.id.clone()),
                        slot: PluginSlot {
                            plugin_id: if idx % 3 == 0 { "au.bad.plugin" } else { "au.ok" }.to_owned(),
                            display_name: "P".to_owned(),
                            nickname: None,
                            format: crate::PluginFormat::AudioUnit,
                            status: PluginSlotStatus::Healthy,
                            bundle_path: None,
                            state_b64: None,
                        },
                    }
                }
                _ => Event::WorldCoreAudioRestarted,
            };

            if let Ok((next, _)) = reduce(&state, ev) {
                prop_assert!(next.validate().is_ok());
                prop_assert!(next.inputs.iter().filter(|i| i.id != InputId::system()).count() <= crate::MAX_HARDWARE_INPUTS);
                prop_assert!(!next.outputs.iter().any(|o| o.is_primary && o.mirror_primary));
                state = next;
            }
        }
    }
}
