//! Typed UI command dispatch for `sz-ffi` bridging `SwiftUI` actions to `sz-model` + `LiveController`.
//! Thread: Main thread only.

use crate::schema::{UiCommand, persist_state};
use std::path::Path;
use sz_coreaudio::controller::LiveController;
use sz_coreaudio::volume::{self, VolumeScalar};
use sz_host::scanner::validate_vst3_bundle_path;
use sz_model::reducer::{Event, reduce};
use sz_model::{
    ChainPreset, DeviceUid, InputId, OutputId, PluginFormat, PluginSlot, PluginSlotStatus,
};
use sz_protocol::{BufferFrames, ChannelPair};

#[allow(clippy::too_many_lines)]
pub(crate) fn apply_ui_command(ctrl: &mut LiveController, cmd: UiCommand) -> Result<(), String> {
    match cmd {
        UiCommand::HandleSleep => {
            ctrl.sync_live_plugin_states();
            persist_state(ctrl.state());
            ctrl.handle_sleep();
            return Ok(());
        }
        UiCommand::HandleWake => {
            ctrl.handle_wake();
            return Ok(());
        }
        UiCommand::PersistLiveState => {
            ctrl.sync_live_plugin_states();
            persist_state(ctrl.state());
            return Ok(());
        }
        UiCommand::SetDeviceVolume { scalar } => {
            let v = VolumeScalar::new(scalar).ok_or("volume must be within 0..=1")?;
            let uid = volume_target_uid(ctrl).ok_or("no output device selected")?;
            volume::set_for_uid(&uid, v)?;
            ctrl.note_volume_written(v);
            return Ok(());
        }
        UiCommand::OpenPluginEditor {
            output_id,
            slot_index,
        } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            return if ctrl.open_plugin_editor(&oid, slot_index) {
                Ok(())
            } else {
                Err("could not open plug-in editor".to_owned())
            };
        }
        _ => {}
    }

    ctrl.sync_live_plugin_states();
    let mut state = ctrl.state().clone();
    let mut claim_override: Option<bool> = None;

    match cmd {
        UiCommand::GrantConsentAndStart {
            device_uid,
            claim_system_output,
        } => {
            let uid = DeviceUid::new(device_uid).map_err(|e| format!("{e:?}"))?;
            (state, _) = reduce(&state, Event::GrantSystemAudioConsent { device_uid: uid })
                .map_err(|e| format!("{e:?}"))?;
            claim_override = Some(claim_system_output);
        }
        UiCommand::SelectDevice { device_uid } => {
            let uid = DeviceUid::new(device_uid).map_err(|e| format!("{e:?}"))?;
            (state, _) = reduce(&state, Event::SelectDevice { device_uid: uid })
                .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::SetBufferFrames { frames } => {
            let bf = BufferFrames::new(frames).map_err(|e| format!("{e:?}"))?;
            (state, _) =
                reduce(&state, Event::SetBufferFrames(bf)).map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::SetGlobalBypass { bypassed } => {
            (state, _) =
                reduce(&state, Event::SetGlobalBypass(bypassed)).map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::SetOutputBypass {
            output_id,
            bypassed,
        } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            (state, _) = reduce(
                &state,
                Event::SetOutputBypass {
                    output_id: oid,
                    bypassed,
                },
            )
            .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::SetSecondaryOutput {
            enabled,
            left_channel,
            name,
        } => {
            let sec_id = OutputId::new("secondary").map_err(|e| format!("{e:?}"))?;
            if state.outputs.iter().any(|o| o.id == sec_id) {
                (state, _) = reduce(&state, Event::RemoveSecondaryOutput { id: sec_id.clone() })
                    .map_err(|e| format!("{e:?}"))?;
            }
            if enabled {
                let channels = ChannelPair::new(left_channel).map_err(|e| format!("{e:?}"))?;
                (state, _) = reduce(
                    &state,
                    Event::AddSecondaryOutput {
                        id: sec_id,
                        name,
                        channels,
                        sources: vec![InputId::system()],
                    },
                )
                .map_err(|e| format!("{e:?}"))?;
            }
        }
        UiCommand::AddSecondaryOutput {
            id,
            left_channel,
            name,
        } => {
            let oid = OutputId::new(id).map_err(|e| format!("{e:?}"))?;
            let channels = ChannelPair::new(left_channel).map_err(|e| format!("{e:?}"))?;
            (state, _) = reduce(
                &state,
                Event::AddSecondaryOutput {
                    id: oid,
                    name,
                    channels,
                    sources: vec![InputId::system()],
                },
            )
            .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::RemoveSecondaryOutput { id } => {
            let oid = OutputId::new(id).map_err(|e| format!("{e:?}"))?;
            (state, _) = reduce(&state, Event::RemoveSecondaryOutput { id: oid })
                .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::SetOutputChannels {
            output_id,
            left_channel,
        } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            let channels = ChannelPair::new(left_channel).map_err(|e| format!("{e:?}"))?;
            (state, _) = reduce(
                &state,
                Event::SetOutputChannels {
                    output_id: oid,
                    channels,
                },
            )
            .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::SetOutputSource {
            output_id,
            input_id,
            enabled,
        } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            let iid = InputId::new(input_id).map_err(|e| format!("{e:?}"))?;
            (state, _) = reduce(
                &state,
                Event::SetOutputSource {
                    output_id: oid,
                    input_id: iid,
                    enabled,
                },
            )
            .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::SetHardwareInput {
            enabled,
            left_channel,
            name,
        } => {
            let hw_id = InputId::new("hw-in-1").map_err(|e| format!("{e:?}"))?;
            if state.inputs.iter().any(|i| i.id == hw_id) {
                (state, _) = reduce(&state, Event::RemoveInput { id: hw_id.clone() })
                    .map_err(|e| format!("{e:?}"))?;
            }
            if enabled {
                let channels = ChannelPair::new(left_channel).map_err(|e| format!("{e:?}"))?;
                (state, _) = reduce(
                    &state,
                    Event::AddHardwareInput {
                        id: hw_id.clone(),
                        name,
                        channels,
                    },
                )
                .map_err(|e| format!("{e:?}"))?;
                if let Some(primary_id) = state.outputs.first().map(|o| o.id.clone()) {
                    (state, _) = reduce(
                        &state,
                        Event::SetOutputSource {
                            output_id: primary_id,
                            input_id: hw_id,
                            enabled: true,
                        },
                    )
                    .map_err(|e| format!("{e:?}"))?;
                }
            }
        }
        UiCommand::AddPluginSlot {
            output_id,
            plugin_id,
            display_name,
            format,
            bundle_path,
        } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            let validated_bundle = match format {
                PluginFormat::Vst3 => {
                    let raw = bundle_path
                        .as_deref()
                        .ok_or_else(|| "VST3 plug-in requires a bundle_path".to_owned())?;
                    let canonical = validate_vst3_bundle_path(Path::new(raw))?;
                    Some(canonical.to_string_lossy().into_owned())
                }
                PluginFormat::AudioUnit => None,
            };
            (state, _) = reduce(
                &state,
                Event::AddPluginSlot {
                    output_id: oid,
                    slot: PluginSlot {
                        plugin_id,
                        display_name,
                        format,
                        status: PluginSlotStatus::Healthy,
                        bundle_path: validated_bundle,
                        state_b64: None,
                    },
                },
            )
            .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::RemovePluginSlot {
            output_id,
            slot_index,
        } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            (state, _) = reduce(
                &state,
                Event::RemovePluginSlot {
                    output_id: oid,
                    slot_index,
                },
            )
            .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::TogglePluginSlotBypass {
            output_id,
            slot_index,
        } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            (state, _) = reduce(
                &state,
                Event::TogglePluginSlotBypass {
                    output_id: oid,
                    slot_index,
                },
            )
            .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::MovePluginSlot {
            output_id,
            from_index,
            to_index,
        } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            (state, _) = reduce(
                &state,
                Event::MovePluginSlot {
                    output_id: oid,
                    from_index,
                    to_index,
                },
            )
            .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::SaveChainPreset { name, output_id } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            let slots = ctrl
                .capture_output_chain_states(&oid)
                .ok_or_else(|| "unknown output".to_owned())?;
            (state, _) = reduce(&state, Event::SavePreset(ChainPreset { name, slots }))
                .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::DuplicateChainPreset {
            source_name,
            new_name,
        } => {
            (state, _) = reduce(
                &state,
                Event::DuplicatePreset {
                    source_name,
                    new_name,
                },
            )
            .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::ApplyChainPreset { name, output_id } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            (state, _) = reduce(
                &state,
                Event::ApplyPresetToOutput {
                    preset_name: name,
                    output_id: oid,
                },
            )
            .map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::DeleteChainPreset { name } => {
            (state, _) =
                reduce(&state, Event::DeletePreset { name }).map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::UnblockPlugin { plugin_id } => {
            (state, _) =
                reduce(&state, Event::UnblockPlugin { plugin_id }).map_err(|e| format!("{e:?}"))?;
        }
        UiCommand::OpenPluginEditor { .. }
        | UiCommand::SetDeviceVolume { .. }
        | UiCommand::HandleSleep
        | UiCommand::HandleWake
        | UiCommand::PersistLiveState => return Ok(()),
    }

    state.validate().map_err(|e| format!("{e:?}"))?;
    ctrl.set_state(state, claim_override)
        .map_err(|e| format!("{e:?}"))?;
    persist_state(ctrl.state());
    Ok(())
}

/// The device whose volume the UI shows: the running one, else the selection.
pub(crate) fn volume_target_uid(ctrl: &LiveController) -> Option<String> {
    ctrl.active_device_uid()
        .or(ctrl.state().selected_device_uid.as_ref())
        .map(|u| u.as_str().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sz_model::AppState;

    fn volume(scalar: f32) -> Result<(), String> {
        let tmp = std::env::temp_dir().join(format!("sound-zero-cmd-test-{}", std::process::id()));
        let mut ctrl = LiveController::new_with_data_dir(AppState::initial(), false, tmp);
        apply_ui_command(&mut ctrl, UiCommand::SetDeviceVolume { scalar })
    }

    #[test]
    fn set_device_volume_rejects_out_of_range_and_nan() {
        for bad in [1.5, -0.1, f32::NAN, f32::INFINITY] {
            assert_eq!(
                volume(bad),
                Err("volume must be within 0..=1".to_owned()),
                "{bad}"
            );
        }
    }

    #[test]
    fn set_device_volume_without_a_device_is_an_error() {
        assert_eq!(volume(0.5), Err("no output device selected".to_owned()));
    }
}
