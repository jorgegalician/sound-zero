use super::{Effect, Event, reduce};
use crate::{
    AppState, AppVolume, ChainOwner, DomainError, InputId, OutputId, PluginSlot, PluginSlotStatus,
};
use sz_protocol::{ChannelPair, RouteGain};

fn pair(left: u16) -> ChannelPair {
    ChannelPair::new(left).unwrap_or(ChannelPair::PAIR_1_2)
}

#[test]
fn input_chains_mirror_and_hardware_input_limits() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    let slot = PluginSlot {
        plugin_id: "au:gate".to_owned(),
        display_name: "Gate".to_owned(),
        nickname: None,
        format: crate::PluginFormat::AudioUnit,
        status: PluginSlotStatus::Healthy,
        bundle_path: None,
        state_b64: None,
    };
    (state, _) = reduce(
        &state,
        Event::AddPluginSlot {
            owner: ChainOwner::Input(InputId::system()),
            slot: slot.clone(),
        },
    )?;
    assert_eq!(state.inputs.first().map(|i| i.chain.len()), Some(1));
    assert_eq!(state.outputs.first().map(|o| o.chain.len()), Some(0));
    (state, _) = reduce(
        &state,
        Event::SetInputBypass {
            input_id: InputId::system(),
            bypassed: true,
        },
    )?;
    assert_eq!(state.inputs.first().map(|i| i.bypassed), Some(true));
    assert_eq!(
        reduce(
            &state,
            Event::AddPluginSlot {
                owner: ChainOwner::Input(InputId::new("nope")?),
                slot,
            }
        ),
        Err(DomainError::UnknownInput("nope".to_owned()))
    );

    Ok(())
}

#[test]
fn hardware_input_limits_and_mirror_main() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    // Four stereo inputs fit, a fifth does not; two inputs never share a channel.
    for (n, left) in [0u16, 2, 4, 6].into_iter().enumerate() {
        (state, _) = reduce(
            &state,
            Event::AddHardwareInput {
                id: InputId::new(format!("hw-in-{n}"))?,
                name: format!("In {n}"),
                device: None,
                channels: pair(left),
            },
        )?;
    }
    assert_eq!(
        reduce(
            &state,
            Event::AddHardwareInput {
                id: InputId::new("hw-in-9")?,
                name: "In 9".to_owned(),
                device: None,
                channels: pair(8),
            },
        ),
        Err(DomainError::TooManyHardwareInputs(5))
    );
    assert!(matches!(
        reduce(
            &state,
            Event::SetInputChannels {
                input_id: InputId::new("hw-in-0")?,
                channels: ChannelPair::PAIR_3_4,
            },
        ),
        Err(DomainError::OverlappingInputChannels { .. })
    ));

    // An input may not reuse an output's id: chains are addressed by either.
    assert!(matches!(
        reduce(
            &state,
            Event::RemoveInput {
                id: InputId::new("hw-in-3")?
            }
        )
        .and_then(|(s, _)| reduce(
            &s,
            Event::AddHardwareInput {
                id: InputId::new("primary")?,
                name: "Clash".to_owned(),
                device: None,
                channels: pair(6),
            }
        )),
        Err(DomainError::DuplicateInputId(_))
    ));

    (state, _) = reduce(
        &state,
        Event::AddSecondaryOutput {
            id: OutputId::new("sec")?,
            name: "Phones".to_owned(),
            channels: ChannelPair::PAIR_3_4,
            sources: vec![InputId::system()],
            mirror_primary: true,
        },
    )?;
    assert_eq!(state.outputs.get(1).map(|o| o.mirror_primary), Some(true));
    assert_eq!(
        reduce(
            &state,
            Event::SetOutputMirror {
                output_id: OutputId::primary(),
                mirror_primary: true,
            }
        ),
        Err(DomainError::PrimaryCannotMirror)
    );
    Ok(())
}

#[test]
fn app_volumes_attenuate_only_and_favourites_toggle() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    let half = AppVolume::from_scalar(0.5).ok_or(DomainError::EmptyIdentifier("vol"))?;
    (state, _) = reduce(
        &state,
        Event::SetAppVolume {
            app_id: "com.apple.Music".to_owned(),
            volume: half,
        },
    )?;
    assert_eq!(state.app_volumes.get("com.apple.Music"), Some(&half));
    let (state_full, effects) = reduce(
        &state,
        Event::SetAppVolume {
            app_id: "com.apple.Music".to_owned(),
            volume: AppVolume::FULL,
        },
    )?;
    assert!(
        state_full.app_volumes.is_empty(),
        "full scale is the default"
    );
    assert_eq!(
        effects,
        vec![Effect::PersistState],
        "no graph rebuild for app levels"
    );

    assert!(serde_json::from_str::<AppVolume>("1001").is_err());

    (state, _) = reduce(
        &state,
        Event::SetAppFavorite {
            app_id: "us.zoom.xos".to_owned(),
            favorite: true,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::SetAppFavorite {
            app_id: "us.zoom.xos".to_owned(),
            favorite: true,
        },
    )?;
    assert_eq!(state.favorite_apps, vec!["us.zoom.xos".to_owned()]);
    assert_eq!(
        reduce(
            &state,
            Event::SetAppFavorite {
                app_id: " ".to_owned(),
                favorite: true,
            }
        ),
        Err(DomainError::EmptyIdentifier("app_id"))
    );
    Ok(())
}

