//! Maps a state-changing `UiCommand` to the domain events it stands for.
//! Thread: Main thread only.

use crate::schema::UiCommand;
use std::path::Path;
use sz_coreaudio::controller::LiveController;
use sz_host::scanner::validate_vst3_bundle_path;
use sz_model::reducer::Event;
use sz_model::{
    AppState, AppVolume, ChainPreset, DeviceUid, InputId, OutputId, PluginFormat, PluginSlot,
    PluginSlotStatus,
};
use sz_protocol::{BufferFrames, ChannelPair};

fn err(e: impl core::fmt::Debug) -> String {
    format!("{e:?}")
}

fn pair(left_channel: u16) -> Result<ChannelPair, String> {
    ChannelPair::new(left_channel).map_err(err)
}

fn output(id: String) -> Result<OutputId, String> {
    OutputId::new(id).map_err(err)
}

fn input(id: String) -> Result<InputId, String> {
    InputId::new(id).map_err(err)
}

/// The events for `cmd`, applied in order. `None` for commands that are not state changes.
#[allow(clippy::too_many_lines)]
pub(crate) fn events_for(
    ctrl: &LiveController,
    state: &AppState,
    cmd: UiCommand,
) -> Result<Option<Vec<Event>>, String> {
    let one = |e: Event| Ok(Some(vec![e]));
    match cmd {
        UiCommand::GrantConsentAndStart { device_uid, .. } => one(Event::GrantSystemAudioConsent {
            device_uid: DeviceUid::new(device_uid).map_err(err)?,
        }),
        UiCommand::SelectDevice { device_uid } => one(Event::SelectDevice {
            device_uid: DeviceUid::new(device_uid).map_err(err)?,
        }),
        UiCommand::SetBufferFrames { frames } => one(Event::SetBufferFrames(
            BufferFrames::new(frames).map_err(err)?,
        )),
        UiCommand::SetGlobalBypass { bypassed } => one(Event::SetGlobalBypass(bypassed)),
        UiCommand::SetOutputBypass {
            output_id,
            bypassed,
        } => one(Event::SetOutputBypass {
            output_id: output(output_id)?,
            bypassed,
        }),
        UiCommand::AddSecondaryOutput {
            id,
            left_channel,
            name,
            mirror_primary,
        } => one(Event::AddSecondaryOutput {
            id: output(id)?,
            name,
            channels: pair(left_channel)?,
            sources: vec![InputId::system()],
            mirror_primary,
        }),
        UiCommand::RemoveSecondaryOutput { id } => {
            one(Event::RemoveSecondaryOutput { id: output(id)? })
        }
        UiCommand::SetOutputChannels {
            output_id,
            left_channel,
        } => one(Event::SetOutputChannels {
            output_id: output(output_id)?,
            channels: pair(left_channel)?,
        }),
        UiCommand::SetOutputSource {
            output_id,
            input_id,
            enabled,
        } => one(Event::SetOutputSource {
            output_id: output(output_id)?,
            input_id: input(input_id)?,
            enabled,
        }),
        UiCommand::SetOutputMirror {
            output_id,
            mirror_primary,
        } => one(Event::SetOutputMirror {
            output_id: output(output_id)?,
            mirror_primary,
        }),
        UiCommand::AddHardwareInput {
            id,
            left_channel,
            name,
        } => {
            let id = input(id)?;
            let mut events = vec![Event::AddHardwareInput {
                id: id.clone(),
                name,
                channels: pair(left_channel)?,
            }];
            if let Some(primary) = state.outputs.iter().find(|o| o.is_primary) {
                events.push(Event::SetOutputSource {
                    output_id: primary.id.clone(),
                    input_id: id,
                    enabled: true,
                });
            }
            Ok(Some(events))
        }
        UiCommand::RemoveInput { id } => one(Event::RemoveInput { id: input(id)? }),
        UiCommand::SetInputChannels {
            input_id,
            left_channel,
        } => one(Event::SetInputChannels {
            input_id: input(input_id)?,
            channels: pair(left_channel)?,
        }),
        UiCommand::SetInputBypass { input_id, bypassed } => one(Event::SetInputBypass {
            input_id: input(input_id)?,
            bypassed,
        }),
        UiCommand::AddPluginSlot {
            chain,
            plugin_id,
            display_name,
            format,
            bundle_path,
        } => {
            let bundle_path = match format {
                PluginFormat::Vst3 => {
                    let raw = bundle_path
                        .as_deref()
                        .ok_or_else(|| "VST3 plug-in requires a bundle_path".to_owned())?;
                    let canonical = validate_vst3_bundle_path(Path::new(raw))?;
                    Some(canonical.to_string_lossy().into_owned())
                }
                PluginFormat::AudioUnit => None,
            };
            one(Event::AddPluginSlot {
                owner: chain,
                slot: PluginSlot {
                    plugin_id,
                    display_name,
                    format,
                    status: PluginSlotStatus::Healthy,
                    bundle_path,
                    state_b64: None,
                },
            })
        }
        UiCommand::RemovePluginSlot { chain, slot_index } => one(Event::RemovePluginSlot {
            owner: chain,
            slot_index,
        }),
        UiCommand::TogglePluginSlotBypass { chain, slot_index } => {
            one(Event::TogglePluginSlotBypass {
                owner: chain,
                slot_index,
            })
        }
        UiCommand::MovePluginSlot {
            chain,
            from_index,
            to_index,
        } => one(Event::MovePluginSlot {
            owner: chain,
            from_index,
            to_index,
        }),
        UiCommand::SaveChainPreset { name, output_id } => {
            let owner = sz_model::ChainOwner::Output(output(output_id)?);
            let slots = ctrl
                .capture_chain_states(&owner)
                .ok_or_else(|| "unknown output".to_owned())?;
            one(Event::SavePreset(ChainPreset { name, slots }))
        }
        UiCommand::DuplicateChainPreset {
            source_name,
            new_name,
        } => one(Event::DuplicatePreset {
            source_name,
            new_name,
        }),
        UiCommand::ApplyChainPreset { name, output_id } => one(Event::ApplyPresetToOutput {
            preset_name: name,
            output_id: output(output_id)?,
        }),
        UiCommand::DeleteChainPreset { name } => one(Event::DeletePreset { name }),
        UiCommand::UnblockPlugin { plugin_id } => one(Event::UnblockPlugin { plugin_id }),
        UiCommand::SetAppVolume { app_id, volume } => one(Event::SetAppVolume {
            app_id,
            volume: AppVolume::from_scalar(volume).ok_or("app volume must be within 0..=1")?,
        }),
        UiCommand::SetAppFavorite { app_id, favorite } => {
            one(Event::SetAppFavorite { app_id, favorite })
        }
        UiCommand::OpenPluginEditor { .. }
        | UiCommand::SetDeviceVolume { .. }
        | UiCommand::HandleSleep
        | UiCommand::HandleWake
        | UiCommand::PersistLiveState => Ok(None),
    }
}
