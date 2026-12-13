//! Explicit routing, gain, mirror, monitor, pair, chain, volume and buffer subcommands for `szctl`.

use crate::rpc::{CliError, print_json, send_command, send_request};
use serde_json::{Value, json};
use std::path::Path;

pub(crate) fn print_usage() {
    for line in [
        "capabilities [--json]             Print build identity, protocol version and capabilities",
        "state [--json]                    Print full versioned state with normalized route matrix",
        "devices [--json]                  List audio devices, channel pairs and volume capability",
        "outputs [--json]                  List outputs (id, channels, mirror, monitor, bypass, chain)",
        "output add <id> <left_ch> <name> [--independent]  Add secondary output (mirrors Main by default)",
        "output remove <id>                Remove a secondary output",
        "output pair <id> <left_ch>        Change output stereo pair (0-based left channel: 0,2,4...)",
        "output mirror <id> <on|off>       Toggle Mirror main on a secondary output",
        "output bypass <id> <on|off>       Bypass a single output's plug-in chain",
        "output monitor <id> <mode>        Set listening mode: stereo|mono|left|right|side",
        "inputs [--json]                   List inputs (System + hardware inputs)",
        "input add <id> <left_ch> <name>   Add hardware input pair (up to 4)",
        "input remove <id>                 Remove a hardware input",
        "input pair <id> <left_ch>         Change hardware input stereo pair",
        "input bypass <id> <on|off>        Bypass an input's plug-in chain",
        "routes [--json]                   List every input -> output cell (unity|db|muted|disconnected|mirrored)",
        "route connect <out> <in>          Connect source to output at unity (0 dB)",
        "route disconnect <out> <in>       Disconnect source from output",
        "route gain <out> <in> <val>       Set route gain: -60..0 (dB), unity, or mute",
        "volume [0-100]                    Get or set hardware output device volume",
        "buffer [32|64|128|256|512]        Get or set audio buffer size in frames",
    ] {
        println!("  {line}");
    }
}

pub(crate) fn normalized_routes(data: &Value) -> Vec<Value> {
    let Some(state) = data.get("state") else {
        return Vec::new();
    };
    let inputs = state
        .get("inputs")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let outputs = state
        .get("outputs")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut rows = Vec::new();
    for out in outputs {
        let oid = out.get("id").and_then(Value::as_str).unwrap_or("");
        let mirror = out
            .get("mirror_primary")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let sources = out
            .get("sources")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let gains = out.get("source_gains").and_then(Value::as_object);
        for inp in inputs {
            let iid = inp.get("id").and_then(Value::as_str).unwrap_or("");
            let connected = sources.iter().any(|s| s.as_str() == Some(iid));
            let (status, gain_db) = if mirror {
                ("mirrored", Value::Null)
            } else if !connected {
                ("disconnected", Value::Null)
            } else {
                match gains.and_then(|g| g.get(iid)) {
                    None => ("unity", json!(0)),
                    Some(v) if v.as_str() == Some("muted") => ("muted", Value::Null),
                    Some(v) => match v.get("db").and_then(Value::as_i64) {
                        Some(0) | None => ("unity", json!(0)),
                        Some(db) => ("attenuated", json!(db)),
                    },
                }
            };
            rows.push(json!({
                "output_id": oid,
                "input_id": iid,
                "status": status,
                "connected": !mirror && connected,
                "mirrored": mirror,
                "gain_db": gain_db,
            }));
        }
    }
    rows
}

fn parse_bool_flag(raw: Option<&str>, usage: &str) -> Result<bool, CliError> {
    match raw {
        Some("on" | "true") => Ok(true),
        Some("off" | "false") => Ok(false),
        _ => Err(CliError::usage(usage)),
    }
}

fn parse_u16(raw: Option<&str>, usage: &str) -> Result<u16, CliError> {
    raw.and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| CliError::usage(usage))
}

