//! Microphones of other devices than the playing one (D58).

use super::{Event, reduce};
use crate::{AppState, DeviceUid, DomainError, InputDevice, InputId, OutputId};
use sz_protocol::ChannelPair;

fn device(uid: &str) -> Result<Option<InputDevice>, DomainError> {
    Ok(Some(InputDevice {
        uid: DeviceUid::new(uid)?,
        name: uid.to_owned(),
    }))
}

fn add(state: &AppState, id: &str, device: Option<InputDevice>) -> Result<AppState, DomainError> {
    let event = Event::AddHardwareInput {
        id: InputId::new(id)?,
        name: id.to_owned(),
        device,
        channels: ChannelPair::PAIR_1_2,
    };
    Ok(reduce(state, event)?.0)
}

fn arm(state: &AppState, id: &str, armed: bool) -> Result<AppState, DomainError> {
    let input_id = InputId::new(id)?;
    Ok(reduce(state, Event::SetInputArmed { input_id, armed })?.0)
}

#[test]
fn the_same_channels_of_two_devices_do_not_clash_and_have_their_own_switch()
-> Result<(), DomainError> {
    let state = add(&AppState::initial(), "own", None)?;
    let state = add(&state, "airpods", device("AirPods")?)?;
    let state = add(&state, "mac", device("Mac")?)?;
    assert!(matches!(
        add(&state, "twice", device("Mac")?),
        Err(DomainError::OverlappingInputChannels { .. })
    ));
    let state = arm(&state, "mac", false)?;
    let armed =
        |s: &AppState| -> Vec<bool> { s.inputs.iter().map(|i| s.is_input_armed(&i.id)).collect() };
    assert_eq!(armed(&state), [true, true, true, false]);
    // Saved and read back, and forgotten once the input is removed.
    let json = serde_json::to_string(&state).unwrap_or_default();
    assert_eq!(
        serde_json::from_str::<AppState>(&json).ok(),
        Some(state.clone())
    );
    let id = InputId::new("mac")?;
    let state = reduce(&state, Event::RemoveInput { id })?.0;
    let state = add(&state, "mac", device("Mac")?)?;
    assert_eq!(armed(&state), [true; 4]);
    Ok(())
}

#[test]
fn moving_an_input_to_a_microphone_takes_its_switch_along_and_its_speakers_away()
-> Result<(), DomainError> {
    let mut state = add(&AppState::initial(), "in", None)?;
    let input_id = InputId::new("in")?;
    let connect = Event::SetOutputSource {
        output_id: OutputId::primary(),
        input_id: input_id.clone(),
        enabled: true,
    };
    state = reduce(&state, connect.clone())?.0;
    state = arm(&state, "in", false)?;
    let to = |device| Event::SetInputDevice {
        input_id: input_id.clone(),
        name: "Mac".to_owned(),
        device,
        channels: ChannelPair::PAIR_1_2,
    };
    let heard = |s: &AppState| s.outputs.iter().any(|o| o.sources.contains(&input_id));
    state = reduce(&state, to(device("Mac")?))?.0;
    assert!(
        !heard(&state),
        "a microphone next to the speakers would howl"
    );
    assert!(!state.is_input_armed(&input_id));
    assert_eq!(state.disarmed_inputs, []);
    assert_eq!(state.inputs.last().map(|i| i.name.as_str()), Some("Mac"));
    // Connected on purpose, it stays connected when it moves on.
    state = reduce(&state, connect)?.0;
    state = reduce(&state, to(device("AirPods")?))?.0;
    assert!(heard(&state));
    state = reduce(&state, to(None))?.0;
    assert!(state.disarmed_mics.is_empty() && !state.is_input_armed(&input_id));
    Ok(())
}
