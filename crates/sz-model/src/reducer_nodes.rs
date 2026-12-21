//! Input and output node mutation helpers for `reducer::reduce`.
//! Thread: Main thread (pure functions).

use crate::reducer::Effect;
use crate::{
    AppState, AppVolume, DomainError, InputId, InputKind, InputNode, OutputId, OutputNode,
};
use std::collections::BTreeMap;
use sz_protocol::{ChannelPair, MonitorMode, RouteGain};

fn changed(effects: &mut Vec<Effect>) {
    effects.push(Effect::RebuildAudioGraph);
    effects.push(Effect::PersistState);
}

pub(crate) fn input_mut<'a>(
    next: &'a mut AppState,
    id: &InputId,
) -> Result<&'a mut InputNode, DomainError> {
    next.inputs
        .iter_mut()
        .find(|i| &i.id == id)
        .ok_or_else(|| DomainError::UnknownInput(id.as_str().to_owned()))
}

pub(crate) fn add_hardware_input(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    id: InputId,
    name: String,
    channels: ChannelPair,
) -> Result<(), DomainError> {
    if next.inputs.iter().any(|i| i.id == id) {
        return Err(DomainError::DuplicateInputId(id.as_str().to_owned()));
    }
    next.inputs.push(InputNode {
        id,
        name,
        kind: InputKind::Hardware { channels },
        chain: Vec::new(),
        bypassed: false,
    });
    changed(effects);
    Ok(())
}

pub(crate) fn remove_input(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    id: &InputId,
) -> Result<(), DomainError> {
    if *id == InputId::system() {
        return Err(DomainError::CannotRemoveSystemInput);
    }
    let before = next.inputs.len();
    next.inputs.retain(|i| &i.id != id);
    if next.inputs.len() == before {
        return Err(DomainError::UnknownInput(id.as_str().to_owned()));
    }
    for out in &mut next.outputs {
        out.sources.retain(|s| s != id);
        out.source_gains.remove(id);
    }
    changed(effects);
    Ok(())
}

pub(crate) fn set_input_channels(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    id: &InputId,
    channels: ChannelPair,
) -> Result<(), DomainError> {
    let input = input_mut(next, id)?;
    match &mut input.kind {
        InputKind::Hardware { channels: current } => *current = channels,
        InputKind::System => return Err(DomainError::UnknownInput(id.as_str().to_owned())),
    }
    changed(effects);
    Ok(())
}

pub(crate) struct NewOutput {
    pub id: OutputId,
    pub name: String,
    pub channels: ChannelPair,
    pub sources: Vec<InputId>,
    pub mirror_primary: bool,
}

pub(crate) fn add_secondary_output(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    new: NewOutput,
) -> Result<(), DomainError> {
    for existing in &next.outputs {
        if existing.id == new.id {
            return Err(DomainError::DuplicateOutputId(new.id.as_str().to_owned()));
        }
        if existing.channels.overlaps(new.channels) {
            return Err(DomainError::OverlappingOutputChannels {
                first: existing.channels,
                second: new.channels,
            });
        }
    }
    next.outputs.push(OutputNode {
        id: new.id,
        name: new.name,
        channels: new.channels,
        is_primary: false,
        bypassed: false,
        sources: new.sources,
        source_gains: BTreeMap::new(),
        chain: Vec::new(),
        mirror_primary: new.mirror_primary,
        monitor_mode: MonitorMode::Stereo,
    });
    changed(effects);
    Ok(())
}

pub(crate) fn output_mut<'a>(
    next: &'a mut AppState,
    id: &OutputId,
) -> Result<&'a mut OutputNode, DomainError> {
    next.outputs
        .iter_mut()
        .find(|o| &o.id == id)
        .ok_or_else(|| DomainError::UnknownOutput(id.as_str().to_owned()))
}

pub(crate) fn set_output_source(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    output_id: &OutputId,
    input_id: &InputId,
    enabled: bool,
) -> Result<(), DomainError> {
    if !next.inputs.iter().any(|i| &i.id == input_id) {
        return Err(DomainError::UnknownInput(input_id.as_str().to_owned()));
    }
    let out = output_mut(next, output_id)?;
    if out.mirror_primary {
        return Err(DomainError::OutputMirrorsPrimary(
            output_id.as_str().to_owned(),
        ));
    }
    if enabled {
        if !out.sources.contains(input_id) {
            out.sources.push(input_id.clone());
        }
        out.source_gains.remove(input_id);
    } else {
        out.sources.retain(|s| s != input_id);
        out.source_gains.remove(input_id);
    }
    changed(effects);
    Ok(())
}

