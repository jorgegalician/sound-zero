//! `szctl` — Pure, zero-audio remote control CLI for a running `Sound Zero.app`.
//! Communicates strictly over the local `0600` Unix domain socket (`control.sock`, Invariant I9).
//! Has zero `CoreAudio`, AU/VST3, or HAL driver dependencies (enforced by `check_boundaries.py`).

#![forbid(unsafe_code)]

mod apps_cmd;
mod chain_preset_cmd;
mod device_cmd;
mod input_cmd;
mod routing_cmd;
mod rpc;
mod status;
mod wait_cmd;

use rpc::{CliError, default_socket_path, print_json, send_command, send_request};
use serde_json::{Value, json};
use status::{cmd_quit, cmd_restart, print_human_status};
use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn print_usage() {
    println!("szctl — Remote control CLI for the running Sound Zero.app (zero-audio)");
    println!();
    println!("Global options:");
    println!(
        "  --socket <path>                   Override control.sock path (or set SZ_CONTROL_SOCK)"
    );
    println!("  --json                            Emit machine-readable JSON output");
    println!();
    println!("Commands:");
    println!(
        "  status [--json]                   Show active device, latency, safety, dropouts, bypass"
    );
    println!("  bypass <on|off|toggle>            Set or toggle global bypass");
    println!("  output-bypass <id> <on|off>       Bypass a single output (compatibility alias)");
    println!("  device <name-or-uid>              Switch active hardware output device");
    println!(
        "  start <name-or-uid>               Grant consent and start routing to a device (first run)"
    );
    println!("  mute [on|off|toggle]              Read or toggle hardware output mute");
    apps_cmd::print_usage();
    routing_cmd::print_usage();
    chain_preset_cmd::print_usage();
    device_cmd::print_usage();
    wait_cmd::print_usage();
    println!("  diagnostics                       Print full JSON diagnostics report");
    println!(
        "  quit                              Cleanly save state, restore macOS output, and quit app"
    );
    println!(
        "  restart                           Clean quit, relaunch Sound Zero.app, and wait for Active"
    );
}

fn cmd_bypass(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    let mode = args
        .get(1)
        .map(String::as_str)
        .ok_or_else(|| CliError::usage("Usage: szctl bypass <on|off|toggle>"))?;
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
        _ => return Err(CliError::usage("Expected on | off | toggle")),
    };
    let data = send_command(sock, &json!({"cmd": "SetGlobalBypass", "bypassed": want}))?;
    if json_mode {
        print_json(&data)
    } else {
        print_human_status(&data);
        Ok(())
    }
}

fn cmd_output_bypass(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    let oid = args
        .get(1)
        .ok_or_else(|| CliError::usage("Usage: szctl output-bypass <output_id> <on|off>"))?;
    let want = match args.get(2).map(String::as_str) {
        Some("on") => true,
        Some("off") => false,
        _ => return Err(CliError::usage("Expected on | off")),
    };
    let data = send_command(
        sock,
        &json!({"cmd": "SetOutputBypass", "output_id": oid, "bypassed": want}),
    )?;
    if json_mode {
        print_json(&data)
    } else {
        print_human_status(&data);
        Ok(())
    }
}

