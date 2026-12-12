//! `szctl` — Pure, zero-audio remote control CLI for a running `Sound Zero.app`.
//! Communicates strictly over the local `0600` Unix domain socket (`control.sock`, Invariant I9).
//! Has zero `CoreAudio`, AU/VST3, or HAL driver dependencies (enforced by `check_boundaries.py`).

#![forbid(unsafe_code)]

mod apps_cmd;

use serde_json::{Value, json};
use std::env;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::thread;
use std::time::{Duration, Instant};

fn default_socket_path() -> PathBuf {
    if let Ok(p) = env::var("SZ_CONTROL_SOCK")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p);
    }
    env::var("HOME").map_or_else(
        |_| PathBuf::from("/tmp/SoundZero/control.sock"),
        |h| PathBuf::from(h).join("Library/Application Support/SoundZero/control.sock"),
    )
}

fn default_app_bundle() -> PathBuf {
    let apps = PathBuf::from("/Applications/Sound Zero.app");
    if apps.exists() {
        apps
    } else {
        PathBuf::from("/Users/Shared/SoundZero/Sound Zero.app")
    }
}

fn send_request(sock: &Path, req: &Value) -> Result<Value, String> {
    let mut stream = UnixStream::connect(sock).map_err(|e| {
        format!(
            "Cannot connect to Sound Zero.app at {} ({e}). Is Sound Zero.app running?",
            sock.display()
        )
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    writeln!(stream, "{req}").map_err(|e| format!("write failed: {e}"))?;
    stream.flush().map_err(|e| format!("flush failed: {e}"))?;

    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    reader
        .read_line(&mut line)
        .map_err(|e| format!("read failed: {e}"))?;
    let resp: Value =
        serde_json::from_str(&line).map_err(|e| format!("invalid JSON reply: {e}"))?;
    if resp.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(resp.get("data").cloned().unwrap_or(Value::Null))
    } else {
        let msg = resp
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        Err(msg.to_owned())
    }
}

fn print_usage() {
    println!("szctl — Remote control CLI for the running Sound Zero.app");
    println!();
    println!("Commands:");
    println!(
        "  status [--json]                   Show active device, latency, safety, dropouts, bypass"
    );
    println!("  bypass <on|off|toggle>            Set or toggle global bypass");
    println!(
        "  output-bypass <id> <on|off>       Bypass a single output (e.g. primary, secondary)"
    );
    println!("  device <name-or-uid>              Switch active hardware output device");
    println!(
        "  start <name-or-uid>               Grant consent and start routing to a device (first run)"
    );
    apps_cmd::print_usage();
    println!("  preset list                       List saved chain presets");
    println!("  preset load <name>                Apply preset to primary chain");
    println!("  preset save <name>                Save current primary chain as preset");
    println!("  preset delete <name>              Delete saved preset");
    println!("  diagnostics                       Print full JSON diagnostics report");
    println!(
        "  quit                              Cleanly save state, restore macOS output, and quit app"
    );
    println!(
        "  restart                           Clean quit, relaunch Sound Zero.app, and wait for Active"
    );
}

fn print_human_status(data: &Value) {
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
        .and_then(|x| x.get("late_callbacks"))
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
    if let Some(e) = err {
        println!("Error:    {e}");
    }
}

fn cmd_quit(sock: &Path) -> Result<(), String> {
    if UnixStream::connect(sock).is_err() {
        println!("Sound Zero.app is not running.");
        return Ok(());
    }
    let _ = send_request(sock, &json!({"op": "quit"}))?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if UnixStream::connect(sock).is_err() {
            println!("Sound Zero.app quit cleanly.");
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("Timed out waiting for Sound Zero.app to exit.".to_owned())
}

fn cmd_restart(sock: &Path) -> Result<(), String> {
    if UnixStream::connect(sock).is_ok() {
        cmd_quit(sock)?;
        thread::sleep(Duration::from_millis(250));
    }
    let app = default_app_bundle();
    let st = Command::new("open")
        .arg(&app)
        .status()
        .map_err(|e| format!("failed to launch {}: {e}", app.display()))?;
    if !st.success() {
        return Err(format!("open {} exited with {st}", app.display()));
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
                print_human_status(&data);
                return Ok(());
            }
        }
        thread::sleep(Duration::from_millis(120));
    }
    if let Ok(data) = send_request(sock, &json!({"op": "status"})) {
        print_human_status(&data);
        if let Some(err) = data.get("last_error").and_then(Value::as_str) {
            return Err(format!("restarted with error: {err}"));
        }
        return Ok(());
    }
    Err("Sound Zero.app did not expose control.sock within 6 seconds.".to_owned())
}

