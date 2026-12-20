use super::*;
use crate::PluginSlotStatus;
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
                mirror_primary: false,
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
                mirror_primary: false,
            },
        );
        assert!(matches!(
            err,
            Err(DomainError::OverlappingOutputChannels { .. })
        ));
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn output_channels_sources_unblock_and_learned_safety_preserve_invariants() {
    let mut state = AppState::initial();
    if let (Ok(sec_id), Ok(hw_id), Ok(dev_uid)) = (
        OutputId::new("sec-1"),
        InputId::new("hw-in-1"),
        DeviceUid::new("Babyface"),
    ) {
        assert!(
            reduce(
                &state,
                Event::AddHardwareInput {
                    id: hw_id.clone(),
                    name: "Mic 1/2".to_owned(),
                    channels: ChannelPair::PAIR_1_2,
                }
            )
            .map(|(s, _)| state = s)
            .is_ok()
        );
        assert!(
            reduce(
                &state,
                Event::AddSecondaryOutput {
                    id: sec_id.clone(),
                    name: "Analyzer".to_owned(),
                    channels: ChannelPair::PAIR_5_6,
                    sources: vec![InputId::system()],
                    mirror_primary: false,
                }
            )
            .map(|(s, _)| state = s)
            .is_ok()
        );
        // Primary cannot move onto 5/6 while secondary occupies 5/6.
        assert!(matches!(
            reduce(
                &state,
                Event::SetOutputChannels {
                    output_id: OutputId::primary(),
                    channels: ChannelPair::PAIR_5_6,
                }
            ),
            Err(DomainError::OverlappingOutputChannels { .. })
        ));
        // Primary CAN move onto 3/4 (disjoint).
        assert!(
            reduce(
                &state,
                Event::SetOutputChannels {
                    output_id: OutputId::primary(),
                    channels: ChannelPair::PAIR_3_4,
                }
            )
            .map(|(s, _)| state = s)
            .is_ok()
        );
        // Route hardware input to secondary output.
        assert!(
            reduce(
                &state,
                Event::SetOutputSource {
                    output_id: sec_id.clone(),
                    input_id: hw_id,
                    enabled: true,
                }
            )
            .map(|(s, _)| state = s)
            .is_ok()
        );
        assert_eq!(state.outputs.get(1).map(|o| o.sources.len()), Some(2));
        // Record crash then unblock.
        assert!(
            reduce(
                &state,
                Event::RecordPluginCrash {
                    plugin_id: "vst3:bad".to_owned()
                }
            )
            .map(|(s, _)| state = s)
            .is_ok()
        );
        assert_eq!(state.blocked_plugin_ids.len(), 1);
        assert!(
            reduce(
                &state,
                Event::UnblockPlugin {
                    plugin_id: "vst3:bad".to_owned()
                }
            )
            .map(|(s, _)| state = s)
            .is_ok()
        );
        assert_eq!(state.blocked_plugin_ids.len(), 0);
        // Record learned safety offset (clamped to valid range).
        assert!(
            reduce(
                &state,
                Event::RecordLearnedSafetyOffset {
                    device_uid: dev_uid,
                    safety_frames: 80,
                }
            )
            .map(|(s, _)| state = s)
            .is_ok()
        );
        assert_eq!(state.learned_safety_offsets.get("Babyface"), Some(&80));
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn presets_fallback_bypass_and_removal_contracts() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    let mut bad_schema = state.clone();
    bad_schema.schema_version = 99;
    assert_eq!(
        bad_schema.validate(),
        Err(DomainError::UnsupportedSchema(99))
    );
    assert_eq!(InputId::system().as_str(), "system");
    assert_eq!(OutputId::primary().as_str(), "primary");

    let d1 = DeviceUid::new("DevA")?;
    let d2 = DeviceUid::new("DevB")?;
    let sec_id = OutputId::new("sec-2")?;
    (state, _) = reduce(
        &state,
        Event::GrantSystemAudioConsent {
            device_uid: d1.clone(),
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::SelectDevice {
            device_uid: d2.clone(),
        },
    )?;
    assert_eq!(state.selected_device_uid, Some(d2.clone()));
    assert_eq!(state.fallback_device_uid, Some(d1.clone()));
    let (retry, effects) = reduce(
        &state,
        Event::SelectDevice {
            device_uid: d2.clone(),
        },
    )?;
    assert_eq!(retry, state);
    assert_eq!(effects, [Effect::RetrySelectedDevice]);
    (state, _) = reduce(&state, Event::WorldDeviceDisconnected { device_uid: d2 })?;
    assert_eq!(state.selected_device_uid, Some(d1));

    (state, _) = reduce(
        &state,
        Event::SetOutputBypass {
            output_id: OutputId::primary(),
            bypassed: true,
        },
    )?;
    assert_eq!(state.outputs.first().map(|o| o.bypassed), Some(true));

    let preset = ChainPreset::legacy_chain(
        "Studio",
        vec![PluginSlot {
            plugin_id: "au:1".to_owned(),
            display_name: "EQ".to_owned(),
            format: crate::PluginFormat::AudioUnit,
            status: PluginSlotStatus::Healthy,
            bundle_path: None,
            state_b64: None,
        }],
    );
    (state, _) = reduce(&state, Event::SavePreset(preset))?;
    (state, _) = reduce(
        &state,
        Event::DuplicatePreset {
            source_name: "Studio".to_owned(),
            new_name: "Studio Copy".to_owned(),
        },
    )?;
    assert_eq!(state.presets.len(), 2);
    (state, _) = reduce(
        &state,
        Event::ApplyPreset {
            preset_name: "Studio Copy".to_owned(),
            output_id: OutputId::primary(),
            connected_devices: None,
            active_device_uid: None,
        },
    )?;
    assert_eq!(state.outputs.first().map(|o| o.chain.len()), Some(1));

    (state, _) = reduce(
        &state,
        Event::RecordPluginCrash {
            plugin_id: "au:1".to_owned(),
        },
    )?;
    assert_eq!(
        state
            .outputs
            .first()
            .and_then(|o| o.chain.first())
            .map(|sl| sl.status),
        Some(PluginSlotStatus::BlockedBySafeMode)
    );
    (state, _) = reduce(
        &state,
        Event::UnblockPlugin {
            plugin_id: "au:1".to_owned(),
        },
    )?;
    assert_eq!(
        state
            .outputs
            .first()
            .and_then(|o| o.chain.first())
            .map(|sl| sl.status),
        Some(PluginSlotStatus::Healthy)
    );

    (state, _) = reduce(
        &state,
        Event::AddSecondaryOutput {
            id: sec_id.clone(),
            name: "Sub".to_owned(),
            channels: ChannelPair::PAIR_5_6,
            sources: vec![InputId::system()],
            mirror_primary: false,
        },
    )?;
    (state, _) = reduce(&state, Event::RemoveSecondaryOutput { id: sec_id })?;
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