fn resolve_device_uid(sock: &Path, query: &str) -> Result<String, CliError> {
    let cur = send_request(sock, &json!({"op": "status"}))?;
    let q = query.to_lowercase();
    let arr = cur
        .get("devices")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    if let Some(uid) = arr.iter().find_map(|d| {
        let u = d.get("uid").and_then(Value::as_str)?;
        (u == query).then(|| u.to_owned())
    }) {
        return Ok(uid);
    }
    let matches: Vec<String> = arr
        .iter()
        .filter_map(|d| {
            let u = d.get("uid").and_then(Value::as_str)?;
            let n = d.get("name").and_then(Value::as_str).unwrap_or("");
            n.to_lowercase().contains(&q).then(|| u.to_owned())
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(CliError::command(format!(
            "No connected device matching '{query}'"
        ))),
        _ => Err(CliError::command(format!(
            "'{query}' matches multiple devices; pass an exact device UID."
        ))),
    }
}

fn cmd_device(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    let query = args
        .get(1)
        .ok_or_else(|| CliError::usage("Usage: szctl device <name-or-uid>"))?;
    let uid = resolve_device_uid(sock, query)?;
    let data = send_command(sock, &json!({"cmd": "SelectDevice", "device_uid": uid}))?;
    if json_mode {
        print_json(&data)
    } else {
        print_human_status(&data);
        Ok(())
    }
}

fn cmd_start(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    let query = args
        .get(1)
        .ok_or_else(|| CliError::usage("Usage: szctl start <name-or-uid>"))?;
    let uid = resolve_device_uid(sock, query)?;
    let data = send_command(
        sock,
        &json!({"cmd": "GrantConsentAndStart", "device_uid": uid, "claim_system_output": true}),
    )?;
    if json_mode {
        print_json(&data)
    } else {
        print_human_status(&data);
        Ok(())
    }
}

fn cmd_mute(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    if let Some(mode) = args.get(1).map(String::as_str) {
        let want = match mode {
            "on" => true,
            "off" => false,
            "toggle" => {
                let cur = send_request(sock, &json!({"op": "status"}))?;
                !cur.get("device_muted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            }
            _ => return Err(CliError::usage("Usage: szctl mute [on|off|toggle]")),
        };
        let data = send_command(sock, &json!({"cmd": "SetDeviceMute", "muted": want}))?;
        return if json_mode {
            print_json(&data)
        } else {
            println!("Mute: {}", if want { "on" } else { "off" });
            Ok(())
        };
    }
    let data = send_request(sock, &json!({"op": "status"}))?;
    let muted = data.get("device_muted").cloned().unwrap_or(Value::Null);
    if json_mode {
        print_json(&json!({"device_muted": muted}))
    } else {
        match muted.as_bool() {
            Some(true) => println!("on"),
            Some(false) => println!("off"),
            None => println!("unavailable"),
        }
        Ok(())
    }
}

fn cmd_volume_or_buffer(
    sock: &Path,
    cmd: &str,
    args: &[String],
    json_mode: bool,
) -> Result<(), CliError> {
    if cmd == "volume" {
        if let Some(raw) = args.get(1) {
            let pct: f64 = raw
                .trim_end_matches('%')
                .parse()
                .ok()
                .filter(|v: &f64| (0.0..=100.0).contains(v))
                .ok_or_else(|| CliError::usage("Usage: szctl volume [0-100]"))?;
            let data = send_command(
                sock,
                &json!({"cmd": "SetDeviceVolume", "scalar": pct / 100.0}),
            )?;
            return if json_mode {
                print_json(&data)
            } else {
                println!("Volume: {pct:.0}%");
                Ok(())
            };
        }
        let data = send_request(sock, &json!({"op": "status"}))?;
        let vol = data.get("device_volume").cloned().unwrap_or(Value::Null);
        return if json_mode {
            print_json(&json!({"device_volume": vol}))
        } else {
            match vol.as_f64() {
                Some(v) => println!("{:.0}%", v * 100.0),
                None => println!("On device (unavailable)"),
            }
            Ok(())
        };
    }
    if let Some(raw) = args.get(1) {
        let frames: u32 = raw
            .parse()
            .map_err(|_| CliError::usage("Usage: szctl buffer [32|64|128|256|512]"))?;
        let data = send_command(sock, &json!({"cmd": "SetBufferFrames", "frames": frames}))?;
        return if json_mode {
            print_json(&data)
        } else {
            println!("Buffer: {frames} samples");
            Ok(())
        };
    }
    let data = send_request(sock, &json!({"op": "status"}))?;
    let buf = data
        .get("state")
        .and_then(|s| s.get("buffer_frames"))
        .cloned()
        .unwrap_or(Value::Null);
    if json_mode {
        print_json(&json!({"buffer_frames": buf}))
    } else {
        println!("{buf} samples");
        Ok(())
    }
}

fn parse_global_flags(raw: &[String]) -> Result<(PathBuf, bool, Vec<String>), CliError> {
    let mut sock = default_socket_path();
    let mut json_mode = false;
    let mut rest = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        match raw.get(i).map(String::as_str) {
            Some("--socket") => {
                let p = raw
                    .get(i + 1)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| CliError::usage("--socket requires a path"))?;
                sock = PathBuf::from(p);
                i += 2;
            }
            Some("--json") => {
                json_mode = true;
                i += 1;
            }
            Some(arg) => {
                rest.push(arg.to_owned());
                i += 1;
            }
            None => break,
        }
    }
    Ok((sock, json_mode, rest))
}

fn run(sock: &Path, json_mode: bool, args: &[String]) -> Result<(), CliError> {
    let Some(cmd) = args.first().map(String::as_str) else {
        print_usage();
        return Ok(());
    };
    match cmd {
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        "capabilities" => print_json(&send_request(sock, &json!({"op": "capabilities"}))?),
        "status" => {
            let data = send_request(sock, &json!({"op": "status"}))?;
            if json_mode {
                print_json(&data)
            } else {
                print_human_status(&data);
                Ok(())
            }
        }
        "state" => {
            let mut data = send_request(sock, &json!({"op": "status"}))?;
            let routes = routing_cmd::normalized_routes(&data);
            if let Some(obj) = data.as_object_mut() {
                obj.insert("routes".to_owned(), Value::Array(routes));
            }
            print_json(&data)
        }
        "devices" => {
            let data = send_request(sock, &json!({"op": "status"}))?;
            let devices = data.get("devices").cloned().unwrap_or_else(|| json!([]));
            if json_mode {
                return print_json(&devices);
            }
            for d in devices.as_array().map_or(&[][..], Vec::as_slice) {
                println!(
                    "{:<32} out={} in={} vol={} uid={}",
                    d.get("name").and_then(Value::as_str).unwrap_or("?"),
                    d.get("output_channels")
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                    d.get("input_channels").and_then(Value::as_u64).unwrap_or(0),
                    d.get("has_volume")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    d.get("uid").and_then(Value::as_str).unwrap_or("?"),
                );
            }
            Ok(())
        }
        "bypass" => cmd_bypass(sock, args, json_mode),
        "output-bypass" => cmd_output_bypass(sock, args, json_mode),
        "device" => cmd_device(sock, args, json_mode),
        "device-preset" => device_cmd::cmd_device_preset(sock, args, json_mode),
        "headphones-hq" => device_cmd::cmd_headphones_hq(sock, args, json_mode),
        "start" => cmd_start(sock, args, json_mode),
        "preset" => chain_preset_cmd::cmd_preset(sock, args, json_mode),
        "apps" => apps_cmd::cmd_apps(sock, args, json_mode),
        "app-volume" => apps_cmd::cmd_app_volume(sock, args, json_mode),
        "app-fav" => apps_cmd::cmd_app_fav(sock, args, json_mode),
        "app-mute" => apps_cmd::cmd_app_mute(sock, args, json_mode),
        "outputs" => routing_cmd::cmd_outputs(sock, json_mode),
        "output" => routing_cmd::cmd_output(sock, args, json_mode),
        "inputs" => input_cmd::cmd_inputs(sock, json_mode),
        "input" => input_cmd::cmd_input(sock, args, json_mode),
        "routes" => routing_cmd::cmd_routes(sock, json_mode),
        "route" => routing_cmd::cmd_route(sock, args, json_mode),
        "chain" => chain_preset_cmd::cmd_chain(sock, args, json_mode),
        "mute" => cmd_mute(sock, args, json_mode),
        "volume" | "buffer" => cmd_volume_or_buffer(sock, cmd, args, json_mode),
        "wait" => wait_cmd::cmd_wait(sock, args, json_mode),
        "diagnostics" => print_json(&send_request(sock, &json!({"op": "diagnostics"}))?),
        "quit" => cmd_quit(sock, json_mode),
        "restart" => cmd_restart(sock, json_mode),
        _ => {
            print_usage();
            Err(CliError::usage(format!("Unknown command: {cmd}")))
        }
    }
}

fn main() -> ExitCode {
    let raw: Vec<String> = env::args().skip(1).collect();
    let json_requested = raw.iter().any(|a| a == "--json");
    let res =
        parse_global_flags(&raw).and_then(|(sock, json_mode, rest)| run(&sock, json_mode, &rest));
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if json_requested {
                let obj = json!({
                    "ok": false,
                    "code": e.code,
                    "error": e.message,
                    "details": e.details,
                });
                println!("{obj}");
            } else {
                eprintln!("szctl error [{}]: {}", e.code, e.message);
            }
            ExitCode::from(e.exit_code)
        }
    }
}
