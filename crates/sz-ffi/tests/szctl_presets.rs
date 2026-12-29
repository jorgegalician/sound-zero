//! `szctl preset` against a running app: full-config save, load and duplicate, legacy chain-only
//! presets, and a saved device that is not connected.

mod common;

use common::Sandbox;
use serde_json::{Value, json};
use sz_model::AppState;

#[test]
#[allow(clippy::too_many_lines)]
fn szctl_full_config_presets_roundtrip_and_handle_legacy_and_missing_device() -> Result<(), String>
{
    // Seed an isolated state with a legacy chain-only preset (HD650) and a full-config preset
    // targeting a disconnected device UID.
    let mut initial = AppState::initial();
    initial.presets.push(sz_model::ChainPreset::legacy_chain(
        "HD650",
        vec![sz_model::PluginSlot {
            plugin_id: "au:eq".to_owned(),
            display_name: "EQ".to_owned(),
            nickname: None,
            format: sz_model::PluginFormat::AudioUnit,
            status: sz_model::PluginSlotStatus::Healthy,
            bundle_path: None,
            state_b64: None,
        }],
    ));
    let mut offline_state = AppState::initial();
    offline_state.selected_device_uid = sz_model::DeviceUid::new("OfflineBabyface-UID").ok();
    offline_state.buffer_frames = sz_protocol::BufferFrames::F256;
    offline_state.global_bypass = true;
    initial.presets.push(sz_model::ChainPreset::from_state(
        "Offline Babyface",
        &offline_state,
    ));

    let app = Sandbox::new()?;
    let host = app.start(initial);
    app.ok(&["wait", "--ready", "--timeout-ms", "3000"])?;

    // Build Babyface-style setup (Analyzer 5/6 independent, hw input, -6 dB gain, 128 buffer, bypass).
    app.ok(&["input", "add", "in-mic", "0", "Mic"])?;
    app.ok(&["output", "add", "out-analyzer", "4", "Analyzer"])?;
    app.ok(&["output", "mirror", "out-analyzer", "off"])?;
    app.ok(&["route", "gain", "primary", "in-mic", "-6"])?;
    app.ok(&["output", "monitor", "primary", "mono"])?;
    app.ok(&["buffer", "128"])?;
    app.ok(&["bypass", "on"])?;
    app.ok(&["preset", "save", "Babyface Speakers"])?;

    // Simplify to AirPods-style setup (no Analyzer, no hw input, 64 buffer, stereo, bypass off).
    app.ok(&["output", "remove", "out-analyzer"])?;
    app.ok(&["input", "remove", "in-mic"])?;
    app.ok(&["output", "monitor", "primary", "stereo"])?;
    app.ok(&["buffer", "64"])?;
    app.ok(&["bypass", "off"])?;
    app.ok(&["preset", "save", "AirPods Pro"])?;

    // Load legacy HD650: updates Primary chain only, does not alter routing/buffer.
    let legacy_res = app.json(&["preset", "load", "HD650"])?;
    assert_eq!(
        legacy_res.pointer("/state/outputs/0/chain/0/plugin_id"),
        Some(&json!("au:eq"))
    );
    assert_eq!(
        legacy_res
            .pointer("/state/outputs")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(legacy_res.pointer("/state/buffer_frames"), Some(&json!(64)));

    // Load Babyface Speakers: restores Analyzer, Mic, -6 dB gain, Mono, 128 buffer, global bypass.
    let bf_res = app.json(&["preset", "load", "Babyface Speakers"])?;
    assert_eq!(
        bf_res
            .pointer("/state/outputs")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(2)
    );
    assert_eq!(
        bf_res.pointer("/state/outputs/1/id"),
        Some(&json!("out-analyzer"))
    );
    assert!(
        !bf_res
            .pointer("/state/outputs/1/mirror_primary")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    );
    assert_eq!(
        bf_res.pointer("/state/outputs/0/monitor_mode"),
        Some(&json!("mono"))
    );
    assert_eq!(
        bf_res.pointer("/state/outputs/0/source_gains/in-mic/db"),
        Some(&json!(-6))
    );
    assert_eq!(bf_res.pointer("/state/buffer_frames"), Some(&json!(128)));
    assert_eq!(bf_res.pointer("/state/global_bypass"), Some(&json!(true)));

    // Load Offline Babyface: disconnected device does not error; restores buffer & bypass.
    let offline_res = app.json(&["preset", "load", "Offline Babyface"])?;
    assert_eq!(
        offline_res.pointer("/state/buffer_frames"),
        Some(&json!(256))
    );
    assert_eq!(
        offline_res.pointer("/state/global_bypass"),
        Some(&json!(true))
    );

    // Duplicate full-config preset and verify `preset list --json` returns full config.
    app.ok(&["preset", "duplicate", "Babyface Speakers", "Babyface Copy"])?;
    let list = app.json(&["preset", "list"])?;
    let copy_cfg = list
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|p| p.get("name") == Some(&json!("Babyface Copy")))
        })
        .and_then(|p| p.get("config"));
    assert!(
        copy_cfg.is_some(),
        "duplicated full preset must retain full config"
    );

    host.stop()
}