fn cmd_bypass(sock: &Path, args: &[String]) -> Result<(), String> {
    let mode = args
        .get(1)
        .map(String::as_str)
        .ok_or_else(|| "Usage: szctl bypass <on|off|toggle>".to_owned())?;
    let want = match mode {
        "on" => true,
        "off" => false,
        "toggle" => {
            let cur = send_request(sock, &json!({"op": "status"}))?;
            !cur.get("state")
                .and_then(|s| s.get("global_bypass"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
        }
        _ => return Err("Expected on | off | toggle".to_owned()),
    };
    let req = json!({"op": "command", "payload": {"cmd": "SetGlobalBypass", "bypassed": want}});
    print_human_status(&send_request(sock, &req)?);
    Ok(())
}

fn cmd_output_bypass(sock: &Path, args: &[String]) -> Result<(), String> {
    let oid = args
        .get(1)
        .ok_or_else(|| "Usage: szctl output-bypass <output_id> <on|off>".to_owned())?;
    let want = match args.get(2).map(String::as_str) {
        Some("on") => true,
        Some("off") => false,
        _ => return Err("Expected on | off".to_owned()),
    };
    let req = json!({
        "op": "command",
        "payload": {"cmd": "SetOutputBypass", "output_id": oid, "bypassed": want}
    });
    print_human_status(&send_request(sock, &req)?);
    Ok(())
}

fn cmd_device(sock: &Path, args: &[String]) -> Result<(), String> {
    let query = args
        .get(1)
        .ok_or_else(|| "Usage: szctl device <name-or-uid>".to_owned())?;
    let uid = resolve_device_uid(sock, query)?;
    let req = json!({"op": "command", "payload": {"cmd": "SelectDevice", "device_uid": uid}});
    print_human_status(&send_request(sock, &req)?);
    Ok(())
}

/// Explicit owner consent (Invariant I5, D15): the same action as the panel's Start button.
fn cmd_start(sock: &Path, args: &[String]) -> Result<(), String> {
    let query = args
        .get(1)
        .ok_or_else(|| "Usage: szctl start <name-or-uid>".to_owned())?;
    let uid = resolve_device_uid(sock, query)?;
    let req = json!({"op": "command", "payload": {
        "cmd": "GrantConsentAndStart", "device_uid": uid, "claim_system_output": true
    }});
    print_human_status(&send_request(sock, &req)?);
    Ok(())
}

fn resolve_device_uid(sock: &Path, query: &str) -> Result<String, String> {
    let cur = send_request(sock, &json!({"op": "status"}))?;
    let q = query.to_lowercase();
    cur.get("devices")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter().find_map(|d| {
                let u = d.get("uid").and_then(Value::as_str)?;
                let n = d.get("name").and_then(Value::as_str).unwrap_or("");
                (u == query || n.to_lowercase().contains(&q)).then(|| u.to_owned())
            })
        })
        .ok_or_else(|| format!("No connected device matching '{query}'"))
}

fn cmd_preset(sock: &Path, args: &[String]) -> Result<(), String> {
    match args.get(1).map(String::as_str) {
        Some("list") => {
            let cur = send_request(sock, &json!({"op": "status"}))?;
            if let Some(arr) = cur
                .get("state")
                .and_then(|s| s.get("presets"))
                .and_then(Value::as_array)
            {
                for p in arr {
                    if let Some(name) = p.get("name").and_then(Value::as_str) {
                        println!("{name}");
                    }
                }
            }
            Ok(())
        }
        Some(action @ ("load" | "save" | "delete")) => {
            let name = args
                .get(2)
                .ok_or_else(|| format!("Usage: szctl preset {action} <name>"))?;
            let payload = match action {
                "load" => {
                    json!({"cmd": "ApplyChainPreset", "name": name, "output_id": "primary"})
                }
                "save" => {
                    json!({"cmd": "SaveChainPreset", "name": name, "output_id": "primary"})
                }
                _ => json!({"cmd": "DeleteChainPreset", "name": name}),
            };
            let _ = send_request(sock, &json!({"op": "command", "payload": payload}))?;
            println!("Preset {action}: '{name}'.");
            Ok(())
        }
        _ => Err("Usage: szctl preset <list|load|save|delete> [name]".to_owned()),
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let sock = default_socket_path();
    let Some(cmd) = args.first().map(String::as_str) else {
        print_usage();
        return Ok(());
    };
    match cmd {
        "status" => {
            let data = send_request(&sock, &json!({"op": "status"}))?;
            if args.get(1).map(String::as_str) == Some("--json") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?
                );
            } else {
                print_human_status(&data);
            }
            Ok(())
        }
        "bypass" => cmd_bypass(&sock, args),
        "output-bypass" => cmd_output_bypass(&sock, args),
        "device" => cmd_device(&sock, args),
        "start" => cmd_start(&sock, args),
        "preset" => cmd_preset(&sock, args),
        "apps" => apps_cmd::cmd_apps(&sock, args),
        "app-volume" => apps_cmd::cmd_app_volume(&sock, args),
        "app-fav" => apps_cmd::cmd_app_fav(&sock, args),
        "diagnostics" => {
            let data = send_request(&sock, &json!({"op": "diagnostics"}))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?
            );
            Ok(())
        }
        "quit" => cmd_quit(&sock),
        "restart" => cmd_restart(&sock),
        _ => {
            print_usage();
            Err(format!("Unknown command: {cmd}"))
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("szctl error: {e}");
            ExitCode::from(1)
        }
    }
}
