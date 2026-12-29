//! Maps a state-changing `UiCommand` to the domain events it stands for.
//! Thread: Main thread only.

use crate::schema::UiCommand;
use std::path::Path;
use sz_coreaudio::controller::LiveController;
use sz_host::scanner::validate_vst3_bundle_path;
use sz_model::device_preset::REPLACED_PRESET;
use sz_model::reducer::Event;
use sz_model::{
    AppState, AppVolume, ChainPreset, DeviceAssignment, DeviceUid, DomainError, InputId, OutputId,
    PluginFormat, PluginSlot, PluginSlotStatus,
};
use sz_protocol::{BufferFrames, ChannelPair};

fn err(e: impl core::fmt::Debug) -> String {
    format!("{e:?}")
}

pub(crate) fn format_domain_error(e: &DomainError) -> String {
    match e {
        DomainError::EmptyIdentifier(field) => format!("'{field}' cannot be empty."),
        DomainError::UnsupportedSchema(v) => format!("Unsupported settings schema version {v}."),
        DomainError::InvalidPrimaryCount(n) => {
            format!("Invalid routing state: expected 1 primary output, found {n}.")
        }
        DomainError::DuplicateInputId(id) => format!("Input '{id}' already exists."),
        DomainError::DuplicateOutputId(id) => format!("Output '{id}' already exists."),
        DomainError::UnknownInput(id) => format!("Input '{id}' does not exist."),
        DomainError::UnknownOutput(id) => format!("Output '{id}' does not exist."),
        DomainError::UnknownPreset(name) => format!("Preset '{name}' does not exist."),
        DomainError::CannotRemovePrimaryOutput => "Main output cannot be removed.".to_owned(),
        DomainError::CannotRemoveSystemInput => "System input cannot be removed.".to_owned(),
        DomainError::HardwareInputOnly => {
            "System audio cannot be armed or sent to the Sound Zero input; only hardware inputs can."
                .to_owned()
        }
        DomainError::SendChannelsOutOfRange(c) => format!(
            "The Sound Zero input has {} channels, so {}/{} does not exist.",
            sz_protocol::INPUT_DEVICE_CHANNELS,
            c.left() + 1,
            c.right() + 1
        ),
        DomainError::PrimaryCannotMirror => "Main output cannot mirror itself.".to_owned(),
        DomainError::OutputMirrorsPrimary(id) => format!(
            "Output '{id}' mirrors Main; turn off Mirror main before changing its routes or gains."
        ),
        DomainError::RouteNotConnected {
            output_id,
            input_id,
        } => format!("Route '{input_id}' -> '{output_id}' is not connected; connect it first."),
        DomainError::TooManyHardwareInputs(n) => format!(
            "Sound Zero supports at most {} hardware inputs (attempted {n}).",
            sz_model::MAX_HARDWARE_INPUTS
        ),
        DomainError::OverlappingOutputChannels { first, second } => format!(
            "Output channel pair {}/{} overlaps with {}/{}.",
            second.left() + 1,
            second.right() + 1,
            first.left() + 1,
            first.right() + 1
        ),
        DomainError::OverlappingInputChannels { first, second } => format!(
            "Input channel pair {}/{} overlaps with {}/{}.",
            second.left() + 1,
            second.right() + 1,
            first.left() + 1,
            first.right() + 1
        ),
        DomainError::ConsentRequired => {
            "System audio consent is required before selecting a device.".to_owned()
        }
        DomainError::PluginBlockedBySafeMode(id) => {
            format!("Plug-in '{id}' is blocked by safe mode; unblock it in Settings first.")
        }
    }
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

/// A name the user may give a preset.
fn preset_name(raw: &str) -> Result<&str, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("Preset name cannot be empty.".to_owned());
    }
    if name.eq_ignore_ascii_case("default") {
        return Err(
            "Preset name 'Default' is reserved for the empty Main chain; choose another name."
                .to_owned(),
        );
    }
    if name.eq_ignore_ascii_case(REPLACED_PRESET) {
        return Err(format!(
            "Sound Zero overwrites '{REPLACED_PRESET}' itself; choose another name."
        ));
    }
    Ok(name)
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
        UiCommand::SetRouteGain {
            output_id,
            input_id,
            gain,
        } => one(Event::SetRouteGain {
            output_id: output(output_id)?,
            input_id: input(input_id)?,
            gain,
        }),
        UiCommand::SetOutputMonitorMode { output_id, mode } => one(Event::SetOutputMonitorMode {
            output_id: output(output_id)?,
            mode,
        }),
        UiCommand::ClearOutputChain { output_id } => one(Event::ClearOutputChain {
            output_id: output(output_id)?,
        }),
        UiCommand::AddHardwareInput {
            id,
            left_channel,
            name,
            device,
        } => {
            let id = input(id)?;
            let separate = device.is_some();
            let mut events = vec![Event::AddHardwareInput {
                id: id.clone(),
                name,
                device,
                channels: pair(left_channel)?,
            }];
            if let Some(primary) = state.outputs.iter().find(|o| o.is_primary && !separate) {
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
        UiCommand::SetInputDevice {
            input_id,
            name,
            device,
            left_channel,
        } => one(Event::SetInputDevice {
            input_id: input(input_id)?,
            name,
            device,
            channels: pair(left_channel)?,
        }),
        UiCommand::SetInputBypass { input_id, bypassed } => one(Event::SetInputBypass {
            input_id: input(input_id)?,
            bypassed,
        }),
        UiCommand::SetInputArm { input_id, armed } => one(Event::SetInputArmed {
            input_id: input(input_id)?,
            armed,
        }),
        UiCommand::SetInputSendChannels {
            input_id,
            left_channel,
        } => one(Event::SetInputSendChannels {
            input_id: input(input_id)?,
            channels: left_channel.map(pair).transpose()?,
        }),
        UiCommand::SetInputSendGain { input_id, gain } => one(Event::SetInputSendGain {
            input_id: input(input_id)?,
            gain,
        }),
        UiCommand::SetInputMonitorMode { input_id, mode } => one(Event::SetInputMonitorMode {
            input_id: input(input_id)?,
            mode,
        }),
        UiCommand::RenamePluginSlot {
            chain,
            slot_index,
            nickname,
        } => one(Event::SetSlotNickname {
            owner: chain,
            slot_index,
            nickname,
        }),
        UiCommand::SetPluginFavorite {
            plugin_id,
            favorite,
        } => one(Event::SetPluginFavorite {
            plugin_id,
            favorite,
        }),
        UiCommand::SetKeepHeadphonesHq { keep } => one(Event::SetKeepHeadphonesHq(keep)),
        UiCommand::SetDevicePreset {
            device_uid,
            device_name,
            preset,
        } => one(Event::SetDevicePreset {
            device_uid: DeviceUid::new(device_uid).map_err(err)?,
            assignment: preset.map(|preset| DeviceAssignment {
                preset,
                device_name,
            }),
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
                    nickname: None,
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
        UiCommand::SaveChainPreset { name, .. } => {
            let trimmed = preset_name(&name)?;
            let live = ctrl.snapshot_state_with_live_plugins();
            one(Event::SavePreset(ChainPreset::from_state(trimmed, &live)))
        }
        UiCommand::DuplicateChainPreset {
            source_name,
            new_name,
        } => {
            let trimmed = preset_name(&new_name)?;
            one(Event::DuplicatePreset {
                source_name,
                new_name: trimmed.to_owned(),
            })
        }
        UiCommand::ApplyChainPreset { name, output_id } => {
            let connected: Vec<DeviceUid> = sz_coreaudio::list_devices()
                .into_iter()
                .filter(|d| d.output_channels > 0)
                .filter_map(|d| DeviceUid::new(d.uid).ok())
                .collect();
            one(Event::ApplyPreset {
                preset_name: name,
                output_id: output(output_id)?,
                connected_devices: Some(connected),
                active_device_uid: ctrl.active_device_uid().cloned(),
            })
        }
        UiCommand::DeleteChainPreset { name } => one(Event::DeletePreset { name }),
        UiCommand::UnblockPlugin { plugin_id } => one(Event::UnblockPlugin { plugin_id }),
        UiCommand::SetAppVolume { app_id, volume } => one(Event::SetAppVolume {
            app_id,
            volume: AppVolume::from_scalar(volume).ok_or("app volume must be within 0..=1")?,
        }),
        UiCommand::SetAppFavorite { app_id, favorite } => {
            one(Event::SetAppFavorite { app_id, favorite })
        }
        UiCommand::SetAppMuted { app_id, muted } => one(Event::SetAppMuted { app_id, muted }),
        UiCommand::OpenPluginEditor { .. }
        | UiCommand::SetDeviceVolume { .. }
        | UiCommand::SetDeviceMute { .. }
        | UiCommand::HandleSleep
        | UiCommand::HandleWake
        | UiCommand::PersistLiveState => Ok(None),
    }
}
