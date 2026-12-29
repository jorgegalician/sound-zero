//! Full-config and legacy chain-only preset tests: save, load, duplicate, migration,
//! disconnected-device fallback, consent (I5), safe-mode blocklist (I7), and validation.

use crate::reducer::{Effect, Event, reduce};
use crate::*;
use sz_protocol::{BufferFrames, ChannelPair, MonitorMode, RouteGain};

fn slot(id: &str, name: &str, status: PluginSlotStatus) -> PluginSlot {
    PluginSlot {
        plugin_id: id.to_owned(),
        display_name: name.to_owned(),
        nickname: None,
        format: PluginFormat::AudioUnit,
        status,
        bundle_path: None,
        state_b64: Some("deadbeef".to_owned()),
    }
}

#[allow(clippy::too_many_lines)]
fn build_babyface_state() -> Result<AppState, DomainError> {
    let mut s = AppState::initial();
    let babyface = DeviceUid::new("BabyfaceProFS")?;
    let mic = InputId::new("in-mic")?;
    let analyzer = OutputId::new("out-analyzer")?;
    let phones = OutputId::new("out-phones")?;

    (s, _) = reduce(
        &s,
        Event::GrantSystemAudioConsent {
            device_uid: babyface,
        },
    )?;
    (s, _) = reduce(&s, Event::SetBufferFrames(BufferFrames::F128))?;
    (s, _) = reduce(&s, Event::SetGlobalBypass(true))?;
    (s, _) = reduce(
        &s,
        Event::AddHardwareInput {
            id: mic.clone(),
            name: "Mic 1/2".to_owned(),
            device: None,
            channels: ChannelPair::PAIR_1_2,
        },
    )?;
    (s, _) = reduce(
        &s,
        Event::AddPluginSlot {
            owner: ChainOwner::Input(mic.clone()),
            slot: slot("au:comp", "Compressor", PluginSlotStatus::Healthy),
        },
    )?;
    (s, _) = reduce(
        &s,
        Event::SetInputBypass {
            input_id: mic.clone(),
            bypassed: true,
        },
    )?;
    (s, _) = reduce(
        &s,
        Event::AddPluginSlot {
            owner: ChainOwner::Output(OutputId::primary()),
            slot: slot("au:eq", "HD 650 EQ", PluginSlotStatus::Healthy),
        },
    )?;
    (s, _) = reduce(
        &s,
        Event::SetOutputSource {
            output_id: OutputId::primary(),
            input_id: mic.clone(),
            enabled: true,
        },
    )?;
    let minus_6 = RouteGain::from_db(-6).map_err(|_| DomainError::EmptyIdentifier("gain"))?;
    (s, _) = reduce(
        &s,
        Event::SetRouteGain {
            output_id: OutputId::primary(),
            input_id: mic.clone(),
            gain: minus_6,
        },
    )?;
    (s, _) = reduce(
        &s,
        Event::SetOutputMonitorMode {
            output_id: OutputId::primary(),
            mode: MonitorMode::Mono,
        },
    )?;
    // Independent unprocessed secondary output on 5/6 (Analyzer)
    (s, _) = reduce(
        &s,
        Event::AddSecondaryOutput {
            id: analyzer.clone(),
            name: "Analyzer".to_owned(),
            channels: ChannelPair::PAIR_5_6,
            sources: vec![InputId::system(), mic.clone()],
            mirror_primary: false,
        },
    )?;
    (s, _) = reduce(
        &s,
        Event::SetRouteGain {
            output_id: analyzer,
            input_id: mic,
            gain: RouteGain::Muted,
        },
    )?;
    // Mirrored secondary output on 3/4 (Phones) with its own chain
    (s, _) = reduce(
        &s,
        Event::AddSecondaryOutput {
            id: phones.clone(),
            name: "Phones".to_owned(),
            channels: ChannelPair::PAIR_3_4,
            sources: vec![InputId::system()],
            mirror_primary: true,
        },
    )?;
    (s, _) = reduce(
        &s,
        Event::AddPluginSlot {
            owner: ChainOwner::Output(phones),
            slot: slot("au:xf", "Crossfeed", PluginSlotStatus::Bypassed),
        },
    )?;
    Ok(s)
}

