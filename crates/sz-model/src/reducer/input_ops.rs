//! Where a hardware input plugs in, whether it is armed, and how it is passed on.
//! Thread: Main thread (pure functions).

use crate::input_device::Socket;
use crate::reducer::Effect;
use crate::reducer::nodes::{changed, input_mut};
use crate::{AppState, DomainError, InputDevice, InputId, InputKind, InputNode, InputSend};
use sz_protocol::{ChannelPair, MonitorMode, RouteGain};

pub(crate) fn add_hardware_input(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    id: InputId,
    name: String,
    device: Option<InputDevice>,
    channels: ChannelPair,
) -> Result<(), DomainError> {
    if next.inputs.iter().any(|i| i.id == id) {
        return Err(DomainError::DuplicateInputId(id.as_str().to_owned()));
    }
    next.inputs.push(InputNode {
        id,
        name,
        kind: InputKind::Hardware { channels },
        device,
        chain: Vec::new(),
        bypassed: false,
        send: InputSend::default(),
        monitor_mode: MonitorMode::Stereo,
    });
    changed(effects);
    Ok(())
}

/// Other channels of the device the input is on.
pub(crate) fn set_input_channels(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    id: &InputId,
    channels: ChannelPair,
) -> Result<(), DomainError> {
    let device = input_mut(next, id)?.device.clone();
    set_input_device(next, effects, id, device, channels)
}

/// A disarmed input stays disarmed wherever it moves. Leaving the playing interface also takes it
/// off every output, as for a new microphone: next to the speakers it would howl.
pub(crate) fn set_input_device(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    id: &InputId,
    device: Option<InputDevice>,
    channels: ChannelPair,
) -> Result<(), DomainError> {
    let before = socket(next, id)?;
    let disarmed = next.is_socket_disarmed(&before);
    next.set_socket_disarmed(&before, false);
    if before.device.is_none() && device.is_some() {
        for output in &mut next.outputs {
            output.sources.retain(|source| source != id);
            output.source_gains.remove(id);
        }
    }
    let input = input_mut(next, id)?;
    input.kind = InputKind::Hardware { channels };
    input.device = device;
    if disarmed {
        let after = socket(next, id)?;
        next.set_socket_disarmed(&after, true);
    }
    changed(effects);
    Ok(())
}

/// Moves the same live gains as a route fader, so it neither clicks nor rebuilds the graph.
pub(crate) fn set_input_armed(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    id: &InputId,
    armed: bool,
) -> Result<(), DomainError> {
    let socket = socket(next, id)?;
    next.set_socket_disarmed(&socket, !armed);
    effects.push(Effect::UpdateRouteGains);
    effects.push(Effect::PersistState);
    Ok(())
}

/// System audio has no arm button and never reaches the Sound Zero input device: a call would
/// hear itself.
fn socket(next: &mut AppState, id: &InputId) -> Result<Socket, DomainError> {
    input_mut(next, id)?
        .socket()
        .ok_or(DomainError::HardwareInputOnly)
}

pub(crate) fn set_input_send_channels(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    id: &InputId,
    channels: Option<ChannelPair>,
) -> Result<(), DomainError> {
    let own = socket(next, id)?.channels;
    if let Some(bad) = channels.filter(|c| !InputSend::fits(*c)) {
        return Err(DomainError::SendChannelsOutOfRange(bad));
    }
    // Picking the input's own pair keeps following it.
    input_mut(next, id)?.send.channels = channels.filter(|c| *c != own);
    changed(effects);
    Ok(())
}

/// `None` disconnects. A level change moves the live gain; connecting rebuilds the graph.
pub(crate) fn set_input_send_gain(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    id: &InputId,
    gain: Option<RouteGain>,
) -> Result<(), DomainError> {
    socket(next, id)?;
    let previous = core::mem::replace(&mut input_mut(next, id)?.send.gain, gain);
    if previous.is_some() == gain.is_some() {
        effects.push(Effect::UpdateRouteGains);
        effects.push(Effect::PersistState);
    } else {
        changed(effects);
    }
    Ok(())
}
