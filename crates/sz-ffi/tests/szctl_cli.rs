//! End-to-end integration tests exercising the actual `szctl` binary against an isolated
//! disposable `control.sock` + `LiveController` (zero daily audio / settings interference).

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
fn szctl_exercises_capabilities_routing_gains_mirror_monitor_presets_wait_and_errors()
-> Result<(), String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let root = std::env::temp_dir().join(format!("sz-cli-e2e-{}-{nonce}", std::process::id()));
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let sock = root.join("control.sock");
    let data_dir = root.join("data");

    // 1. Unavailable app returns nonzero exit (2) with structured error.
    let missing = run_szctl(&sock, &["--json", "status"])?;
    assert_eq!(missing.status.code(), Some(2));
    let err_json = parse_json(&missing)?;
    assert_eq!(err_json.pointer("/ok"), Some(&json!(false)));
    assert_eq!(err_json.pointer("/code"), Some(&json!("unavailable")));

    // Start isolated headless control host in background.
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let sock_bg = sock.clone();
    let data_bg = data_dir.clone();
    let host = thread::spawn(move || -> Result<(), String> {
        let mut app = SzApp::new_isolated(AppState::initial(), sock_bg, data_bg)
            .map_err(|e| e.to_string())?;
        while !stop_bg.load(Ordering::Relaxed) {
            app.drain_control();
            thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    });

    // 2. Bounded wait --ready succeeds once socket is up.
    let ready = run_szctl(
        &sock,
        &["--json", "wait", "--ready", "--timeout-ms", "3000"],
    )?;
    assert!(
        ready.status.success(),
        "wait --ready failed: {}",
        String::from_utf8_lossy(&ready.stderr)
    );
    let ready_json = parse_json(&ready)?;
    assert_eq!(ready_json.pointer("/matched"), Some(&json!(true)));
    let initial_rev = ready_json
        .pointer("/revision")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    assert!(initial_rev >= 1);

    // 3. Capabilities discovery.
    let caps = run_szctl(&sock, &["--json", "capabilities"])?;
    assert!(caps.status.success());
    let caps_json = parse_json(&caps)?;
    assert_eq!(
        caps_json.pointer("/control_protocol_version"),
        Some(&json!(2))
    );
    assert_eq!(caps_json.pointer("/route_gain/min_db"), Some(&json!(-60)));
    assert_eq!(caps_json.pointer("/route_gain/max_db"), Some(&json!(0)));
    assert_eq!(
        caps_json.pointer("/route_gain/supports_mute"),
        Some(&json!(true))
    );
    assert_eq!(caps_json.pointer("/max_hardware_inputs"), Some(&json!(4)));

    // 4. Add hardware input + secondary output (starts mirrored), verify locked route error.
    assert!(
        run_szctl(&sock, &["input", "add", "in-synth", "2", "Synth"])?
            .status
            .success()
    );
    assert!(
        run_szctl(&sock, &["output", "add", "out-phones", "2", "Phones"])?
            .status
            .success()
    );
    let locked = run_szctl(
        &sock,
        &["--json", "route", "gain", "out-phones", "system", "-6"],
    )?;
    assert_eq!(locked.status.code(), Some(1));
    assert!(
        parse_json(&locked)?
            .pointer("/error")
            .and_then(Value::as_str)
            .unwrap_or("")
            .contains("mirrors Main")
    );

    // 5. Unmirror, set -6 dB, mute, disconnect, reconnect -> unity, verify normalized routes.
    assert!(
        run_szctl(&sock, &["output", "mirror", "out-phones", "off"])?
            .status
            .success()
    );
    assert!(
        run_szctl(&sock, &["route", "gain", "out-phones", "system", "-6"])?
            .status
            .success()
    );
    let routes = parse_json(&run_szctl(&sock, &["--json", "routes"])?)?;
    let cell = routes
        .as_array()
        .and_then(|arr| {
            arr.iter().find(|r| {
                r.pointer("/output_id") == Some(&json!("out-phones"))
                    && r.pointer("/input_id") == Some(&json!("system"))
            })
        })
        .ok_or_else(|| "missing route row".to_owned())?;
    assert_eq!(cell.pointer("/status"), Some(&json!("attenuated")));
    assert_eq!(cell.pointer("/gain_db"), Some(&json!(-6)));

    // Invalid gain out of range fails without partial state change.
    let bad_gain = run_szctl(
        &sock,
        &["--json", "route", "gain", "out-phones", "system", "-61"],
    )?;
    assert_eq!(bad_gain.status.code(), Some(1));
    assert!(
        run_szctl(&sock, &["route", "gain", "out-phones", "system", "mute"])?
            .status
            .success()
    );
    let muted_routes = parse_json(&run_szctl(&sock, &["--json", "routes"])?)?;
    assert!(
        muted_routes
            .as_array()
            .is_some_and(|arr| arr.iter().any(|r| {
                r.pointer("/output_id") == Some(&json!("out-phones"))
                    && r.pointer("/input_id") == Some(&json!("system"))
                    && r.pointer("/status") == Some(&json!("muted"))
                    && r.pointer("/connected") == Some(&json!(true))
            }))
    );
    assert!(
        run_szctl(&sock, &["route", "disconnect", "out-phones", "system"])?
            .status
            .success()
    );
    assert!(
        run_szctl(&sock, &["route", "connect", "out-phones", "system"])?
            .status
            .success()
    );
    let reconnected = parse_json(&run_szctl(&sock, &["--json", "routes"])?)?;
    assert!(
        reconnected
            .as_array()
            .is_some_and(|arr| arr.iter().any(|r| {
                r.pointer("/output_id") == Some(&json!("out-phones"))
                    && r.pointer("/input_id") == Some(&json!("system"))
                    && r.pointer("/status") == Some(&json!("unity"))
                    && r.pointer("/gain_db") == Some(&json!(0))
            }))
    );

    // 6. Monitor mode + protected Default preset + reserved name rejection.
    assert!(
        run_szctl(&sock, &["output", "monitor", "primary", "side"])?
            .status
            .success()
    );
    let bad_preset = run_szctl(&sock, &["--json", "preset", "save", "Default"])?;
    assert_eq!(bad_preset.status.code(), Some(1));
    assert!(
        run_szctl(&sock, &["preset", "save", "Nearfield"])?
            .status
            .success()
    );
    assert!(
        run_szctl(
            &sock,
            &["preset", "duplicate", "Nearfield", "Nearfield copy"]
        )?
        .status
        .success()
    );
    assert!(run_szctl(&sock, &["preset", "default"])?.status.success());
    let st = parse_json(&run_szctl(&sock, &["--json", "state"])?)?;
    assert_eq!(
        st.pointer("/state/outputs/0/monitor_mode"),
        Some(&json!("side"))
    );

    // 6b. App command replies show the change they made. This host never ticks, so a reply
    // built from a list cached at the last tick would miss each of these.
    let app_reply = |args: &[&str]| -> Result<Value, String> {
        let out = run_szctl(&sock, args)?;
        assert!(out.status.success(), "{args:?} failed");
        let data = parse_json(&out)?;
        Ok(data
            .pointer("/apps")
            .and_then(Value::as_array)
            .and_then(|apps| apps.iter().find(|a| a["id"] == "com.apple.Music").cloned())
            .unwrap_or(Value::Null))
    };
    let music = app_reply(&["--json", "app-fav", "com.apple.Music", "on"])?;
    assert_eq!(music.pointer("/favorite"), Some(&json!(true)), "{music}");
    let music = app_reply(&["--json", "app-mute", "com.apple.Music", "on"])?;
    assert_eq!(music.pointer("/muted"), Some(&json!(true)), "{music}");
    let music = app_reply(&["--json", "app-volume", "com.apple.Music", "40"])?;
    assert_eq!(music.pointer("/volume"), Some(&json!(0.4)), "{music}");
    assert_eq!(music.pointer("/muted"), Some(&json!(false)), "{music}");

    // 7. Wait timeout returns exit code 3 with diagnostic payload.
    let timeout = run_szctl(
        &sock,
        &[
            "--json",
            "wait",
            "--revision",
            "999999",
            "--timeout-ms",
            "120",
        ],
    )?;
    assert_eq!(timeout.status.code(), Some(3));
    let t_json = parse_json(&timeout)?;
    assert_eq!(t_json.pointer("/code"), Some(&json!("timeout")));
    assert_eq!(
        t_json.pointer("/details/expected_revision"),
        Some(&json!(999_999))
    );

    stop.store(true, Ordering::Relaxed);
    host.join()
        .map_err(|_| "isolated control host panicked")??;
    let saved = std::fs::read(data_dir.join("state.json")).map_err(|e| e.to_string())?;
    let fixture: Value = serde_json::from_slice(&saved).map_err(|e| e.to_string())?;
    assert_eq!(
        fixture.pointer("/outputs/0/monitor_mode"),
        Some(&json!("side"))
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
