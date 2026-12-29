//! Plug-in slot & preset mutation helpers for `reducer::reduce`.
//! Thread: Main thread (pure functions).

use crate::reducer::{Effect, nodes};
use crate::{
    AppState, ChainOwner, ChainPreset, ConsentState, DevicePreset, DeviceUid, DomainError,
    OutputId, PluginSlot, PluginSlotStatus, PresetConfig, PresetData,
};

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

pub(crate) fn save_preset(next: &mut AppState, effects: &mut Vec<Effect>, preset: ChainPreset) {
    if let Some(existing) = next.presets.iter_mut().find(|p| p.name == preset.name) {
        *existing = preset;
    } else {
        next.presets.push(preset);
    }
    effects.push(Effect::PersistState);
}

pub(crate) fn duplicate_preset(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    source_name: &str,
    new_name: String,
) -> Result<(), DomainError> {
    let src = next
        .presets
        .iter()
        .find(|p| p.name == source_name)
        .ok_or_else(|| DomainError::UnknownPreset(source_name.to_owned()))?
        .clone();
    let copy = ChainPreset {
        name: new_name,
        data: src.data,
    };
    save_preset(next, effects, copy);
    Ok(())
}

fn sanitize_chain(slots: &mut [PluginSlot], blocked_plugin_ids: &[String]) {
    for slot in slots {
        if blocked_plugin_ids.contains(&slot.plugin_id) {
            slot.status = PluginSlotStatus::BlockedBySafeMode;
        }
    }
}

/// Everything a preset holds except its device.
pub(crate) fn apply_config(next: &mut AppState, mut cfg: PresetConfig) {
    for inp in &mut cfg.inputs {
        sanitize_chain(&mut inp.chain, &next.blocked_plugin_ids);
        if inp.chain.is_empty() {
            inp.bypassed = false;
        }
    }
    for out in &mut cfg.outputs {
        sanitize_chain(&mut out.chain, &next.blocked_plugin_ids);
        if out.chain.is_empty() {
            out.bypassed = false;
        }
    }
    next.buffer_frames = cfg.buffer_frames;
    next.global_bypass = cfg.global_bypass;
    next.inputs = cfg.inputs;
    next.outputs = cfg.outputs;
}

pub(crate) fn set_slot_nickname(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    owner: &ChainOwner,
    slot_index: usize,
    nickname: &str,
) -> Result<(), DomainError> {
    if let Some(slot) = chain_mut(next, owner)?.get_mut(slot_index) {
        let name = nickname.trim();
        slot.nickname = (!name.is_empty() && name != slot.display_name).then(|| name.to_owned());
        effects.push(Effect::PersistState);
    }
    Ok(())
}

pub(crate) fn apply_preset(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    preset_name: &str,
    output_id: &OutputId,
    connected_devices: Option<&[DeviceUid]>,
    active_device_uid: Option<&DeviceUid>,
) -> Result<(), DomainError> {
    let data = next
        .presets
        .iter()
        .find(|p| p.name == preset_name)
        .ok_or_else(|| DomainError::UnknownPreset(preset_name.to_owned()))?
        .data
        .clone();

    match data {
        PresetData::LegacyChain(mut slots) => {
            sanitize_chain(&mut slots, &next.blocked_plugin_ids);
            let out = nodes::output_mut(next, output_id)?;
            if slots.is_empty() {
                out.bypassed = false;
            }
            out.chain = slots;
        }
        PresetData::Full(cfg) => {
            let saved_device = cfg.selected_device_uid.clone();
            apply_config(next, cfg);

            // Respect Invariant I5: never select a device before consent is granted.
            // If the saved device is disconnected, keep the current device undisturbed.
            if next.consent == ConsentState::Granted
                && let Some(want_uid) = saved_device
            {
                next.awaited_device =
                    Some(want_uid.clone()).filter(|uid| next.last_device.as_ref() != Some(uid));
                let is_connected = |uid: &DeviceUid| {
                    connected_devices.is_none_or(|devs| devs.iter().any(|d| d == uid))
                };
                if is_connected(&want_uid) && next.selected_device_uid.as_ref() != Some(&want_uid) {
                    let prev_fallback = active_device_uid
                        .filter(|uid| *uid != &want_uid && is_connected(uid))
                        .cloned()
                        .or_else(|| {
                            next.selected_device_uid
                                .as_ref()
                                .filter(|uid| *uid != &want_uid && is_connected(uid))
                                .cloned()
                        })
                        .or_else(|| {
                            next.fallback_device_uid
                                .as_ref()
                                .filter(|uid| *uid != &want_uid)
                                .cloned()
                        });
                    next.fallback_device_uid = prev_fallback;
                    next.selected_device_uid = Some(want_uid);
                }
            }
        }
    }

    effects.push(Effect::RebuildAudioGraph);
    effects.push(Effect::PersistState);
    Ok(())
}

pub(crate) fn delete_preset(next: &mut AppState, effects: &mut Vec<Effect>, name: &str) {
    let before = next.presets.len();
    next.presets.retain(|p| p.name != name);
    if next.presets.len() != before {
        next.device_presets
            .retain(|_, a| !matches!(&a.preset, DevicePreset::Saved(n) if n == name));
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
