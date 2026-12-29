//! Deterministic state reducer: `(AppState, Event) -> Result<(AppState, Vec<Effect>), DomainError>`.
//! Thread: Main thread (pure function).

mod device_ops;
mod event;
mod input_ops;
#[cfg(test)]
mod mic_tests;
mod nodes;
mod ops;

pub use event::{Effect, Event};

use crate::{AppState, ConsentState, DomainError};

/// The returned state always passes `AppState::validate()`.
#[allow(clippy::too_many_lines)]
pub fn reduce(state: &AppState, event: Event) -> Result<(AppState, Vec<Effect>), DomainError> {
    let mut next = state.clone();
    let mut effects = Vec::new();

    match event {
        Event::GrantSystemAudioConsent { device_uid } => {
            next.consent = ConsentState::Granted;
            next.selected_device_uid = Some(device_uid);
            effects.push(Effect::ClaimSystemOutput);
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SelectDevice { device_uid } => {
            if next.consent != ConsentState::Granted {
                return Err(DomainError::ConsentRequired);
            }
            if next.selected_device_uid.as_ref() == Some(&device_uid) {
                effects.push(Effect::RetrySelectedDevice);
            } else {
                next.fallback_device_uid = next.selected_device_uid.take();
                next.selected_device_uid = Some(device_uid);
                next.awaited_device = None;
                effects.push(Effect::RebuildAudioGraph);
                effects.push(Effect::PersistState);
            }
        }
        Event::SetSampleRate(sr) => {
            next.sample_rate = sr;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SetBufferFrames(bf) => {
            next.buffer_frames = bf;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SetGlobalBypass(bypassed) => {
            next.global_bypass = bypassed;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SetOutputBypass {
            output_id,
            bypassed,
        } => {
            nodes::output_mut(&mut next, &output_id)?.bypassed = bypassed;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::AddHardwareInput {
            id,
            name,
            device,
            channels,
        } => input_ops::add_hardware_input(&mut next, &mut effects, id, name, device, channels)?,
        Event::RemoveInput { id } => nodes::remove_input(&mut next, &mut effects, &id)?,
        Event::SetInputChannels { input_id, channels } => {
            input_ops::set_input_channels(&mut next, &mut effects, &input_id, channels)?;
        }
        Event::SetInputDevice {
            input_id,
            name,
            device,
            channels,
        } => {
            input_ops::set_input_device(&mut next, &mut effects, &input_id, device, channels)?;
            nodes::input_mut(&mut next, &input_id)?.name = name;
        }
        Event::SetInputBypass { input_id, bypassed } => {
            nodes::input_mut(&mut next, &input_id)?.bypassed = bypassed;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::AddSecondaryOutput {
            id,
            name,
            channels,
            sources,
            mirror_primary,
        } => nodes::add_secondary_output(
            &mut next,
            &mut effects,
            nodes::NewOutput {
                id,
                name,
                channels,
                sources,
                mirror_primary,
            },
        )?,
        Event::SetOutputMirror {
            output_id,
            mirror_primary,
        } => {
            nodes::output_mut(&mut next, &output_id)?.mirror_primary = mirror_primary;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::RemoveSecondaryOutput { id } => {
            nodes::remove_secondary_output(&mut next, &mut effects, &id)?;
        }
        Event::SetOutputChannels {
            output_id,
            channels,
        } => {
            if !next.outputs.iter().any(|o| o.id == output_id) {
                return Err(DomainError::UnknownOutput(output_id.as_str().to_owned()));
            }
            for other in &next.outputs {
                if other.id != output_id && other.channels.overlaps(channels) {
                    return Err(DomainError::OverlappingOutputChannels {
                        first: other.channels,
                        second: channels,
                    });
                }
            }
            if let Some(out) = next.outputs.iter_mut().find(|o| o.id == output_id) {
                out.channels = channels;
            }
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SetOutputSource {
            output_id,
            input_id,
            enabled,
        } => nodes::set_output_source(&mut next, &mut effects, &output_id, &input_id, enabled)?,
        Event::SetRouteGain {
            output_id,
            input_id,
            gain,
        } => nodes::set_route_gain(&mut next, &mut effects, &output_id, input_id, gain)?,
        Event::SetOutputMonitorMode { output_id, mode } => {
            nodes::set_output_monitor_mode(&mut next, &mut effects, &output_id, mode)?;
        }
        Event::ClearOutputChain { output_id } => {
            nodes::clear_output_chain(&mut next, &mut effects, &output_id)?;
        }
        Event::SavePreset(preset) => {
            ops::save_preset(&mut next, &mut effects, preset);
        }
        Event::DuplicatePreset {
            source_name,
            new_name,
        } => {
            ops::duplicate_preset(&mut next, &mut effects, &source_name, new_name)?;
        }
        Event::ApplyPreset {
            preset_name,
            output_id,
            connected_devices,
            active_device_uid,
        } => {
            ops::apply_preset(
                &mut next,
                &mut effects,
                &preset_name,
                &output_id,
                connected_devices.as_deref(),
                active_device_uid.as_ref(),
            )?;
        }
        Event::RecordPluginCrash { plugin_id } => {
            ops::record_plugin_crash(&mut next, &mut effects, &plugin_id);
        }
        Event::UnblockPlugin { plugin_id } => {
            ops::unblock_plugin(&mut next, &mut effects, &plugin_id);
        }
        Event::RecordLearnedSafetyOffset {
            device_uid,
            safety_frames,
        } => {
            let clamped = sz_protocol::SafetyOffsetFrames::clamp(safety_frames).frames();
            let prev = next
                .learned_safety_offsets
                .insert(device_uid.as_str().to_owned(), clamped);
            if prev != Some(clamped) {
                effects.push(Effect::PersistState);
            }
        }
        Event::WorldDeviceDisconnected { device_uid } => {
            if next.selected_device_uid.as_ref() == Some(&device_uid) {
                if let Some(fb) = next.fallback_device_uid.clone() {
                    next.selected_device_uid = Some(fb.clone());
                    effects.push(Effect::FallbackToDevice(fb));
                } else {
                    next.selected_device_uid = None;
                }
                effects.push(Effect::RebuildAudioGraph);
            }
        }
        Event::WorldCoreAudioRestarted => {
            effects.push(Effect::ReconnectDriver);
            effects.push(Effect::RebuildAudioGraph);
        }
        Event::AddPluginSlot { owner, slot } => {
            ops::add_plugin_slot(&mut next, &mut effects, &owner, slot)?;
        }
        Event::RemovePluginSlot { owner, slot_index } => {
            ops::remove_plugin_slot(&mut next, &mut effects, &owner, slot_index)?;
        }
        Event::TogglePluginSlotBypass { owner, slot_index } => {
            ops::toggle_plugin_slot_bypass(&mut next, &mut effects, &owner, slot_index)?;
        }
        Event::MovePluginSlot {
            owner,
            from_index,
            to_index,
        } => ops::move_plugin_slot(&mut next, &mut effects, &owner, from_index, to_index)?,
        Event::DeletePreset { name } => ops::delete_preset(&mut next, &mut effects, &name),
        Event::SetAppVolume { app_id, volume } => {
            nodes::set_app_volume(&mut next, &mut effects, app_id, volume)?;
        }
        Event::SetAppFavorite { app_id, favorite } => {
            nodes::set_app_favorite(&mut next, &mut effects, &app_id, favorite)?;
        }
        Event::SetAppMuted { app_id, muted } => {
            nodes::set_app_muted(&mut next, &mut effects, &app_id, muted)?;
        }
        Event::SetInputArmed { input_id, armed } => {
            input_ops::set_input_armed(&mut next, &mut effects, &input_id, armed)?;
        }
        Event::SetInputSendChannels { input_id, channels } => {
            input_ops::set_input_send_channels(&mut next, &mut effects, &input_id, channels)?;
        }
        Event::SetInputSendGain { input_id, gain } => {
            input_ops::set_input_send_gain(&mut next, &mut effects, &input_id, gain)?;
        }
        Event::SetInputMonitorMode { input_id, mode } => {
            nodes::input_mut(&mut next, &input_id)?.monitor_mode = mode;
            effects.push(Effect::RebuildAudioGraph);
            effects.push(Effect::PersistState);
        }
        Event::SetSlotNickname {
            owner,
            slot_index,
            nickname,
        } => ops::set_slot_nickname(&mut next, &mut effects, &owner, slot_index, &nickname)?,
        Event::SetPluginFavorite {
            plugin_id,
            favorite,
        } => {
            if nodes::toggle_listed(&mut next.favorite_plugins, &plugin_id, favorite) {
                effects.push(Effect::PersistState);
            }
        }
        Event::SetKeepHeadphonesHq(keep) => {
            next.keep_headphones_hq = keep;
            effects.push(Effect::PersistState);
        }
        Event::SetDevicePreset {
            device_uid,
            assignment,
        } => device_ops::assign(&mut next, &mut effects, device_uid, assignment)?,
        Event::WorldDeviceOpening { device_uid } => {
            device_ops::device_opening(&mut next, &mut effects, &device_uid)?;
        }
    }

    next.validate()?;
    Ok((next, effects))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod device_tests;

#[cfg(test)]
mod input_tests;

#[cfg(test)]
mod mix_tests;
