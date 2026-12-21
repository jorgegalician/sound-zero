//! Typed UI command dispatch for `sz-ffi` bridging `SwiftUI` actions to `sz-model` + `LiveController`.
//! Thread: Main thread only.

use crate::command_events::{events_for, format_domain_error};
use crate::schema::UiCommand;
use crate::settings_file::persist_state;
use sz_coreaudio::CoreAudioError;
use sz_coreaudio::controller::LiveController;
use sz_coreaudio::graph_compiler::format_controller_error;
use sz_coreaudio::volume::VolumeScalar;
use sz_model::reducer::{Effect, reduce};

/// Commands a slider sends on every step while dragging. They skip plug-in state capture, and
/// `dispatch` saves once the drag settles instead of on every step.
pub(crate) fn is_slider_drag(cmd: &UiCommand) -> bool {
    matches!(
        cmd,
        UiCommand::SetAppVolume { .. } | UiCommand::SetRouteGain { .. }
    )
}

pub(crate) fn apply_ui_command(ctrl: &mut LiveController, cmd: UiCommand) -> Result<(), String> {
    match cmd {
        UiCommand::HandleSleep => {
            ctrl.handle_sleep();
            return persist_state(ctrl.data_dir(), ctrl.state());
        }
        UiCommand::HandleWake => {
            ctrl.handle_wake();
            return Ok(());
        }
        UiCommand::PersistLiveState => {
            ctrl.sync_live_plugin_states();
            return persist_state(ctrl.data_dir(), ctrl.state());
        }
        UiCommand::SetDeviceVolume { scalar } => {
            let v = VolumeScalar::new(scalar).ok_or("volume must be within 0..=1")?;
            let uid = volume_target_uid(ctrl).ok_or("no output device selected")?;
            return ctrl.set_device_volume(&uid, v);
        }
        UiCommand::SetDeviceMute { muted } => {
            let uid = volume_target_uid(ctrl).ok_or("no output device selected")?;
            return ctrl.set_device_mute(&uid, muted);
        }
        UiCommand::OpenPluginEditor { chain, slot_index } => {
            return if ctrl.open_plugin_editor(&chain, slot_index) {
                Ok(())
            } else {
                Err("could not open plug-in editor".to_owned())
            };
        }
        _ => {}
    }

    let slider_drag = is_slider_drag(&cmd);
    if !slider_drag {
        ctrl.sync_live_plugin_states();
    }
    let claim_override = match cmd {
        UiCommand::GrantConsentAndStart {
            claim_system_output,
            ..
        } => Some(claim_system_output),
        _ => None,
    };
    let Some(events) = events_for(ctrl, ctrl.state(), cmd)? else {
        return Ok(());
    };
    let mut state = None;
    let mut effects = Vec::new();
    for event in events {
        let (next, fx) = reduce(state.as_ref().unwrap_or_else(|| ctrl.state()), event)
            .map_err(|e| format_domain_error(&e))?;
        state = Some(next);
        effects.extend(fx);
    }
    let Some(state) = state else { return Ok(()) };
    let mut opened = Ok(());
    if effects == [Effect::RetrySelectedDevice] {
        // A saved preference can still be playing through its fallback.
        if ctrl.active_device_uid() != state.selected_device_uid.as_ref() {
            opened = ctrl.reconcile_now().map(|_| ());
        }
    } else if claim_override.is_some()
        || effects
            .iter()
            .any(|e| !matches!(e, Effect::PersistState | Effect::UpdateRouteGains))
    {
        opened = ctrl.set_state(state, claim_override);
    } else {
        // App levels, route gains, stars and presets: no graph rebuild.
        ctrl.set_state_without_rebuild(state);
    }
    save_then_report(ctrl, slider_drag, opened)
}

