//! Read-only status formatting and lifecycle commands (`quit`, `restart`) for `szctl`.

use crate::rpc::{CliError, print_json, send_request};
use serde_json::{Value, json};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

fn default_app_bundle() -> PathBuf {
    let apps = PathBuf::from("/Applications/Sound Zero.app");
    if apps.exists() {
        apps
    } else {
        PathBuf::from("/Users/Shared/SoundZero/Sound Zero.app")
    }
}

pub(crate) fn cmd_quit(sock: &Path, json_mode: bool) -> Result<(), CliError> {
    if UnixStream::connect(sock).is_err() {
        if json_mode {
            return print_json(&json!({"running": false, "quitting": false}));
        }
        println!("Sound Zero.app is not running.");
        return Ok(());
    }
    let _ = send_request(sock, &json!({"op": "quit"}))?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if UnixStream::connect(sock).is_err() {
            if json_mode {
                return print_json(&json!({"running": false, "quitting": true}));
            }
            println!("Sound Zero.app quit cleanly.");
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err(CliError::timeout(
        "Timed out waiting for Sound Zero.app to exit.",
        json!({"timeout_ms": 4000}),
    ))
}

pub(crate) fn cmd_restart(sock: &Path, json_mode: bool) -> Result<(), CliError> {
    if UnixStream::connect(sock).is_ok() {
        cmd_quit(sock, false)?;
        thread::sleep(Duration::from_millis(250));
    }
    let app = default_app_bundle();
    let st = Command::new("open")
        .arg(&app)
        .status()
        .map_err(|e| CliError::command(format!("failed to launch {}: {e}", app.display())))?;
    if !st.success() {
        return Err(CliError::command(format!(
            "open {} exited with {st}",
            app.display()
        )));
    }

    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        if let Ok(data) = send_request(sock, &json!({"op": "status"})) {
            let holding = data
                .get("telemetry")
                .and_then(|t| t.get("driver_holding"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let consent = data
                .get("state")
                .and_then(|s| s.get("consent"))
                .and_then(Value::as_str)
                .unwrap_or("Unclaimed");
            if holding || consent != "Granted" {
                if json_mode {
                    return print_json(&data);
                }
                print_human_status(&data);
                return Ok(());
            }
        }
        thread::sleep(Duration::from_millis(120));
    }
    if let Ok(data) = send_request(sock, &json!({"op": "status"})) {
        if json_mode {
            print_json(&data)?;
        } else {
            print_human_status(&data);
        }
        if let Some(err) = data.get("last_error").and_then(Value::as_str) {
            return Err(CliError::command(format!("restarted with error: {err}")));
        }
        return Ok(());
    }
    Err(CliError::timeout(
        "Sound Zero.app did not expose control.sock within 6 seconds.",
        json!({"timeout_ms": 6000}),
    ))
}

pub(super) fn print_human_status(data: &Value) {
    let active_uid = data
        .get("active_device_uid")
        .and_then(Value::as_str)
        .unwrap_or("(none)");
    let dev_name = data
        .get("devices")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|d| d.get("uid").and_then(Value::as_str) == Some(active_uid))
                .and_then(|d| d.get("name").and_then(Value::as_str))
        })
        .unwrap_or(active_uid);

    let t = data.get("telemetry");
    let sr = t
        .and_then(|x| x.get("sample_rate"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let buf = t
        .and_then(|x| x.get("buffer_frames"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let safety = t
        .and_then(|x| x.get("applied_safety_frames"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cb = t
        .and_then(|x| x.get("callbacks"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let late = t
        .and_then(|x| {
            x.get("total_invalid_blocks")
                .or_else(|| x.get("late_callbacks"))
        })
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let holding = t
        .and_then(|x| x.get("driver_holding"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let wireless = t
        .and_then(|x| x.get("is_wireless"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let bypass = data
        .get("state")
        .and_then(|s| s.get("global_bypass"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let err = data.get("last_error").and_then(Value::as_str);

    let state_lbl = if err.is_some() {
        "ERROR"
    } else if bypass {
        "BYPASSED"
    } else if holding {
        "ACTIVE"
    } else {
        "STANDBY"
    };
    let kind = if wireless { "wireless" } else { "wired" };
    println!("Status:   {state_lbl}");
    println!("Device:   {dev_name} ({kind})");
    println!("Audio:    {sr:.0} Hz | buf={buf} | safety={safety} frames | cb={cb} | drops={late}");
    if let Some(x) = t.filter(|v| v.get("total_deadline_misses").is_some()) {
        let metric = |name: &str| x.get(name).and_then(Value::as_u64).unwrap_or_default();
        println!(
            "Health:   missing={} frames | late renders={} | gaps={} | max render={} us",
            metric("total_missing_frames"),
            metric("total_deadline_misses"),
            metric("total_output_gaps"),
            metric("max_render_us")
        );
    }
    if let Some(e) = err {
        println!("Error:    {e}");
    }
}
