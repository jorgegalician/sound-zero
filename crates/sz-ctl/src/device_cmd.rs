//! Device presets and headphone quality subcommands for `szctl`.

use crate::resolve_device_uid;
use crate::rpc::{CliError, print_json, send_command, send_request};
use serde_json::{Value, json};
use std::path::Path;

pub(crate) fn print_usage() {
    for line in [
        "device-preset <device> <name|default|none>  Preset to load when audio moves to a device",
        "headphones-hq [on|off]            Keep a Bluetooth headset's own microphone unused",
    ] {
        println!("  {line}");
    }
}

pub(crate) fn cmd_device_preset(
    sock: &Path,
    args: &[String],
    json_mode: bool,
) -> Result<(), CliError> {
    let usage = "Usage: szctl device-preset <name-or-uid> <preset|default|none>";
    let query = args.get(1).ok_or_else(|| CliError::usage(usage))?;
    let name = args.get(2).ok_or_else(|| CliError::usage(usage))?;
    let uid = resolve_device_uid(sock, query)?;
    let data = send_request(sock, &json!({"op": "status"}))?;
    let device_name = data
        .get("devices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|d| d.get("uid").and_then(Value::as_str) == Some(&uid))
        .and_then(|d| d.get("name").and_then(Value::as_str))
        .unwrap_or(query);
    let preset = match name.as_str() {
        "none" => Value::Null,
        "default" => json!("Default"),
        saved => json!({"Saved": saved}),
    };
    let data = send_command(
        sock,
        &json!({
            "cmd": "SetDevicePreset", "device_uid": uid, "device_name": device_name,
            "preset": preset,
        }),
    )?;
    if json_mode {
        print_json(&data)
    } else {
        println!("Automatic preset for {device_name}: {name}");
        Ok(())
    }
}

pub(crate) fn cmd_headphones_hq(
    sock: &Path,
    args: &[String],
    json_mode: bool,
) -> Result<(), CliError> {
    let data = match args.get(1).map(String::as_str) {
        None => send_request(sock, &json!({"op": "status"}))?,
        Some(mode @ ("on" | "off")) => send_command(
            sock,
            &json!({"cmd": "SetKeepHeadphonesHq", "keep": mode == "on"}),
        )?,
        Some(_) => return Err(CliError::usage("Usage: szctl headphones-hq [on|off]")),
    };
    if json_mode {
        return print_json(&data);
    }
    let on = data
        .pointer("/state/keep_headphones_hq")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    println!("{}", if on { "on" } else { "off" });
    Ok(())
}
