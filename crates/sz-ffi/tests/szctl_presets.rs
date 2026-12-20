//! End-to-end `szctl` preset integration tests: full-config save/load/duplicate,
//! legacy chain-only preset compatibility, and disconnected saved device handling.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sz_ffi::SzApp;
use sz_model::AppState;

fn szctl_bin() -> PathBuf {
    let ws = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let debug = ws.join("target/debug/szctl");
    if debug.is_file() {
        debug
    } else {
        ws.join("target/release/szctl")
    }
}

fn run_szctl(sock: &Path, args: &[&str]) -> Result<Output, String> {
    let bin = szctl_bin();
    if !bin.is_file() {
        return Err(format!("szctl binary not found at {}", bin.display()));
    }
    Command::new(bin)
        .arg("--socket")
        .arg(sock)
        .args(args)
        .output()
        .map_err(|e| format!("failed to run szctl: {e}"))
}

fn parse_json(out: &Output) -> Result<Value, String> {
    let text = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(&text).map_err(|e| format!("invalid JSON ({e}): {text}"))
}

#[test]
#[allow(clippy::too_many_lines)]
fn szctl_full_config_presets_roundtrip_and_handle_legacy_and_missing_device() -> Result<(), String>
{
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let root = PathBuf::from(format!(
        "/tmp/sz-pr-{}-{}",
        std::process::id(),
        nonce % 1_000_000
    ));
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let sock = root.join("control.sock");
    let data_dir = root.join("data");

    // Seed an isolated state with a legacy chain-only preset (HD650) and a full-config preset
    // targeting a disconnected device UID.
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
    let mut offline_state = AppState::initial();
    offline_state.selected_device_uid = sz_model::DeviceUid::new("OfflineBabyface-UID").ok();
    offline_state.buffer_frames = sz_protocol::BufferFrames::F256;
    offline_state.global_bypass = true;
    initial.presets.push(sz_model::ChainPreset::from_state(
        "Offline Babyface",
        &offline_state,
    ));

    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let sock_bg = sock.clone();
    let data_bg = data_dir.clone();
    let host = thread::spawn(move || -> Result<(), String> {
        let mut app = SzApp::new_isolated(initial, sock_bg, data_bg).map_err(|e| e.to_string())?;
        while !stop_bg.load(Ordering::Relaxed) {
            app.drain_control();
            thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    });

    assert!(
        run_szctl(&sock, &["wait", "--ready", "--timeout-ms", "3000"])?
            .status
            .success()
    );

    // 1. Build Babyface-style setup (Analyzer 5/6 independent, hw input, -6 dB gain, 128 buffer, bypass).
    assert!(
        run_szctl(&sock, &["input", "add", "in-mic", "0", "Mic"])?
            .status
            .success()
    );
    assert!(
        run_szctl(&sock, &["output", "add", "out-analyzer", "4", "Analyzer"])?
            .status
            .success()
    );
    assert!(
        run_szctl(&sock, &["output", "mirror", "out-analyzer", "off"])?
            .status
            .success()
    );
    assert!(
        run_szctl(&sock, &["route", "gain", "primary", "in-mic", "-6"])?
            .status
            .success()
    );
    assert!(
        run_szctl(&sock, &["output", "monitor", "primary", "mono"])?
            .status
            .success()
    );
    assert!(run_szctl(&sock, &["buffer", "128"])?.status.success());
    assert!(run_szctl(&sock, &["bypass", "on"])?.status.success());
    assert!(
        run_szctl(&sock, &["preset", "save", "Babyface Speakers"])?
            .status
            .success()
    );

    // 2. Simplify to AirPods-style setup (no Analyzer, no hw input, 64 buffer, stereo, bypass off).
    assert!(
        run_szctl(&sock, &["output", "remove", "out-analyzer"])?
            .status
            .success()
    );
    assert!(
        run_szctl(&sock, &["input", "remove", "in-mic"])?
            .status
            .success()
    );
    assert!(
        run_szctl(&sock, &["output", "monitor", "primary", "stereo"])?
            .status
            .success()
    );
    assert!(run_szctl(&sock, &["buffer", "64"])?.status.success());
    assert!(run_szctl(&sock, &["bypass", "off"])?.status.success());
    assert!(
        run_szctl(&sock, &["preset", "save", "AirPods Pro"])?
            .status
            .success()
    );

    // 3. Load legacy HD650: updates Primary chain only, does not alter routing/buffer.
    let legacy_res = parse_json(&run_szctl(&sock, &["--json", "preset", "load", "HD650"])?)?;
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

    // 4. Load Babyface Speakers: restores Analyzer, Mic, -6 dB gain, Mono, 128 buffer, global bypass.
    let bf_res = parse_json(&run_szctl(
        &sock,
        &["--json", "preset", "load", "Babyface Speakers"],
    )?)?;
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

    // 5. Load Offline Babyface: disconnected device does not error; restores buffer & bypass.
    let offline_res = parse_json(&run_szctl(
        &sock,
        &["--json", "preset", "load", "Offline Babyface"],
    )?)?;
    assert_eq!(
        offline_res.pointer("/state/buffer_frames"),
        Some(&json!(256))
    );
    assert_eq!(
        offline_res.pointer("/state/global_bypass"),
        Some(&json!(true))
    );

    // 6. Duplicate full-config preset and verify `preset list --json` returns full config.
    assert!(
        run_szctl(
            &sock,
            &["preset", "duplicate", "Babyface Speakers", "Babyface Copy"]
        )?
        .status
        .success()
    );
    let list = parse_json(&run_szctl(&sock, &["--json", "preset", "list"])?)?;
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

    stop.store(true, Ordering::Relaxed);
    host.join().map_err(|_| "isolated preset host panicked")??;
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