pub(crate) fn set_route_gain(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    output_id: &OutputId,
    input_id: InputId,
    gain: RouteGain,
) -> Result<(), DomainError> {
    if !next.inputs.iter().any(|i| i.id == input_id) {
        return Err(DomainError::UnknownInput(input_id.as_str().to_owned()));
    }
    let out = output_mut(next, output_id)?;
    if out.mirror_primary {
        return Err(DomainError::OutputMirrorsPrimary(
            output_id.as_str().to_owned(),
        ));
    }
    if !out.sources.contains(&input_id) {
        return Err(DomainError::RouteNotConnected {
            output_id: output_id.as_str().to_owned(),
            input_id: input_id.as_str().to_owned(),
        });
    }
    if gain.is_unity() {
        out.source_gains.remove(&input_id);
    } else {
        out.source_gains.insert(input_id, gain);
    }
    effects.push(Effect::UpdateRouteGains);
    effects.push(Effect::PersistState);
    Ok(())
}

pub(crate) fn set_output_monitor_mode(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    output_id: &OutputId,
    mode: MonitorMode,
) -> Result<(), DomainError> {
    let out = output_mut(next, output_id)?;
    if out.monitor_mode != mode {
        out.monitor_mode = mode;
        changed(effects);
    }
    Ok(())
}

pub(crate) fn clear_output_chain(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    output_id: &OutputId,
) -> Result<(), DomainError> {
    let out = output_mut(next, output_id)?;
    if !out.chain.is_empty() || out.bypassed {
        out.chain.clear();
        out.bypassed = false;
        changed(effects);
    }
    Ok(())
}

pub(crate) fn remove_secondary_output(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    id: &OutputId,
) -> Result<(), DomainError> {
    let idx = next
        .outputs
        .iter()
        .position(|o| &o.id == id)
        .ok_or_else(|| DomainError::UnknownOutput(id.as_str().to_owned()))?;
    if next.outputs.get(idx).is_some_and(|o| o.is_primary) {
        return Err(DomainError::CannotRemovePrimaryOutput);
    }
    next.outputs.remove(idx);
    effects.push(Effect::RebuildAudioGraph);
    effects.push(Effect::PersistState);
    Ok(())
}

/// Full scale is stored as "no entry", so the map only holds apps the user turned down.
/// Moving a muted app's slider unmutes it, like a mixer fader.
/// Per-app levels never rebuild the audio graph: the app pushes them into the driver each tick.
pub(crate) fn set_app_volume(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    app_id: String,
    volume: AppVolume,
) -> Result<(), DomainError> {
    if app_id.trim().is_empty() {
        return Err(DomainError::EmptyIdentifier("app_id"));
    }
    let unmuted = toggle_listed(&mut next.muted_apps, &app_id, false);
    let changed = if volume == AppVolume::FULL {
        next.app_volumes.remove(&app_id).is_some()
    } else {
        next.app_volumes.insert(app_id, volume) != Some(volume)
    };
    if changed || unmuted {
        effects.push(Effect::PersistState);
    }
    Ok(())
}

/// Silences an app without touching its slider, so unmuting restores the same level.
pub(crate) fn set_app_muted(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    app_id: &str,
    muted: bool,
) -> Result<(), DomainError> {
    if app_id.trim().is_empty() {
        return Err(DomainError::EmptyIdentifier("app_id"));
    }
    if toggle_listed(&mut next.muted_apps, app_id, muted) {
        effects.push(Effect::PersistState);
    }
    Ok(())
}

/// Adds or removes `app_id` in `list`; `true` when the list changed.
fn toggle_listed(list: &mut Vec<String>, app_id: &str, present: bool) -> bool {
    let has = list.iter().any(|a| a == app_id);
    if present && !has {
        list.push(app_id.to_owned());
    } else if !present && has {
        list.retain(|a| a != app_id);
    } else {
        return false;
    }
    true
}

pub(crate) fn set_app_favorite(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    app_id: &str,
    favorite: bool,
) -> Result<(), DomainError> {
    if app_id.trim().is_empty() {
        return Err(DomainError::EmptyIdentifier("app_id"));
    }
    if toggle_listed(&mut next.favorite_apps, app_id, favorite) {
        effects.push(Effect::PersistState);
    }
    Ok(())
}
