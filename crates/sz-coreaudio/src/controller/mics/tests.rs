use super::*;
use sz_model::reducer::{Event, reduce};
use sz_model::{DomainError, InputDevice, InputId, OutputId};
use sz_protocol::RouteGain;

fn info(uid: &str, transport: Transport) -> AudioDeviceInfo {
    AudioDeviceInfo {
        device_id: 1,
        uid: uid.to_owned(),
        name: uid.to_owned(),
        output_channels: 0,
        input_channels: 1,
        output_pair_names: Vec::new(),
        input_pair_names: Vec::new(),
        nominal_sample_rate: 24_000.0,
        is_default_output: false,
        is_built_in: false,
        transport,
        headphones: false,
        hardware_volume: None,
        hardware_mute: None,
    }
}

#[test]
fn a_bluetooth_microphone_opens_only_while_somebody_uses_it() -> Result<(), DomainError> {
    let id = InputId::new("in-1")?;
    let add = Event::AddHardwareInput {
        id: id.clone(),
        name: "AirPods".to_owned(),
        device: Some(InputDevice {
            uid: DeviceUid::new("20-52:input")?,
            name: "AirPods".to_owned(),
        }),
        channels: ChannelPair::PAIR_1_2,
    };
    let (mut state, _) = reduce(&AppState::initial(), add)?;
    let (airpods, built_in) = (
        info("20-52:input", Transport::Bluetooth),
        info("20-52:input", Transport::BuiltIn),
    );
    let ask = |state: &AppState, device: Option<&AudioDeviceInfo>, recording| {
        state
            .inputs
            .last()
            .map(|input| wanted(state, input, device, Some("20-52:input"), recording))
    };
    assert_eq!(ask(&state, None, true), Some(Err(MicStatus::Disconnected)));
    assert_eq!(
        ask(&state, Some(&airpods), false),
        Some(Err(MicStatus::Idle))
    );
    assert_eq!(ask(&state, Some(&airpods), true), Some(Ok(())));
    // Any other microphone behaves like an interface input: always on, so its meter moves.
    assert_eq!(ask(&state, Some(&built_in), false), Some(Ok(())));

    let listen = |state: &AppState, gain| {
        let connected = reduce(
            state,
            Event::SetOutputSource {
                output_id: OutputId::primary(),
                input_id: id.clone(),
                enabled: true,
            },
        )?
        .0;
        reduce(
            &connected,
            Event::SetRouteGain {
                output_id: OutputId::primary(),
                input_id: id.clone(),
                gain,
            },
        )
        .map(|r| r.0)
    };
    let heard = listen(&state, RouteGain::UNITY)?;
    assert_eq!(ask(&heard, Some(&airpods), false), Some(Ok(())));
    let muted = listen(&state, RouteGain::Muted)?;
    assert_eq!(
        ask(&muted, Some(&airpods), false),
        Some(Err(MicStatus::Idle))
    );

    let (off, _) = reduce(
        &heard,
        Event::SetInputArmed {
            input_id: id.clone(),
            armed: false,
        },
    )?;
    assert_eq!(ask(&off, Some(&airpods), true), Some(Err(MicStatus::Off)));
    state.keep_headphones_hq = true;
    assert_eq!(
        ask(&state, Some(&airpods), true),
        Some(Err(MicStatus::KeptClosed))
    );
    Ok(())
}
