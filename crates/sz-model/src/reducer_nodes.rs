//! Input and output node mutation helpers for `reducer::reduce`.
//! Thread: Main thread (pure functions).

use crate::reducer::Effect;
use crate::{
    AppState, AppVolume, DomainError, InputId, InputKind, InputNode, OutputId, OutputNode,
};
use sz_protocol::ChannelPair;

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
        chain: Vec::new(),
        mirror_primary: new.mirror_primary,
    });
    changed(effects);
    Ok(())
}

/// Full scale is stored as "no entry", so the map only holds apps the user turned down.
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
    let changed = if volume == AppVolume::FULL {
        next.app_volumes.remove(&app_id).is_some()
    } else {
        next.app_volumes.insert(app_id, volume) != Some(volume)
    };
    if changed {
        effects.push(Effect::PersistState);
    }
    Ok(())
}

pub(crate) fn set_app_favorite(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    app_id: String,
    favorite: bool,
) -> Result<(), DomainError> {
    if app_id.trim().is_empty() {
        return Err(DomainError::EmptyIdentifier("app_id"));
    }
    let present = next.favorite_apps.contains(&app_id);
    if favorite && !present {
        next.favorite_apps.push(app_id);
    } else if !favorite && present {
        next.favorite_apps.retain(|a| a != &app_id);
    } else {
        return Ok(());
    }
    effects.push(Effect::PersistState);
    Ok(())
}
