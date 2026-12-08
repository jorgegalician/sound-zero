//! Typed UI command dispatch for `sz-ffi` bridging `SwiftUI` actions to `sz-model` + `LiveController`.
//! Thread: Main thread only.

use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use sz_coreaudio::controller::LiveController;
use sz_coreaudio::plugin_pool::app_support_dir;
use sz_model::reducer::{Event, reduce};
use sz_model::storage::{deserialize_and_migrate, serialize_state};
use sz_model::{
    AppState, ChainPreset, DeviceUid, InputId, OutputId, PluginFormat, PluginSlot, PluginSlotStatus,
};
use sz_protocol::{BufferFrames, ChannelPair};

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd")]
pub(crate) enum UiCommand {
    GrantConsentAndStart {
        device_uid: String,
        claim_system_output: bool,
    },
    SelectDevice {
        device_uid: String,
    },
    SetBufferFrames {
        frames: u32,
    },
    SetGlobalBypass {
        bypassed: bool,
    },
    SetOutputBypass {
        output_id: String,
        bypassed: bool,
    },
    SetSecondaryOutput {
        enabled: bool,
        left_channel: u16,
        name: String,
    },
    SetHardwareInput {
        enabled: bool,
        left_channel: u16,
        name: String,
    },
    AddPluginSlot {
        output_id: String,
        plugin_id: String,
        display_name: String,
        format: PluginFormat,
        bundle_path: Option<String>,
    },
    RemovePluginSlot {
        output_id: String,
        slot_index: usize,
    },
    TogglePluginSlotBypass {
        output_id: String,
        slot_index: usize,
    },
    MovePluginSlot {
        output_id: String,
        from_index: usize,
        to_index: usize,
    },
    OpenPluginEditor {
        output_id: String,
        slot_index: usize,
    },
    SaveChainPreset {
        name: String,
        output_id: String,
    },
    ApplyChainPreset {
        name: String,
        output_id: String,
    },
    DeleteChainPreset {
        name: String,
    },
}

pub(crate) fn state_file_path() -> PathBuf {
    app_support_dir().join("state.json")
}

pub(crate) fn load_persisted_state() -> AppState {
    let path = state_file_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return AppState::initial();
    };
    deserialize_and_migrate(&raw).unwrap_or_else(|_| AppState::initial())
}

pub(crate) fn persist_state(state: &AppState) {
    let dir = app_support_dir();
    let _ = fs::create_dir_all(&dir);
    let Ok(json) = serialize_state(state) else {
        return;
    };
    let tmp = dir.join("state.json.tmp");
    let dst = state_file_path();
    if fs::write(&tmp, json).is_ok() {
        let _ = fs::rename(&tmp, &dst);
    }
}

#[allow(clippy::too_many_lines)]
pub(crate) fn apply_ui_command(ctrl: &mut LiveController, cmd: UiCommand) -> Result<(), String> {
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
                if let Some(primary) = state.outputs.first_mut()
                    && !primary.sources.contains(&hw_id)
                {
                    primary.sources.push(hw_id);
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
            let out = state
                .outputs
                .iter_mut()
                .find(|o| o.id == oid)
                .ok_or_else(|| "unknown output".to_owned())?;
            out.chain.push(PluginSlot {
                plugin_id,
                display_name,
                format,
                status: PluginSlotStatus::Healthy,
                bundle_path,
                state_b64: None,
            });
        }
        UiCommand::RemovePluginSlot {
            output_id,
            slot_index,
        } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            let out = state
                .outputs
                .iter_mut()
                .find(|o| o.id == oid)
                .ok_or_else(|| "unknown output".to_owned())?;
            if slot_index < out.chain.len() {
                out.chain.remove(slot_index);
            }
        }
        UiCommand::TogglePluginSlotBypass {
            output_id,
            slot_index,
        } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            let out = state
                .outputs
                .iter_mut()
                .find(|o| o.id == oid)
                .ok_or_else(|| "unknown output".to_owned())?;
            if let Some(slot) = out.chain.get_mut(slot_index) {
                slot.status = match slot.status {
                    PluginSlotStatus::Healthy => PluginSlotStatus::Bypassed,
                    PluginSlotStatus::Bypassed => PluginSlotStatus::Healthy,
                    other => other,
                };
            }
        }
        UiCommand::MovePluginSlot {
            output_id,
            from_index,
            to_index,
        } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            let out = state
                .outputs
                .iter_mut()
                .find(|o| o.id == oid)
                .ok_or_else(|| "unknown output".to_owned())?;
            if from_index < out.chain.len() && to_index < out.chain.len() {
                let item = out.chain.remove(from_index);
                out.chain.insert(to_index, item);
            }
        }
        UiCommand::OpenPluginEditor {
            output_id,
            slot_index,
        } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            if ctrl.open_plugin_editor(&oid, slot_index) {
                return Ok(());
            }
            return Err("could not open plug-in editor".to_owned());
        }
        UiCommand::SaveChainPreset { name, output_id } => {
            let oid = OutputId::new(output_id).map_err(|e| format!("{e:?}"))?;
            let slots = ctrl
                .capture_output_chain_states(&oid)
                .ok_or_else(|| "unknown output".to_owned())?;
            (state, _) = reduce(&state, Event::SavePreset(ChainPreset { name, slots }))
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
            state.presets.retain(|p| p.name != name);
        }
    }

    state.validate().map_err(|e| format!("{e:?}"))?;
    persist_state(&state);
    ctrl.set_state(state, claim_override)
        .map_err(|e| format!("{e:?}"))
}
