use super::{Effect, Event, reduce};
use crate::{AppState, ChainOwner, DomainError, InputId, OutputId, PluginSlot, PluginSlotStatus};
use sz_protocol::{ChannelPair, MonitorMode, RouteGain};

#[test]
#[allow(clippy::too_many_lines)]
fn route_gain_mute_disconnect_mirror_monitor_and_default_clear() -> Result<(), DomainError> {
    let mut state = AppState::initial();
    let synth = InputId::new("in-synth")?;
    let phones = OutputId::new("out-phones")?;
    (state, _) = reduce(
        &state,
        Event::AddHardwareInput {
            id: synth.clone(),
            name: "Synth".to_owned(),
            device: None,
            channels: ChannelPair::PAIR_3_4,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::SetOutputSource {
            output_id: OutputId::primary(),
            input_id: synth.clone(),
            enabled: true,
        },
    )?;
    let minus_six = RouteGain::from_db(-6).map_err(|_| DomainError::EmptyIdentifier("gain"))?;
    let effects;
    (state, effects) = reduce(
        &state,
        Event::SetRouteGain {
            output_id: OutputId::primary(),
            input_id: synth.clone(),
            gain: minus_six,
        },
    )?;
    assert_eq!(
        effects,
        [Effect::UpdateRouteGains, Effect::PersistState],
        "a gain change never rebuilds the graph"
    );
    assert_eq!(
        state.outputs.first().and_then(|o| o.route_gain(&synth)),
        Some(minus_six)
    );

    // Mute retains route, disconnect removes it, reconnect starts at unity.
    (state, _) = reduce(
        &state,
        Event::SetRouteGain {
            output_id: OutputId::primary(),
            input_id: synth.clone(),
            gain: RouteGain::Muted,
        },
    )?;
    assert_eq!(
        state.outputs.first().and_then(|o| o.route_gain(&synth)),
        Some(RouteGain::Muted)
    );
    (state, _) = reduce(
        &state,
        Event::SetOutputSource {
            output_id: OutputId::primary(),
            input_id: synth.clone(),
            enabled: false,
        },
    )?;
    assert_eq!(
        state.outputs.first().and_then(|o| o.route_gain(&synth)),
        None
    );
    assert!(matches!(
        reduce(
            &state,
            Event::SetRouteGain {
                output_id: OutputId::primary(),
                input_id: synth.clone(),
                gain: minus_six,
            }
        ),
        Err(DomainError::RouteNotConnected { .. })
    ));
    (state, _) = reduce(
        &state,
        Event::SetOutputSource {
            output_id: OutputId::primary(),
            input_id: synth.clone(),
            enabled: true,
        },
    )?;
    assert_eq!(
        state.outputs.first().and_then(|o| o.route_gain(&synth)),
        Some(RouteGain::UNITY)
    );

    // Secondary starts mirrored: route/gain edits rejected while mirrored; uncheck restores gains.
    (state, _) = reduce(
        &state,
        Event::AddSecondaryOutput {
            id: phones.clone(),
            name: "Phones".to_owned(),
            channels: ChannelPair::PAIR_3_4,
            sources: vec![InputId::system()],
            mirror_primary: true,
        },
    )?;
    assert!(matches!(
        reduce(
            &state,
            Event::SetRouteGain {
                output_id: phones.clone(),
                input_id: InputId::system(),
                gain: minus_six,
            }
        ),
        Err(DomainError::OutputMirrorsPrimary(_))
    ));
    (state, _) = reduce(
        &state,
        Event::SetOutputMirror {
            output_id: phones.clone(),
            mirror_primary: false,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::SetRouteGain {
            output_id: phones.clone(),
            input_id: InputId::system(),
            gain: minus_six,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::SetOutputMirror {
            output_id: phones.clone(),
            mirror_primary: true,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::SetOutputMirror {
            output_id: phones.clone(),
            mirror_primary: false,
        },
    )?;
    assert_eq!(
        state
            .outputs
            .get(1)
            .and_then(|o| o.route_gain(&InputId::system())),
        Some(minus_six),
        "rechecking and unchecking Mirror main must preserve independent gains"
    );

    // Removing last slot clears stale chain bypass; Default clears Main chain & bypass only.
    (state, _) = reduce(
        &state,
        Event::SetOutputMonitorMode {
            output_id: OutputId::primary(),
            mode: MonitorMode::Side,
        },
    )?;
    let slot = PluginSlot {
        plugin_id: "au:eq".to_owned(),
        display_name: "EQ".to_owned(),
        nickname: None,
        format: crate::PluginFormat::AudioUnit,
        status: PluginSlotStatus::Healthy,
        bundle_path: None,
        state_b64: None,
    };
    (state, _) = reduce(
        &state,
        Event::AddPluginSlot {
            owner: ChainOwner::Output(OutputId::primary()),
            slot: slot.clone(),
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::SetOutputBypass {
            output_id: OutputId::primary(),
            bypassed: true,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::RemovePluginSlot {
            owner: ChainOwner::Output(OutputId::primary()),
            slot_index: 0,
        },
    )?;
    assert_eq!(state.outputs.first().map(|o| o.bypassed), Some(false));

    (state, _) = reduce(
        &state,
        Event::AddPluginSlot {
            owner: ChainOwner::Output(OutputId::primary()),
            slot,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::SetOutputBypass {
            output_id: OutputId::primary(),
            bypassed: true,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::ClearOutputChain {
            output_id: OutputId::primary(),
        },
    )?;
    let primary = state.outputs.first();
    assert_eq!(primary.map(|o| o.chain.len()), Some(0));
    assert_eq!(primary.map(|o| o.bypassed), Some(false));
    assert_eq!(primary.map(|o| o.monitor_mode), Some(MonitorMode::Side));
    assert_eq!(
        primary.and_then(|o| o.route_gain(&synth)),
        Some(RouteGain::UNITY)
    );
    Ok(())
}
