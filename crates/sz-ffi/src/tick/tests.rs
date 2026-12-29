//! Tick JSON contract with the `SwiftUI` host (`TickPayloadModel` / `DeviceModel`): a field
//! renamed on one side only makes every tick fail to decode in the app.

use super::*;
use sz_coreaudio::SessionTelemetry;

fn device(name: &str, channels: u32, hw: Option<HardwareVolume>) -> DeviceDto {
    let hm = hw.map(|_| HardwareMute::Main);
    DeviceDto {
        uid: format!("{name}-uid"),
        name: name.to_owned(),
        output_channels: channels,
        input_channels: 0,
        output_pair_names: Vec::new(),
        input_pair_names: Vec::new(),
        nominal_sample_rate: 48_000.0,
        is_default_output: false,
        is_built_in: false,
        transport: if hw.is_some() { "bluetooth" } else { "usb" },
        headphones: false,
        has_volume: hw.is_some(),
        has_mute: hm.is_some(),
        device_id: 42,
        hardware_volume: hw,
        hardware_mute: hm,
    }
}

fn payload_json(devices: &[DeviceDto], device_volume: Option<f32>) -> serde_json::Value {
    let payload = TickPayload {
        control_protocol_version: CONTROL_PROTOCOL_VERSION,
        revision: 1,
        app_version: crate::APP_VERSION,
        state: None,
        active_device_uid: None,
        devices: Some(devices),
        device_volume,
        device_muted: device_volume.map(|_| false),
        telemetry: TelemetryDto::from_session(&SessionTelemetry::default()),
        meters: Vec::new(),
        apps: Vec::new(),
        slot_latency: Vec::new(),
        mics: Vec::new(),
        recovery_events: Vec::new(),
        last_error: None,
        driver_installed: true,
        quit_requested: false,
    };
    serde_json::to_value(&payload).unwrap_or_default()
}

#[test]
fn interface_has_no_volume_and_tick_sends_null() {
    let json = payload_json(&[device("Babyface", 12, None)], None);
    assert_eq!(json.get("device_volume"), Some(&serde_json::Value::Null));
    assert_eq!(json.get("device_muted"), Some(&serde_json::Value::Null));
    assert_eq!(json.pointer("/devices/0/has_volume"), Some(&false.into()));
    assert_eq!(json.pointer("/devices/0/has_mute"), Some(&false.into()));
}

#[test]
fn airpods_volume_is_sent_and_internal_fields_stay_private() {
    let json = payload_json(
        &[device("AirPods", 2, Some(HardwareVolume::Stereo))],
        Some(0.5),
    );
    assert_eq!(json.get("device_volume"), Some(&0.5.into()));
    assert_eq!(json.get("device_muted"), Some(&false.into()));
    assert_eq!(json.pointer("/devices/0/has_volume"), Some(&true.into()));
    assert_eq!(json.pointer("/devices/0/has_mute"), Some(&true.into()));
    assert!(json.pointer("/devices/0/device_id").is_none());
    assert!(json.pointer("/devices/0/hardware_volume").is_none());
    assert!(json.pointer("/devices/0/hardware_mute").is_none());
}

