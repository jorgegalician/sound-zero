//! Plug-in slot & preset mutation helpers for `reducer::reduce`.
//! Thread: Main thread (pure functions).

use crate::reducer::Effect;
use crate::{AppState, ChainOwner, DomainError, PluginSlot, PluginSlotStatus};

/// The plug-in chain of an input or output, or an error naming the missing node.
pub(crate) fn chain_mut<'a>(
    next: &'a mut AppState,
    owner: &ChainOwner,
) -> Result<&'a mut Vec<PluginSlot>, DomainError> {
    match owner {
        ChainOwner::Output(id) => next
            .outputs
            .iter_mut()
            .find(|o| &o.id == id)
            .map(|o| &mut o.chain)
            .ok_or_else(|| DomainError::UnknownOutput(id.as_str().to_owned())),
        ChainOwner::Input(id) => next
            .inputs
            .iter_mut()
            .find(|i| &i.id == id)
            .map(|i| &mut i.chain)
            .ok_or_else(|| DomainError::UnknownInput(id.as_str().to_owned())),
    }
}

pub(crate) fn add_plugin_slot(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    owner: &ChainOwner,
    slot: PluginSlot,
) -> Result<(), DomainError> {
    if next.blocked_plugin_ids.contains(&slot.plugin_id) {
        return Err(DomainError::PluginBlockedBySafeMode(slot.plugin_id));
    }
    let chain = chain_mut(next, owner)?;
    chain.push(slot);
    effects.push(Effect::RebuildAudioGraph);
    effects.push(Effect::PersistState);
    Ok(())
}

pub(crate) fn remove_plugin_slot(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    owner: &ChainOwner,
    slot_index: usize,
) -> Result<(), DomainError> {
    let became_empty = {
        let chain = chain_mut(next, owner)?;
        if slot_index < chain.len() {
            chain.remove(slot_index);
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
            chain.is_empty()
        } else {
            false
        }
    };
    if became_empty {
        match owner {
            ChainOwner::Output(id) => {
                if let Some(o) = next.outputs.iter_mut().find(|o| &o.id == id) {
                    o.bypassed = false;
                }
            }
            ChainOwner::Input(id) => {
                if let Some(i) = next.inputs.iter_mut().find(|i| &i.id == id) {
                    i.bypassed = false;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn toggle_plugin_slot_bypass(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    owner: &ChainOwner,
    slot_index: usize,
) -> Result<(), DomainError> {
    let chain = chain_mut(next, owner)?;
    if let Some(slot) = chain.get_mut(slot_index) {
        slot.status = match slot.status {
            PluginSlotStatus::Healthy => PluginSlotStatus::Bypassed,
            PluginSlotStatus::Bypassed => PluginSlotStatus::Healthy,
            other => other,
        };
        effects.push(Effect::RebuildAudioGraph);
        effects.push(Effect::PersistState);
    }
    Ok(())
}

pub(crate) fn move_plugin_slot(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    owner: &ChainOwner,
    from_index: usize,
    to_index: usize,
) -> Result<(), DomainError> {
    let chain = chain_mut(next, owner)?;
    if from_index < chain.len() && to_index < chain.len() && from_index != to_index {
        let item = chain.remove(from_index);
        chain.insert(to_index, item);
        effects.push(Effect::RebuildAudioGraph);
        effects.push(Effect::PersistState);
    }
    Ok(())
}

pub(crate) fn delete_preset(next: &mut AppState, effects: &mut Vec<Effect>, name: &str) {
    let before = next.presets.len();
    next.presets.retain(|p| p.name != name);
    if next.presets.len() != before {
        effects.push(Effect::PersistState);
    }
}

pub(crate) fn record_plugin_crash(next: &mut AppState, effects: &mut Vec<Effect>, plugin_id: &str) {
    if !next.blocked_plugin_ids.iter().any(|id| id == plugin_id) {
        next.blocked_plugin_ids.push(plugin_id.to_owned());
    }
    for (_, chain) in next.chains_mut() {
        for slot in chain {
            if slot.plugin_id == plugin_id {
                slot.status = PluginSlotStatus::BlockedBySafeMode;
            }
        }
    }
    effects.push(Effect::RebuildAudioGraph);
    effects.push(Effect::PersistState);
}

pub(crate) fn unblock_plugin(next: &mut AppState, effects: &mut Vec<Effect>, plugin_id: &str) {
    next.blocked_plugin_ids.retain(|id| id != plugin_id);
    for (_, chain) in next.chains_mut() {
        for slot in chain {
            if slot.plugin_id == plugin_id && slot.status == PluginSlotStatus::BlockedBySafeMode {
                slot.status = PluginSlotStatus::Healthy;
            }
        }
    }
    effects.push(Effect::RebuildAudioGraph);
    effects.push(Effect::PersistState);
}
