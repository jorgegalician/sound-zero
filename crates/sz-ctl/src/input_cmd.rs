//! `szctl input ...`: hardware inputs, their arm switch and the Sound Zero input device.

use crate::routing_cmd::{parse_bool_flag, parse_gain, parse_monitor_mode, parse_u16, print_done};
use crate::rpc::{CliError, print_json, send_command, send_request};
use serde_json::{Value, json};
use std::path::Path;

/// `sz_protocol::INPUT_DEVICE_CHANNELS`; this crate depends on no other.
const INPUT_DEVICE_CHANNELS: u64 = 16;

pub(crate) const USAGE: [&str; 10] = [
    "inputs [--json]                   List inputs (System + hardware inputs)",
    "input add <id> <left_ch> <name> [device]  Add an input pair of the playing interface, or of a device",
    "input device <id> <left_ch> <device>      Move an input to another device's microphone",
    "input remove <id>                 Remove a hardware input",
    "input pair <id> <left_ch>         Change hardware input stereo pair",
    "input bypass <id> <on|off>        Bypass an input's plug-in chain",
    "input arm <id> <on|off>           Arm a hardware input; off makes it silent everywhere",
    "input monitor <id> <mode>         Set listening mode: stereo|mono|left|right|side",
    "input send <id> <val>             Gain into the Sound Zero input: -60..0 (dB), unity, mute, or off",
    "input send-pair <id> <left_ch>    Channels it arrives on in the Sound Zero input, or 'own'",
];

fn sent_to(input: &Value, own_left: u64) -> String {
    let send = input.get("send");
    if send.is_some_and(|s| s.get("gain").is_none_or(Value::is_null)) {
        return "off".to_owned();
    }
    let left = send
        .and_then(|s| s.get("channels"))
        .and_then(Value::as_u64)
        .unwrap_or(own_left);
    if left + 2 > INPUT_DEVICE_CHANNELS {
        return "no-channels".to_owned();
    }
    format!("{}/{}", left + 1, left + 2)
}

