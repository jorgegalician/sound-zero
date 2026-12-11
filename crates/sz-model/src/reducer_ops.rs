//! Plug-in slot & preset mutation helpers for `reducer::reduce`.
//! Thread: Main thread (pure functions).

use crate::reducer::Effect;
use crate::{AppState, DomainError, OutputId, PluginSlot, PluginSlotStatus};

pub(crate) fn add_plugin_slot(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    output_id: &OutputId,
    slot: PluginSlot,
) -> Result<(), DomainError> {
    if next.blocked_plugin_ids.contains(&slot.plugin_id) {
        return Err(DomainError::PluginBlockedBySafeMode(slot.plugin_id));
    }
    let out = next
        .outputs
        .iter_mut()
        .find(|o| &o.id == output_id)
        .ok_or_else(|| DomainError::UnknownOutput(output_id.as_str().to_owned()))?;
    out.chain.push(slot);
    effects.push(Effect::RebuildAudioGraph);
    effects.push(Effect::PersistState);
    Ok(())
}

pub(crate) fn remove_plugin_slot(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    output_id: &OutputId,
    slot_index: usize,
) -> Result<(), DomainError> {
    let out = next
        .outputs
        .iter_mut()
        .find(|o| &o.id == output_id)
        .ok_or_else(|| DomainError::UnknownOutput(output_id.as_str().to_owned()))?;
    if slot_index < out.chain.len() {
        out.chain.remove(slot_index);
        effects.push(Effect::RebuildAudioGraph);
        effects.push(Effect::PersistState);
    }
    Ok(())
}

pub(crate) fn toggle_plugin_slot_bypass(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    output_id: &OutputId,
    slot_index: usize,
) -> Result<(), DomainError> {
    let out = next
        .outputs
        .iter_mut()
        .find(|o| &o.id == output_id)
        .ok_or_else(|| DomainError::UnknownOutput(output_id.as_str().to_owned()))?;
    if let Some(slot) = out.chain.get_mut(slot_index) {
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
    output_id: &OutputId,
    from_index: usize,
    to_index: usize,
) -> Result<(), DomainError> {
    let out = next
        .outputs
        .iter_mut()
        .find(|o| &o.id == output_id)
        .ok_or_else(|| DomainError::UnknownOutput(output_id.as_str().to_owned()))?;
    if from_index < out.chain.len() && to_index < out.chain.len() && from_index != to_index {
        let item = out.chain.remove(from_index);
        out.chain.insert(to_index, item);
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
    for chain in next
        .inputs
        .iter_mut()
        .map(|i| &mut i.chain)
        .chain(next.outputs.iter_mut().map(|o| &mut o.chain))
    {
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
    for chain in next
        .inputs
        .iter_mut()
        .map(|i| &mut i.chain)
        .chain(next.outputs.iter_mut().map(|o| &mut o.chain))
    {
        for slot in chain {
            if slot.plugin_id == plugin_id && slot.status == PluginSlotStatus::BlockedBySafeMode {
                slot.status = PluginSlotStatus::Healthy;
            }
        }
    }
    effects.push(Effect::RebuildAudioGraph);
    effects.push(Effect::PersistState);
}