#[test]
#[allow(clippy::too_many_lines)]
fn full_config_presets_switch_between_babyface_and_airpods_and_preserve_session_state()
-> Result<(), DomainError> {
    let babyface_uid = DeviceUid::new("BabyfaceProFS")?;
    let airpods_uid = DeviceUid::new("20-52-1D-09-6A-73:output")?;
    let connected = vec![babyface_uid.clone(), airpods_uid.clone()];

    let mut state = build_babyface_state()?;
    // Session-level preferences that must survive preset switches.
    if let Some(half) = AppVolume::from_scalar(0.5) {
        (state, _) = reduce(
            &state,
            Event::SetAppVolume {
                app_id: "com.apple.Music".to_owned(),
                volume: half,
            },
        )?;
    }
    (state, _) = reduce(
        &state,
        Event::SetAppFavorite {
            app_id: "com.apple.Music".to_owned(),
            favorite: true,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::SetAppMuted {
            app_id: "com.apple.Safari".to_owned(),
            muted: true,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::RecordLearnedSafetyOffset {
            device_uid: babyface_uid.clone(),
            safety_frames: 88,
        },
    )?;

    // Save Babyface HD 650 preset.
    let bf_preset = ChainPreset::from_state("Babyface HD 650", &state);
    assert!(!bf_preset.is_legacy());
    (state, _) = reduce(&state, Event::SavePreset(bf_preset))?;

    // Switch to AirPods Pro setup: remove secondary outputs + hw input, 64 frames, no bypass.
    (state, _) = reduce(
        &state,
        Event::SelectDevice {
            device_uid: airpods_uid.clone(),
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::RemoveSecondaryOutput {
            id: OutputId::new("out-analyzer")?,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::RemoveSecondaryOutput {
            id: OutputId::new("out-phones")?,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::RemoveInput {
            id: InputId::new("in-mic")?,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::ClearOutputChain {
            output_id: OutputId::primary(),
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::SetOutputMonitorMode {
            output_id: OutputId::primary(),
            mode: MonitorMode::Stereo,
        },
    )?;
    (state, _) = reduce(&state, Event::SetBufferFrames(BufferFrames::F64))?;
    (state, _) = reduce(&state, Event::SetGlobalBypass(false))?;

    let airpods_preset = ChainPreset::from_state("AirPods Pro", &state);
    (state, _) = reduce(&state, Event::SavePreset(airpods_preset))?;
    assert_eq!(state.outputs.len(), 1);
    assert_eq!(state.inputs.len(), 1);

    // One-tap switch back to Babyface HD 650: restores device, 3 outputs, 2 inputs, gains,
    // monitor mode, chains, buffer size, and global bypass.
    let (recalled, fx) = reduce(
        &state,
        Event::ApplyPreset {
            preset_name: "Babyface HD 650".to_owned(),
            output_id: OutputId::primary(),
            connected_devices: Some(connected.clone()),
            active_device_uid: Some(airpods_uid.clone()),
        },
    )?;
    assert!(fx.contains(&Effect::RebuildAudioGraph));
    assert!(fx.contains(&Effect::PersistState));
    assert_eq!(recalled.selected_device_uid, Some(babyface_uid.clone()));
    assert_eq!(recalled.fallback_device_uid, Some(airpods_uid.clone()));
    assert_eq!(recalled.buffer_frames, BufferFrames::F128);
    assert!(recalled.global_bypass);
    assert_eq!(recalled.inputs.len(), 2);
    assert_eq!(recalled.inputs.get(1).map(|i| i.bypassed), Some(true));
    assert_eq!(recalled.inputs.get(1).map(|i| i.chain.len()), Some(1));
    assert_eq!(recalled.outputs.len(), 3);
    assert_eq!(
        recalled.outputs.first().map(|o| o.monitor_mode),
        Some(MonitorMode::Mono)
    );
    let mic = InputId::new("in-mic")?;
    assert_eq!(
        recalled.outputs.first().and_then(|o| o.route_gain(&mic)),
        RouteGain::from_db(-6).ok()
    );
    assert_eq!(
        recalled.outputs.get(1).and_then(|o| o.route_gain(&mic)),
        Some(RouteGain::Muted)
    );
    assert_eq!(
        recalled.outputs.get(2).map(|o| o.mirror_primary),
        Some(true)
    );
    // Session-level app settings & learned safety are untouched.
    assert_eq!(recalled.favorite_apps, vec!["com.apple.Music"]);
    assert_eq!(recalled.muted_apps, vec!["com.apple.Safari"]);
    assert_eq!(
        recalled.learned_safety_offsets.get("BabyfaceProFS"),
        Some(&88)
    );

    // One-tap switch back to AirPods Pro: removes Analyzer & Phones & Mic, restores AirPods.
    let (back_to_airpods, _) = reduce(
        &recalled,
        Event::ApplyPreset {
            preset_name: "AirPods Pro".to_owned(),
            output_id: OutputId::primary(),
            connected_devices: Some(connected),
            active_device_uid: Some(babyface_uid.clone()),
        },
    )?;
    assert_eq!(back_to_airpods.selected_device_uid, Some(airpods_uid));
    assert_eq!(back_to_airpods.fallback_device_uid, Some(babyface_uid));
    assert_eq!(back_to_airpods.outputs.len(), 1);
    assert_eq!(back_to_airpods.inputs.len(), 1);
    assert_eq!(back_to_airpods.buffer_frames, BufferFrames::F64);
    assert!(!back_to_airpods.global_bypass);
    Ok(())
}

#[test]
fn loading_preset_with_disconnected_device_keeps_current_device_and_restores_routing()
-> Result<(), DomainError> {
    let babyface = DeviceUid::new("BabyfaceProFS")?;
    let speakers = DeviceUid::new("BuiltInSpeakerDevice")?;

    let mut state = build_babyface_state()?;
    let bf_preset = ChainPreset::from_state("Babyface HD 650", &state);
    (state, _) = reduce(&state, Event::SavePreset(bf_preset))?;

    // Switch to Speakers and simplify routing.
    (state, _) = reduce(
        &state,
        Event::SelectDevice {
            device_uid: speakers.clone(),
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::RemoveSecondaryOutput {
            id: OutputId::new("out-analyzer")?,
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::RemoveSecondaryOutput {
            id: OutputId::new("out-phones")?,
        },
    )?;
    (state, _) = reduce(&state, Event::SetBufferFrames(BufferFrames::F64))?;
    (state, _) = reduce(&state, Event::SetGlobalBypass(false))?;

    // Now Babyface is UNPLUGGED (only Speakers connected). Loading Babyface HD 650 must NOT
    // switch selected_device_uid to the disconnected device, and MUST still restore routing.
    let (next, _) = reduce(
        &state,
        Event::ApplyPreset {
            preset_name: "Babyface HD 650".to_owned(),
            output_id: OutputId::primary(),
            connected_devices: Some(vec![speakers.clone()]),
            active_device_uid: Some(speakers.clone()),
        },
    )?;
    assert_eq!(next.selected_device_uid, Some(speakers));
    assert_eq!(next.fallback_device_uid, Some(babyface));
    assert_eq!(next.outputs.len(), 3);
    assert_eq!(next.buffer_frames, BufferFrames::F128);
    assert!(next.global_bypass);
    Ok(())
}

#[test]
fn applying_preset_before_consent_preserves_i5_and_applies_safe_mode_blocklist_i7()
-> Result<(), DomainError> {
    let bf_state = build_babyface_state()?;
    let bf_preset = ChainPreset::from_state("Babyface", &bf_state);

    // Unclaimed state (Invariant I5) with a blocked input plugin and a blocked output plugin.
    let mut state = AppState::initial();
    (state, _) = reduce(&state, Event::SavePreset(bf_preset))?;
    (state, _) = reduce(
        &state,
        Event::RecordPluginCrash {
            plugin_id: "au:comp".to_owned(),
        },
    )?;
    (state, _) = reduce(
        &state,
        Event::RecordPluginCrash {
            plugin_id: "au:eq".to_owned(),
        },
    )?;

    let (next, _) = reduce(
        &state,
        Event::ApplyPreset {
            preset_name: "Babyface".to_owned(),
            output_id: OutputId::primary(),
            connected_devices: None,
            active_device_uid: None,
        },
    )?;
    assert_eq!(next.consent, ConsentState::Unclaimed);
    assert_eq!(next.selected_device_uid, None);
    assert_eq!(
        next.inputs
            .get(1)
            .and_then(|i| i.chain.first())
            .map(|s| s.status),
        Some(PluginSlotStatus::BlockedBySafeMode)
    );
    assert_eq!(
        next.outputs
            .first()
            .and_then(|o| o.chain.first())
            .map(|s| s.status),
        Some(PluginSlotStatus::BlockedBySafeMode)
    );
    Ok(())
}
