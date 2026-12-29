//! Presets that follow the output device (D52).
//! Thread: Main thread (pure functions).

use crate::device_preset::REPLACED_PRESET;
use crate::reducer::{Effect, nodes, ops};
use crate::{
    AppState, ChainPreset, DeviceAssignment, DevicePreset, DeviceUid, DomainError, OutputId,
    PresetConfig, PresetData,
};

pub(crate) fn assign(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    device_uid: DeviceUid,
    assignment: Option<DeviceAssignment>,
) -> Result<(), DomainError> {
    match assignment {
        Some(a) => {
            if let DevicePreset::Saved(name) = &a.preset {
                find(next, name)?;
            }
            next.device_presets.insert(device_uid, a);
        }
        None => {
            next.device_presets.remove(&device_uid);
        }
    }
    effects.push(Effect::PersistState);
    Ok(())
}

/// Loads the device's preset, unless this is the device audio was already on, or the one that a
/// preset the user has just loaded asked for. The selected device never changes, so a stand-in
/// output still gives way when the chosen device returns (D44).
pub(crate) fn device_opening(
    next: &mut AppState,
    effects: &mut Vec<Effect>,
    device_uid: &DeviceUid,
) -> Result<(), DomainError> {
    if next.last_device.as_ref() == Some(device_uid) {
        return Ok(());
    }
    effects.push(Effect::PersistState);
    let came_from = next.last_device.replace(device_uid.clone());
    let asked_for = next.awaited_device.take().as_ref() == Some(device_uid);
    let Some(assignment) = next.device_presets.get(device_uid).cloned() else {
        return Ok(());
    };
    // `came_from` is empty only on the first start: the setup already belongs to this device.
    if came_from.is_none() || asked_for {
        return Ok(());
    }
    keep_unsaved_setup(next);
    let primary = OutputId::primary();
    match assignment.preset {
        DevicePreset::Default => nodes::clear_output_chain(next, effects, &primary)?,
        DevicePreset::Saved(name) => match find(next, &name)?.data.clone() {
            PresetData::Full(cfg) => ops::apply_config(next, cfg),
            PresetData::LegacyChain(_) => {
                ops::apply_preset(next, effects, &name, &primary, None, None)?;
            }
        },
    }
    effects.push(Effect::RebuildAudioGraph);
    Ok(())
}

fn find<'a>(state: &'a AppState, name: &str) -> Result<&'a ChainPreset, DomainError> {
    state
        .presets
        .iter()
        .find(|p| p.name == name)
        .ok_or_else(|| DomainError::UnknownPreset(name.to_owned()))
}

/// The user did not ask for this change, so what it replaces is kept unless a preset has it.
fn keep_unsaved_setup(next: &mut AppState) {
    let current = PresetConfig::from_state(next);
    let saved = next.presets.iter().any(|p| {
        p.config().is_some_and(|c| {
            let mut c = c.clone();
            c.selected_device_uid
                .clone_from(&current.selected_device_uid);
            c == current
        })
    });
    if !saved {
        let kept = ChainPreset::from_state(REPLACED_PRESET, next);
        ops::save_preset(next, &mut Vec::new(), kept);
    }
}