#[test]
#[allow(clippy::too_many_lines)]
fn swift_models_decode_real_tick_payload_json() -> Result<(), String> {
    use std::path::PathBuf;
    use std::process::Command;
    use sz_model::AppState;

    let _alone = crate::no_child_process_starting();

    let mut state = AppState::initial();
    if let Some(input) = state.inputs.first_mut() {
        input.bypassed = true;
    }
    if let Some(primary) = state.outputs.first_mut() {
        primary.monitor_mode = sz_protocol::MonitorMode::Side;
        if let Ok(g) = sz_protocol::RouteGain::from_db(-6) {
            primary.source_gains.insert(sz_model::InputId::system(), g);
        }
    }
    state
        .presets
        .push(sz_model::ChainPreset::legacy_chain("HD650", Vec::new()));
    state
        .presets
        .push(sz_model::ChainPreset::from_state("Babyface", &state));
    state.disarmed_inputs = vec![sz_protocol::ChannelPair::PAIR_3_4];
    let airpods = sz_model::DeviceUid::new("20-52:input").map_err(|e| format!("{e:?}"))?;
    state.inputs.push(sz_model::InputNode {
        id: sz_model::InputId::new("in-air").map_err(|e| format!("{e:?}"))?,
        name: "AirPods".to_owned(),
        kind: sz_model::InputKind::Hardware {
            channels: sz_protocol::ChannelPair::PAIR_1_2,
        },
        device: Some(sz_model::InputDevice {
            uid: airpods.clone(),
            name: "AirPods".to_owned(),
        }),
        chain: Vec::new(),
        bypassed: false,
        send: sz_model::InputSend::default(),
        monitor_mode: sz_protocol::MonitorMode::Stereo,
    });
    state.disarmed_mics = vec![sz_model::DisarmedMic {
        device_uid: airpods,
        channels: sz_protocol::ChannelPair::PAIR_1_2,
    }];
    let assignment = |preset| sz_model::DeviceAssignment {
        preset,
        device_name: "Name".to_owned(),
    };
    for (uid, preset) in [
        ("a", sz_model::DevicePreset::Default),
        ("b", sz_model::DevicePreset::Saved("HD650".to_owned())),
    ] {
        let uid = sz_model::DeviceUid::new(uid).map_err(|e| format!("{e:?}"))?;
        state.device_presets.insert(uid, assignment(preset));
    }
    let devices = [
        device("Babyface", 12, None),
        device("AirPods", 2, Some(HardwareVolume::Stereo)),
    ];
    let payload = TickPayload {
        control_protocol_version: CONTROL_PROTOCOL_VERSION,
        revision: 1,
        app_version: crate::APP_VERSION,
        state: Some(&state),
        active_device_uid: Some("AirPods-uid".to_owned()),
        devices: Some(&devices),
        device_volume: Some(0.5),
        device_muted: Some(true),
        telemetry: TelemetryDto::from_session(&SessionTelemetry::default()),
        meters: vec![MeterDto {
            id: "system".to_owned(),
            peak_dbfs: -12.0,
            peak_left_dbfs: -12.0,
            peak_right_dbfs: -15.0,
            lufs_short: None,
        }],
        apps: vec![AppDto {
            id: "com.apple.Music".to_owned(),
            name: "Music".to_owned(),
            bundle_path: Some("/System/Applications/Music.app".to_owned()),
            peak_left_dbfs: -6.0,
            peak_right_dbfs: -7.0,
            volume: 0.5,
            muted: false,
            playing: true,
            favorite: false,
        }],
        slot_latency: vec![SlotLatencyDto {
            owner_id: "primary".to_owned(),
            slot_index: 1,
            frames: 240,
        }],
        mics: mic_dtos(vec![MicReading {
            input_id: "in-air".to_owned(),
            status: sz_coreaudio::controller::mics::MicStatus::KeptClosed,
            latency_us: 21_000,
            misses: 1,
        }]),
        recovery_events: vec!["ok".to_owned()],
        last_error: None,
        driver_installed: true,
        quit_requested: false,
    };
    let json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let store = root.join("app/Sources/SoundZeroApp/Store");
    let pid = std::process::id();
    let harness_src = std::env::temp_dir().join(format!("sz_swift_schema_{pid}.swift"));
    let harness_bin = std::env::temp_dir().join(format!("sz_swift_schema_{pid}"));
    let json_file = std::env::temp_dir().join(format!("sz_swift_schema_{pid}.json"));

    std::fs::write(&json_file, &json).map_err(|e| e.to_string())?;
    let driver_swift = r#"
import Foundation

@main
struct VerifySchema {
    static func main() throws {
        let url = URL(fileURLWithPath: CommandLine.arguments[1])
        let data = try Data(contentsOf: url)
        let decoded = try JSONDecoder().decode(TickPayloadModel.self, from: data)
        precondition(decoded.device_volume == 0.5, "device_volume mismatch")
        precondition(decoded.device_muted == true, "device_muted mismatch")
        precondition(decoded.devices?.count == 2, "devices count mismatch")
        precondition(decoded.devices?[0].has_volume == false, "Babyface has_volume mismatch")
        precondition(decoded.devices?[1].has_volume == true, "AirPods has_volume mismatch")
        precondition(decoded.devices?[0].transport == "usb" && decoded.devices?[1].headphones == false, "transport/headphones mismatch")
        precondition(decoded.state != nil, "state missing")
        precondition(decoded.meters.count == 1, "meters mismatch")
        precondition(decoded.meters[0].peak_right_dbfs == -15, "stereo peak mismatch")
        precondition(decoded.meters[0].id == "system", "meter id mismatch")
        precondition(decoded.apps.first?.id == "com.apple.Music", "apps mismatch")
        precondition(decoded.apps.first?.playing == true, "app playing mismatch")
        precondition(decoded.state?.inputs[0].isBypassed == true, "input bypass mismatch")
        precondition(decoded.state?.outputs[0].mirrorsPrimary == false, "mirror default mismatch")
        precondition(decoded.state?.disarmed_inputs == [2], "disarmed inputs mismatch")
        precondition(decoded.state?.inputs[1].device?.uid == "20-52:input" && decoded.state?.inputs[0].device == nil, "input device mismatch")
        precondition(decoded.state?.disarmed_mics?.first?.channels == 0, "disarmed mics mismatch")
        precondition(decoded.mics.first?.status == .keptClosed && decoded.mics.first?.latency_us == 21_000, "mic status mismatch")
        precondition(decoded.state?.device_presets?["a"]?.preset == .standard, "Default device preset mismatch")
        precondition(decoded.state?.device_presets?["b"]?.preset == .saved("HD650"), "saved device preset mismatch")
        precondition(decoded.slot_latency.first?.frames == 240, "slot delay mismatch")
        precondition(decoded.state?.presets.count == 2, "presets count mismatch")
        precondition(decoded.state?.presets[0].name == "HD650" && decoded.state?.presets[0].config == nil, "legacy preset decode mismatch")
        precondition(decoded.state?.presets[1].name == "Babyface" && decoded.state?.presets[1].config?.buffer_frames == 64, "full preset decode mismatch")
    }
}
"#;
    std::fs::write(&harness_src, driver_swift).map_err(|e| e.to_string())?;

    let compile = Command::new("swiftc")
        .arg(store.join("SoundZeroModels.swift"))
        .arg(store.join("DevicePresetModels.swift"))
        .arg(store.join("InputSendModels.swift"))
        .arg(store.join("MicModels.swift"))
        .arg(&harness_src)
        .arg("-o")
        .arg(&harness_bin)
        .output()
        .map_err(|e| format!("failed to invoke swiftc: {e}"))?;
    let _ = std::fs::remove_file(&harness_src);
    if !compile.status.success() {
        let _ = std::fs::remove_file(&json_file);
        return Err(format!(
            "swiftc schema check failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        ));
    }

    let run = Command::new(&harness_bin)
        .arg(&json_file)
        .output()
        .map_err(|e| format!("failed to run swift schema harness: {e}"))?;
    let _ = std::fs::remove_file(&harness_bin);
    let _ = std::fs::remove_file(&json_file);
    if !run.status.success() {
        return Err(format!(
            "Swift JSONDecoder failed to decode TickPayload: {}",
            String::from_utf8_lossy(&run.stderr)
        ));
    }
    Ok(())
}