#[test]
fn muting_an_app_silences_it_in_the_driver_and_unmuting_restores_its_slider()
-> Result<(), DomainError> {
    let music = || "com.apple.Music".to_owned();
    let mute = |muted| Event::SetAppMuted {
        app_id: music(),
        muted,
    };
    let half = AppVolume::from_scalar(0.5).ok_or(DomainError::EmptyIdentifier("vol"))?;
    let (state, _) = reduce(
        &AppState::initial(),
        Event::SetAppVolume {
            app_id: music(),
            volume: half,
        },
    )?;
    let (muted, effects) = reduce(&state, mute(true))?;
    assert_eq!(effects, vec![Effect::PersistState], "no graph rebuild");
    assert!(muted.is_app_muted("com.apple.Music"));
    assert_eq!(muted.app_volume("com.apple.Music"), half, "slider kept");
    assert_eq!(
        muted.driver_app_volumes().get("com.apple.Music"),
        Some(&AppVolume::SILENT)
    );
    assert_eq!(reduce(&muted, mute(true))?.1, vec![], "idempotent");

    let (unmuted, _) = reduce(&muted, mute(false))?;
    assert_eq!(unmuted, state, "unmute restores the exact prior state");

    // A muted app at full scale is still silenced, and moving its slider unmutes it.
    let (full_muted, _) = reduce(&AppState::initial(), mute(true))?;
    assert_eq!(
        full_muted.driver_app_volumes().get("com.apple.Music"),
        Some(&AppVolume::SILENT)
    );
    let (dragged, effects) = reduce(
        &full_muted,
        Event::SetAppVolume {
            app_id: music(),
            volume: AppVolume::FULL,
        },
    )?;
    assert!(!dragged.is_app_muted("com.apple.Music"));
    assert_eq!(effects, vec![Effect::PersistState]);
    assert!(dragged.driver_app_volumes().is_empty());

    assert_eq!(
        reduce(
            &AppState::initial(),
            Event::SetAppMuted {
                app_id: " ".to_owned(),
                muted: true,
            }
        ),
        Err(DomainError::EmptyIdentifier("app_id"))
    );
    Ok(())
}

#[test]
fn an_input_passes_through_to_the_same_channels_until_told_otherwise() -> Result<(), DomainError> {
    let mic = InputId::new("mic")?;
    let mut state = AppState::initial();
    let mut apply = |event| -> Result<(AppState, Vec<Effect>), DomainError> {
        let (next, effects) = reduce(&state, event)?;
        state = next.clone();
        Ok((next, effects))
    };
    let sent = |s: &AppState| {
        let input = s.inputs.iter().find(|i| i.id.as_str() == "mic")?;
        Some((input.send_channels()?.left(), s.sent_gain(input)?))
    };
    let channels = |channels| Event::SetInputSendChannels {
        input_id: InputId(String::from("mic")),
        channels,
    };
    let gain = |gain| Event::SetInputSendGain {
        input_id: InputId(String::from("mic")),
        gain,
    };
    let own = |left| Event::SetInputChannels {
        input_id: InputId(String::from("mic")),
        channels: pair(left),
    };
    let add = Event::AddHardwareInput {
        id: mic.clone(),
        name: "Mic".to_owned(),
        device: None,
        channels: pair(2),
    };
    assert_eq!(sent(&apply(add)?.0), Some((2, RouteGain::UNITY)));
    assert_eq!(sent(&apply(own(4))?.0), Some((4, RouteGain::UNITY)));

    // A chosen pair stays when the input moves; choosing its own pair follows it again.
    apply(channels(Some(pair(0))))?;
    assert_eq!(sent(&apply(own(6))?.0), Some((0, RouteGain::UNITY)));
    apply(channels(Some(pair(6))))?;
    assert_eq!(sent(&apply(own(8))?.0), Some((8, RouteGain::UNITY)));
    // Pairs past the device's 16 channels are not sent anywhere the user did not ask for.
    assert_eq!(sent(&apply(own(16))?.0), None);
    assert_eq!(
        apply(channels(Some(pair(16)))),
        Err(DomainError::SendChannelsOutOfRange(pair(16)))
    );
    apply(own(0))?;

    let (_, effects) = apply(gain(Some(RouteGain::from_db(-6).unwrap_or_default())))?;
    assert!(
        !effects.contains(&Effect::RebuildAudioGraph),
        "a level moves live"
    );
    let (disarmed, _) = apply(Event::SetInputArmed {
        input_id: mic.clone(),
        armed: false,
    })?;
    assert_eq!(sent(&disarmed), Some((0, RouteGain::Muted)));
    let (cut, effects) = apply(gain(None))?;
    assert_eq!(sent(&cut), None);
    assert!(effects.contains(&Effect::RebuildAudioGraph));

    // System audio never goes there, and a state saved before D56 passes straight through.
    let system = Event::SetInputSendGain {
        input_id: InputId::system(),
        gain: Some(RouteGain::UNITY),
    };
    assert_eq!(apply(system), Err(DomainError::HardwareInputOnly));
    let old = r#"{"id":"mic","name":"Mic","kind":{"Hardware":{"channels":2}},"chain":[]}"#;
    let old: crate::InputNode =
        serde_json::from_str(old).map_err(|_| DomainError::ConsentRequired)?;
    assert_eq!(old.send_channels(), Some(pair(2)));
    assert_eq!(old.send.gain, Some(RouteGain::UNITY));
    Ok(())
}