/// The change is already in effect here, even when the output did not open: the app shows it and
/// the controller keeps retrying it. So it is always saved, and only then is the failure reported.
pub(crate) fn save_then_report(
    ctrl: &LiveController,
    slider_drag: bool,
    opened: Result<(), CoreAudioError>,
) -> Result<(), String> {
    if !slider_drag {
        persist_state(ctrl.data_dir(), ctrl.state())?;
    }
    opened.map_err(|e| format_controller_error(&e))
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
    fn chain_commands_address_inputs_and_outputs_by_owner() {
        let parse = |raw: &str| serde_json::from_str::<UiCommand>(raw).map_err(|e| e.to_string());
        assert!(matches!(
            parse(r#"{"cmd":"TogglePluginSlotBypass","chain":{"Input":"system"},"slot_index":0}"#),
            Ok(UiCommand::TogglePluginSlotBypass {
                chain: sz_model::ChainOwner::Input(_),
                ..
            })
        ));
        assert!(matches!(
            parse(r#"{"cmd":"OpenPluginEditor","chain":{"Output":"primary"},"slot_index":2}"#),
            Ok(UiCommand::OpenPluginEditor {
                chain: sz_model::ChainOwner::Output(_),
                slot_index: 2
            })
        ));
        assert!(
            parse(r#"{"cmd":"RemovePluginSlot","output_id":"primary","slot_index":0}"#).is_err()
        );
    }

    #[test]
    fn mirror_and_input_bypass_go_through_the_reducer() {
        let tmp =
            std::env::temp_dir().join(format!("sound-zero-cmd-mirror-{}", std::process::id()));
        let mut ctrl = LiveController::new_with_data_dir(AppState::initial(), false, tmp);
        let mirror_main = UiCommand::SetOutputMirror {
            output_id: "primary".to_owned(),
            mirror_primary: true,
        };
        assert_eq!(
            apply_ui_command(&mut ctrl, mirror_main),
            Err("Main output cannot mirror itself.".to_owned())
        );
        let bypass = UiCommand::SetInputBypass {
            input_id: "system".to_owned(),
            bypassed: true,
        };
        assert!(apply_ui_command(&mut ctrl, bypass).is_ok());
        assert_eq!(ctrl.state().inputs.first().map(|i| i.bypassed), Some(true));
        let written =
            std::fs::read_to_string(ctrl.data_dir().join("state.json")).unwrap_or_default();
        assert!(
            written.contains("\"bypassed\": true"),
            "persisted to the test dir"
        );
        assert!(
            !ctrl
                .data_dir()
                .join("state.json")
                .starts_with(sz_coreaudio::plugin_pool::app_support_dir()),
            "tests must never write the user's state.json"
        );
    }

    #[test]
    fn app_volume_and_favourite_go_through_the_reducer() {
        let tmp = std::env::temp_dir().join(format!("sound-zero-cmd-apps-{}", std::process::id()));
        let mut ctrl = LiveController::new_with_data_dir(AppState::initial(), false, tmp);
        let id = || "com.apple.Music".to_owned();
        let set = |volume| UiCommand::SetAppVolume {
            app_id: id(),
            volume,
        };
        assert_eq!(
            apply_ui_command(&mut ctrl, set(1.5)),
            Err("app volume must be within 0..=1".to_owned())
        );
        assert!(apply_ui_command(&mut ctrl, set(0.25)).is_ok());
        let star = UiCommand::SetAppFavorite {
            app_id: id(),
            favorite: true,
        };
        assert!(apply_ui_command(&mut ctrl, star).is_ok());
        assert_eq!(ctrl.state().favorite_apps, [id()]);
        assert_eq!(
            ctrl.state().app_volumes.get(&id()).map(|v| v.scalar()),
            Some(0.25)
        );
        let mute = UiCommand::SetAppMuted {
            app_id: id(),
            muted: true,
        };
        assert!(apply_ui_command(&mut ctrl, mute).is_ok());
        assert_eq!(ctrl.state().muted_apps, [id()]);
        assert!(apply_ui_command(&mut ctrl, set(1.0)).is_ok());
        assert!(
            ctrl.state().app_volumes.is_empty(),
            "full scale is stored as no entry"
        );
        assert!(
            ctrl.state().muted_apps.is_empty(),
            "moving the slider unmutes"
        );
    }

    #[test]
    fn route_gain_steps_update_state_without_writing_it_each_time() {
        let tmp = std::env::temp_dir().join(format!("sound-zero-cmd-gain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let mut ctrl = LiveController::new_with_data_dir(AppState::initial(), false, tmp.clone());
        for db in [-3, -6, -9] {
            let raw = format!(
                r#"{{"cmd":"SetRouteGain","output_id":"primary","input_id":"system","gain":{{"db":{db}}}}}"#
            );
            let cmd = serde_json::from_str::<UiCommand>(&raw).map_err(|e| e.to_string());
            assert_eq!(cmd.and_then(|c| apply_ui_command(&mut ctrl, c)), Ok(()));
        }
        let gain = ctrl
            .state()
            .outputs
            .first()
            .and_then(|o| o.route_gain(&sz_model::InputId::system()));
        assert_eq!(gain, sz_protocol::RouteGain::from_db(-9).ok());
        assert!(
            !tmp.join("state.json").exists(),
            "dispatch saves once, after the drag"
        );
    }

    #[test]
    fn set_device_volume_without_a_device_is_an_error() {
        assert_eq!(volume(0.5), Err("no output device selected".to_owned()));
        let tmp = std::env::temp_dir().join(format!("sound-zero-mute-test-{}", std::process::id()));
        let mut ctrl = LiveController::new_with_data_dir(AppState::initial(), false, tmp);
        assert_eq!(
            apply_ui_command(&mut ctrl, UiCommand::SetDeviceMute { muted: true }),
            Err("no output device selected".to_owned())
        );
    }

    #[test]
    fn full_config_preset_commands_save_apply_duplicate_and_handle_disconnected_device()
    -> Result<(), String> {
        let tmp =
            std::env::temp_dir().join(format!("sound-zero-cmd-presets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let mut initial = AppState::initial();
        initial.presets.push(sz_model::ChainPreset::legacy_chain(
            "HD650",
            vec![sz_model::PluginSlot {
                plugin_id: "au:eq".to_owned(),
                display_name: "EQ".to_owned(),
                format: sz_model::PluginFormat::AudioUnit,
                status: sz_model::PluginSlotStatus::Healthy,
                bundle_path: None,
                state_b64: None,
            }],
        ));
        let mut ctrl = LiveController::new_with_data_dir(initial, false, tmp.clone());

        // Build Babyface-style setup: Analyzer on 5/6 (independent), hw input, 128 frames, bypass.
        apply_ui_command(
            &mut ctrl,
            UiCommand::AddHardwareInput {
                id: "in-mic".to_owned(),
                left_channel: 0,
                name: "Mic".to_owned(),
            },
        )?;
        apply_ui_command(
            &mut ctrl,
            UiCommand::AddSecondaryOutput {
                id: "out-analyzer".to_owned(),
                left_channel: 4,
                name: "Analyzer".to_owned(),
                mirror_primary: false,
            },
        )?;
        apply_ui_command(&mut ctrl, UiCommand::SetBufferFrames { frames: 128 })?;
        apply_ui_command(&mut ctrl, UiCommand::SetGlobalBypass { bypassed: true })?;
        apply_ui_command(
            &mut ctrl,
            UiCommand::SaveChainPreset {
                name: "Babyface".to_owned(),
            },
        )?;
        assert!(
            ctrl.state()
                .presets
                .iter()
                .find(|p| p.name == "Babyface")
                .and_then(sz_model::ChainPreset::config)
                .is_some()
        );

        // Simplify setup (AirPods-style: no secondary output, no hw input, 64 frames, no bypass).
        apply_ui_command(
            &mut ctrl,
            UiCommand::RemoveSecondaryOutput {
                id: "out-analyzer".to_owned(),
            },
        )?;
        apply_ui_command(
            &mut ctrl,
            UiCommand::RemoveInput {
                id: "in-mic".to_owned(),
            },
        )?;
        apply_ui_command(&mut ctrl, UiCommand::SetBufferFrames { frames: 64 })?;
        apply_ui_command(&mut ctrl, UiCommand::SetGlobalBypass { bypassed: false })?;
        assert_eq!(ctrl.state().outputs.len(), 1);

        // Legacy preset applies chain only, leaving routing & buffer untouched.
        apply_ui_command(
            &mut ctrl,
            UiCommand::ApplyChainPreset {
                name: "HD650".to_owned(),
                output_id: "primary".to_owned(),
            },
        )?;
        assert_eq!(ctrl.state().outputs.len(), 1);
        assert_eq!(ctrl.state().outputs.first().map(|o| o.chain.len()), Some(1));
        assert_eq!(ctrl.state().buffer_frames.frames(), 64);

        // Full preset restores Analyzer, Mic, 128 frames, and global bypass.
        apply_ui_command(
            &mut ctrl,
            UiCommand::ApplyChainPreset {
                name: "Babyface".to_owned(),
                output_id: "primary".to_owned(),
            },
        )?;
        assert_eq!(ctrl.state().outputs.len(), 2);
        assert_eq!(ctrl.state().inputs.len(), 2);
        assert_eq!(ctrl.state().buffer_frames.frames(), 128);
        assert!(ctrl.state().global_bypass);

        // Command JSON without `output_id` also parses cleanly.
        let parsed: UiCommand =
            serde_json::from_str(r#"{"cmd":"ApplyChainPreset","name":"Babyface"}"#)
                .map_err(|e| e.to_string())?;
        apply_ui_command(&mut ctrl, parsed)?;

        let _ = std::fs::remove_dir_all(&tmp);
        Ok(())
    }
}