/// A connected device with a microphone, by uid or part of its name. A headset is listed twice,
/// once as an output, so devices without inputs do not count.
fn input_device(sock: &Path, query: &str) -> Result<Value, CliError> {
    let data = send_request(sock, &json!({"op": "status"}))?;
    let text = |d: &Value, key: &str| {
        d.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let devices: Vec<Value> = data
        .get("devices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|d| d.get("input_channels").and_then(Value::as_u64) > Some(0))
        .cloned()
        .collect();
    let wanted = query.to_lowercase();
    let found = devices
        .iter()
        .find(|d| text(d, "uid") == query)
        .or_else(|| {
            devices
                .iter()
                .find(|d| text(d, "name").to_lowercase().contains(&wanted))
        });
    let names: Vec<String> = devices.iter().map(|d| text(d, "name")).collect();
    found
        .map(|d| json!({"uid": text(d, "uid"), "name": text(d, "name")}))
        .ok_or_else(|| {
            CliError::usage(format!(
                "No microphone matches '{query}'. Connected: {}",
                names.join(", ")
            ))
        })
}

pub(crate) fn cmd_inputs(sock: &Path, json_mode: bool) -> Result<(), CliError> {
    let data = send_request(sock, &json!({"op": "status"}))?;
    let state = data.get("state");
    let list = |key: &str| {
        state
            .and_then(|s| s.get(key))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let inputs = list("inputs");
    if json_mode {
        return print_json(&Value::Array(inputs));
    }
    let disarmed = list("disarmed_inputs");
    let disarmed_mics = list("disarmed_mics");
    let mics = data.get("mics").and_then(Value::as_array);
    for i in inputs {
        let id = i.get("id").and_then(Value::as_str).unwrap_or("?");
        let name = i.get("name").and_then(Value::as_str).unwrap_or("?");
        let bypass = i.get("bypassed").and_then(Value::as_bool).unwrap_or(false);
        let hardware = i
            .get("kind")
            .and_then(|k| k.get("Hardware"))
            .and_then(|h| h.get("channels"));
        let Some(channels) = hardware else {
            println!("{id:<14} {name:<14} System   bypass={bypass}");
            continue;
        };
        let left = channels.as_u64().unwrap_or(0);
        let device = i.pointer("/device/uid");
        let armed = match device {
            None => !disarmed.contains(channels),
            Some(uid) => !disarmed_mics
                .iter()
                .any(|d| d.get("device_uid") == Some(uid) && d.get("channels") == Some(channels)),
        };
        let kind = format!("In {}/{}", left + 1, left + 2);
        let send = sent_to(&i, left);
        print!("{id:<14} {name:<14} {kind:<8} bypass={bypass:<5} armed={armed:<5} send={send}");
        if let Some(label) = i.pointer("/device/name").and_then(Value::as_str) {
            // Absent while its device is also the one that plays.
            let mic = mics
                .into_iter()
                .flatten()
                .find(|m| m.get("input_id") == i.get("id"));
            let status = mic
                .and_then(|m| m.get("status"))
                .and_then(Value::as_str)
                .unwrap_or("playing-device");
            let delay = mic
                .and_then(|m| m.get("latency_us"))
                .and_then(Value::as_u64);
            let delay = delay.unwrap_or(0) / 1000;
            print!(" device=\"{label}\" mic={status} delay={delay}ms");
        }
        println!();
    }
    Ok(())
}

pub(crate) fn cmd_input(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    const SUBCOMMANDS: &str =
        "Usage: szctl input <add|remove|pair|device|bypass|arm|monitor|send|send-pair> ...";
    let sub = args
        .get(1)
        .map(String::as_str)
        .ok_or_else(|| CliError::usage(SUBCOMMANDS))?;
    let prefix = format!("input {sub} ");
    let usage = USAGE
        .iter()
        .find(|line| line.starts_with(&prefix))
        .map(|line| format!("Usage: szctl {line}"))
        .ok_or_else(|| CliError::usage(SUBCOMMANDS))?;
    let id = args.get(2).ok_or_else(|| CliError::usage(&usage))?;
    let value = args.get(3).map(String::as_str);
    let command = match sub {
        "add" => {
            let left = parse_u16(value, &usage)?;
            let name = args.get(4).ok_or_else(|| CliError::usage(&usage))?;
            let device = args.get(5).map(|d| input_device(sock, d)).transpose()?;
            json!({
                "cmd": "AddHardwareInput", "id": id, "left_channel": left, "name": name,
                "device": device,
            })
        }
        "device" => {
            let left = parse_u16(value, &usage)?;
            let query = args.get(4).ok_or_else(|| CliError::usage(&usage))?;
            let device = input_device(sock, query)?;
            json!({
                "cmd": "SetInputDevice", "input_id": id, "left_channel": left,
                "name": device.get("name"), "device": device,
            })
        }
        "remove" => json!({"cmd": "RemoveInput", "id": id}),
        "pair" => {
            let left = parse_u16(value, &usage)?;
            json!({"cmd": "SetInputChannels", "input_id": id, "left_channel": left})
        }
        "bypass" => {
            let bypassed = parse_bool_flag(value, &usage)?;
            json!({"cmd": "SetInputBypass", "input_id": id, "bypassed": bypassed})
        }
        "arm" => {
            let armed = parse_bool_flag(value, &usage)?;
            json!({"cmd": "SetInputArm", "input_id": id, "armed": armed})
        }
        "monitor" => {
            let mode = parse_monitor_mode(value, &usage)?;
            json!({"cmd": "SetInputMonitorMode", "input_id": id, "mode": mode})
        }
        "send" => {
            let gain = match value {
                Some("off") => Value::Null,
                other => parse_gain(other, &usage)?,
            };
            json!({"cmd": "SetInputSendGain", "input_id": id, "gain": gain})
        }
        _ => {
            let left = match value {
                Some("own") => None,
                other => Some(parse_u16(other, &usage)?),
            };
            json!({"cmd": "SetInputSendChannels", "input_id": id, "left_channel": left})
        }
    };
    print_done(&send_command(sock, &command)?, json_mode)
}
