//! Tick JSON contract with the `SwiftUI` host (`TickPayloadModel` / `DeviceModel`): a field
//! renamed on one side only makes every tick fail to decode in the app.

use super::*;
use sz_coreaudio::SessionTelemetry;

fn device(name: &str, channels: u32, hw: Option<HardwareVolume>) -> DeviceDto {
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
        has_volume: hw.is_some(),
        device_id: 42,
        hardware_volume: hw,
    }
}

fn payload_json(devices: &[DeviceDto], device_volume: Option<f32>) -> serde_json::Value {
    let payload = TickPayload {
        state: None,
        active_device_uid: None,
        devices: Some(devices),
        device_volume,
        telemetry: TelemetryDto::from_session(&SessionTelemetry::default()),
        meters: Vec::new(),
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
    assert_eq!(json.pointer("/devices/0/has_volume"), Some(&false.into()));
}

#[test]
fn airpods_volume_is_sent_and_internal_fields_stay_private() {
    let json = payload_json(
        &[device("AirPods", 2, Some(HardwareVolume::Stereo))],
        Some(0.5),
    );
    assert_eq!(json.get("device_volume"), Some(&0.5.into()));
    assert_eq!(json.pointer("/devices/0/has_volume"), Some(&true.into()));
    assert!(json.pointer("/devices/0/device_id").is_none());
    assert!(json.pointer("/devices/0/hardware_volume").is_none());
}

#[test]
fn swift_models_declare_the_volume_fields() {
    let swift = include_str!("../../../app/Sources/SoundZeroApp/SoundZeroModels.swift");
    assert!(
        swift.contains("let has_volume: Bool"),
        "DeviceModel.has_volume missing"
    );
    assert!(
        swift.contains("let device_volume: Float?"),
        "TickPayloadModel.device_volume missing"
    );
}