pub(crate) fn cmd_outputs(sock: &Path, json_mode: bool) -> Result<(), CliError> {
    let data = send_request(sock, &json!({"op": "status"}))?;
    let outputs = data
        .get("state")
        .and_then(|s| s.get("outputs"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    if json_mode {
        return print_json(&outputs);
    }
    for o in outputs.as_array().map_or(&[][..], Vec::as_slice) {
        let id = o.get("id").and_then(Value::as_str).unwrap_or("?");
        let name = o.get("name").and_then(Value::as_str).unwrap_or("?");
        let ch = o.get("channels").and_then(Value::as_u64).unwrap_or(0);
        let mirror = o
            .get("mirror_primary")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mode = o
            .get("monitor_mode")
            .and_then(Value::as_str)
            .unwrap_or("stereo");
        let bypass = o.get("bypassed").and_then(Value::as_bool).unwrap_or(false);
        println!(
            "{id:<14} {name:<14} Out {}/{}  mirror={mirror:<5} monitor={mode:<6} bypass={bypass}",
            ch + 1,
            ch + 2
        );
    }
    Ok(())
}

pub(crate) fn cmd_output(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    let sub = args.get(1).map(String::as_str);
    let data = match sub {
        Some("add") => {
            let usage = "Usage: szctl output add <id> <left_ch> <name> [--independent]";
            let id = args.get(2).ok_or_else(|| CliError::usage(usage))?;
            let left = parse_u16(args.get(3).map(String::as_str), usage)?;
            let name = args.get(4).ok_or_else(|| CliError::usage(usage))?;
            let mirror = !args.iter().skip(5).any(|a| a == "--independent");
            send_command(
                sock,
                &json!({
                    "cmd": "AddSecondaryOutput",
                    "id": id,
                    "left_channel": left,
                    "name": name,
                    "mirror_primary": mirror
                }),
            )?
        }
        Some("remove") => {
            let id = args
                .get(2)
                .ok_or_else(|| CliError::usage("Usage: szctl output remove <id>"))?;
            send_command(sock, &json!({"cmd": "RemoveSecondaryOutput", "id": id}))?
        }
        Some("pair") => {
            let usage = "Usage: szctl output pair <id> <left_ch>";
            let id = args.get(2).ok_or_else(|| CliError::usage(usage))?;
            let left = parse_u16(args.get(3).map(String::as_str), usage)?;
            send_command(
                sock,
                &json!({"cmd": "SetOutputChannels", "output_id": id, "left_channel": left}),
            )?
        }
        Some("mirror") => {
            let usage = "Usage: szctl output mirror <id> <on|off>";
            let id = args.get(2).ok_or_else(|| CliError::usage(usage))?;
            let mirror = parse_bool_flag(args.get(3).map(String::as_str), usage)?;
            send_command(
                sock,
                &json!({"cmd": "SetOutputMirror", "output_id": id, "mirror_primary": mirror}),
            )?
        }
        Some("bypass") => {
            let usage = "Usage: szctl output bypass <id> <on|off>";
            let id = args.get(2).ok_or_else(|| CliError::usage(usage))?;
            let bypassed = parse_bool_flag(args.get(3).map(String::as_str), usage)?;
            send_command(
                sock,
                &json!({"cmd": "SetOutputBypass", "output_id": id, "bypassed": bypassed}),
            )?
        }
        Some("monitor") => {
            let usage = "Usage: szctl output monitor <id> <stereo|mono|left|right|side>";
            let id = args.get(2).ok_or_else(|| CliError::usage(usage))?;
            let mode = args
                .get(3)
                .map(|s| s.to_ascii_lowercase())
                .filter(|m| matches!(m.as_str(), "stereo" | "mono" | "left" | "right" | "side"))
                .ok_or_else(|| CliError::usage(usage))?;
            send_command(
                sock,
                &json!({"cmd": "SetOutputMonitorMode", "output_id": id, "mode": mode}),
            )?
        }
        _ => {
            return Err(CliError::usage(
                "Usage: szctl output <add|remove|pair|mirror|bypass|monitor> ...",
            ));
        }
    };
    if json_mode {
        print_json(&data)
    } else {
        println!(
            "OK (revision {})",
            data.get("revision").and_then(Value::as_u64).unwrap_or(0)
        );
        Ok(())
    }
}

pub(crate) fn cmd_inputs(sock: &Path, json_mode: bool) -> Result<(), CliError> {
    let data = send_request(sock, &json!({"op": "status"}))?;
    let inputs = data
        .get("state")
        .and_then(|s| s.get("inputs"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    if json_mode {
        return print_json(&inputs);
    }
    for i in inputs.as_array().map_or(&[][..], Vec::as_slice) {
        let id = i.get("id").and_then(Value::as_str).unwrap_or("?");
        let name = i.get("name").and_then(Value::as_str).unwrap_or("?");
        let bypass = i.get("bypassed").and_then(Value::as_bool).unwrap_or(false);
        let kind = match i.get("kind") {
            Some(v) if v.as_str() == Some("System") => "System".to_owned(),
            Some(v) => {
                let ch = v
                    .get("Hardware")
                    .and_then(|h| h.get("channels"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                format!("In {}/{}", ch + 1, ch + 2)
            }
            None => "?".to_owned(),
        };
        println!("{id:<14} {name:<14} {kind:<8} bypass={bypass}");
    }
    Ok(())
}

pub(crate) fn cmd_input(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    let sub = args.get(1).map(String::as_str);
    let data = match sub {
        Some("add") => {
            let usage = "Usage: szctl input add <id> <left_ch> <name>";
            let id = args.get(2).ok_or_else(|| CliError::usage(usage))?;
            let left = parse_u16(args.get(3).map(String::as_str), usage)?;
            let name = args.get(4).ok_or_else(|| CliError::usage(usage))?;
            send_command(
                sock,
                &json!({"cmd": "AddHardwareInput", "id": id, "left_channel": left, "name": name}),
            )?
        }
        Some("remove") => {
            let id = args
                .get(2)
                .ok_or_else(|| CliError::usage("Usage: szctl input remove <id>"))?;
            send_command(sock, &json!({"cmd": "RemoveInput", "id": id}))?
        }
        Some("pair") => {
            let usage = "Usage: szctl input pair <id> <left_ch>";
            let id = args.get(2).ok_or_else(|| CliError::usage(usage))?;
            let left = parse_u16(args.get(3).map(String::as_str), usage)?;
            send_command(
                sock,
                &json!({"cmd": "SetInputChannels", "input_id": id, "left_channel": left}),
            )?
        }
        Some("bypass") => {
            let usage = "Usage: szctl input bypass <id> <on|off>";
            let id = args.get(2).ok_or_else(|| CliError::usage(usage))?;
            let bypassed = parse_bool_flag(args.get(3).map(String::as_str), usage)?;
            send_command(
                sock,
                &json!({"cmd": "SetInputBypass", "input_id": id, "bypassed": bypassed}),
            )?
        }
        _ => {
            return Err(CliError::usage(
                "Usage: szctl input <add|remove|pair|bypass> ...",
            ));
        }
    };
    if json_mode {
        print_json(&data)
    } else {
        println!(
            "OK (revision {})",
            data.get("revision").and_then(Value::as_u64).unwrap_or(0)
        );
        Ok(())
    }
}

pub(crate) fn cmd_routes(sock: &Path, json_mode: bool) -> Result<(), CliError> {
    let data = send_request(sock, &json!({"op": "status"}))?;
    let rows = normalized_routes(&data);
    if json_mode {
        return print_json(&Value::Array(rows));
    }
    for r in rows {
        let i = r.get("input_id").and_then(Value::as_str).unwrap_or("?");
        let o = r.get("output_id").and_then(Value::as_str).unwrap_or("?");
        let st = r.get("status").and_then(Value::as_str).unwrap_or("?");
        let detail = r
            .get("gain_db")
            .and_then(Value::as_i64)
            .map_or_else(|| st.to_owned(), |db| format!("{db} dB ({st})"));
        println!("{i:<14} -> {o:<14} {detail}");
    }
    Ok(())
}

pub(crate) fn cmd_route(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    let sub = args.get(1).map(String::as_str);
    let data = match sub {
        Some("connect") => {
            let usage = "Usage: szctl route connect <output_id> <input_id>";
            let oid = args.get(2).ok_or_else(|| CliError::usage(usage))?;
            let iid = args.get(3).ok_or_else(|| CliError::usage(usage))?;
            send_command(
                sock,
                &json!({"cmd": "SetOutputSource", "output_id": oid, "input_id": iid, "enabled": true}),
            )?
        }
        Some("disconnect") => {
            let usage = "Usage: szctl route disconnect <output_id> <input_id>";
            let oid = args.get(2).ok_or_else(|| CliError::usage(usage))?;
            let iid = args.get(3).ok_or_else(|| CliError::usage(usage))?;
            send_command(
                sock,
                &json!({"cmd": "SetOutputSource", "output_id": oid, "input_id": iid, "enabled": false}),
            )?
        }
        Some("gain") => {
            let usage = "Usage: szctl route gain <output_id> <input_id> <-60..0|unity|mute>";
            let oid = args.get(2).ok_or_else(|| CliError::usage(usage))?;
            let iid = args.get(3).ok_or_else(|| CliError::usage(usage))?;
            let raw = args
                .get(4)
                .map(String::as_str)
                .ok_or_else(|| CliError::usage(usage))?;
            let gain = match raw.to_ascii_lowercase().as_str() {
                "mute" | "muted" => json!("muted"),
                "unity" | "0" | "0db" => json!({"db": 0}),
                other => {
                    let db: i8 = other
                        .trim_end_matches("db")
                        .parse()
                        .map_err(|_| CliError::usage(usage))?;
                    if !(-60..=0).contains(&db) {
                        return Err(CliError::command(format!(
                            "Route gain {db} dB is out of range (valid: -60..=0 dB or mute)."
                        )));
                    }
                    json!({"db": db})
                }
            };
            send_command(
                sock,
                &json!({"cmd": "SetRouteGain", "output_id": oid, "input_id": iid, "gain": gain}),
            )?
        }
        _ => {
            return Err(CliError::usage(
                "Usage: szctl route <connect|disconnect|gain> ...",
            ));
        }
    };
    if json_mode {
        print_json(&data)
    } else {
        println!(
            "OK (revision {})",
            data.get("revision").and_then(Value::as_u64).unwrap_or(0)
        );
        Ok(())
    }
}
