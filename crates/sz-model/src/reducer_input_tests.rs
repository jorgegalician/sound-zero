use super::*;
use crate::PluginSlotStatus;

fn pair(left: u16) -> ChannelPair {
    ChannelPair::new(left).unwrap_or(ChannelPair::PAIR_1_2)
}

#[test]
fn input_chains_mirror_and_hardware_input_limits() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    let slot = PluginSlot {
        plugin_id: "au:gate".to_owned(),
        display_name: "Gate".to_owned(),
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

    for bad in [1.01_f32, -0.1, f32::NAN, f32::INFINITY] {
        assert_eq!(AppVolume::from_scalar(bad), None, "{bad}");
    }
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
