//! Chain and preset subcommands for `szctl`.

use crate::rpc::{CliError, print_json, send_command, send_request};
use serde_json::{Value, json};
use std::path::Path;

pub(crate) fn print_usage() {
    for line in [
        "chain list <output|input> <id>    Show plug-in slots in a chain",
        "chain toggle <output|input> <id> <idx>  Toggle slot bypass",
        "chain move <output|input> <id> <from> <to>  Reorder plug-in slot",
        "chain remove <output|input> <id> <idx>  Remove plug-in slot",
        "chain clear <output_id>           Clear output chain and chain bypass",
        "preset list [--json]              List saved presets",
        "preset load <name>                Apply preset (device, routing, buffer, chains)",
        "preset default                    Apply protected Default (clears Main chain & bypass)",
        "preset save <name>                Save current full audio config as preset",
        "preset duplicate <src> <dst>      Duplicate a saved preset",
        "preset delete <name>              Delete saved preset",
    ] {
        println!("  {line}");
    }
}

fn parse_usize(raw: Option<&str>, usage: &str) -> Result<usize, CliError> {
    raw.and_then(|s| s.parse::<usize>().ok())
        .ok_or_else(|| CliError::usage(usage))
}

fn owner_json(kind: Option<&str>, id: Option<&String>, usage: &str) -> Result<Value, CliError> {
    let id = id.ok_or_else(|| CliError::usage(usage))?;
    match kind {
        Some("output") => Ok(json!({"Output": id})),
        Some("input") => Ok(json!({"Input": id})),
        _ => Err(CliError::usage(usage)),
    }
}

fn cmd_chain_list(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    let usage = "Usage: szctl chain list <output|input> <id>";
    let kind = args.get(2).map(String::as_str);
    let id = args.get(3).ok_or_else(|| CliError::usage(usage))?;
    let data = send_request(sock, &json!({"op": "status"}))?;
    let section = match kind {
        Some("output") => "outputs",
        Some("input") => "inputs",
        _ => return Err(CliError::usage(usage)),
    };
    let node = data
        .get("state")
        .and_then(|s| s.get(section))
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|n| n.get("id").and_then(Value::as_str) == Some(id))
        })
        .ok_or_else(|| CliError::command(format!("{section} node '{id}' not found.")))?;
    let chain = node.get("chain").cloned().unwrap_or_else(|| json!([]));
    if json_mode {
        return print_json(&json!({
            "owner": owner_json(kind, Some(id), usage)?,
            "bypassed": node.get("bypassed").and_then(Value::as_bool).unwrap_or(false),
            "slots": chain
        }));
    }
    for (idx, slot) in chain
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .enumerate()
    {
        println!(
            "[{idx}] {} ({}) [{}]",
            slot.get("display_name")
                .and_then(Value::as_str)
                .unwrap_or("?"),
            slot.get("format").and_then(Value::as_str).unwrap_or("?"),
            slot.get("status").and_then(Value::as_str).unwrap_or("?")
        );
    }
    Ok(())
}

pub(crate) fn cmd_chain(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    let sub = args.get(1).map(String::as_str);
    match sub {
        Some("list") => cmd_chain_list(sock, args, json_mode),
        Some("toggle") => {
            let usage = "Usage: szctl chain toggle <output|input> <id> <slot_index>";
            let chain = owner_json(args.get(2).map(String::as_str), args.get(3), usage)?;
            let idx = parse_usize(args.get(4).map(String::as_str), usage)?;
            let data = send_command(
                sock,
                &json!({"cmd": "TogglePluginSlotBypass", "chain": chain, "slot_index": idx}),
            )?;
            if json_mode {
                print_json(&data)
            } else {
                println!("OK");
                Ok(())
            }
        }
        Some("move") => {
            let usage = "Usage: szctl chain move <output|input> <id> <from> <to>";
            let chain = owner_json(args.get(2).map(String::as_str), args.get(3), usage)?;
            let from = parse_usize(args.get(4).map(String::as_str), usage)?;
            let to = parse_usize(args.get(5).map(String::as_str), usage)?;
            let data = send_command(
                sock,
                &json!({"cmd": "MovePluginSlot", "chain": chain, "from_index": from, "to_index": to}),
            )?;
            if json_mode {
                print_json(&data)
            } else {
                println!("OK");
                Ok(())
            }
        }
        Some("remove") => {
            let usage = "Usage: szctl chain remove <output|input> <id> <slot_index>";
            let chain = owner_json(args.get(2).map(String::as_str), args.get(3), usage)?;
            let idx = parse_usize(args.get(4).map(String::as_str), usage)?;
            let data = send_command(
                sock,
                &json!({"cmd": "RemovePluginSlot", "chain": chain, "slot_index": idx}),
            )?;
            if json_mode {
                print_json(&data)
            } else {
                println!("OK");
                Ok(())
            }
        }
        Some("clear") => {
            let oid = args
                .get(2)
                .ok_or_else(|| CliError::usage("Usage: szctl chain clear <output_id>"))?;
            let data = send_command(sock, &json!({"cmd": "ClearOutputChain", "output_id": oid}))?;
            if json_mode {
                print_json(&data)
            } else {
                println!("OK");
                Ok(())
            }
        }
        _ => Err(CliError::usage(
            "Usage: szctl chain <list|toggle|move|remove|clear> ...",
        )),
    }
}

pub(crate) fn cmd_preset(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    match args.get(1).map(String::as_str) {
        Some("list") => {
            let cur = send_request(sock, &json!({"op": "status"}))?;
            let presets = cur
                .get("state")
                .and_then(|s| s.get("presets"))
                .cloned()
                .unwrap_or_else(|| json!([]));
            if json_mode {
                return print_json(&presets);
            }
            for p in presets.as_array().map_or(&[][..], Vec::as_slice) {
                if let Some(name) = p.get("name").and_then(Value::as_str) {
                    println!("{name}");
                }
            }
            Ok(())
        }
        Some("default") => {
            let data = send_command(
                sock,
                &json!({"cmd": "ClearOutputChain", "output_id": "primary"}),
            )?;
            if json_mode {
                print_json(&data)
            } else {
                println!("Preset applied: 'Default' (Main chain cleared).");
                Ok(())
            }
        }
        Some("duplicate") => {
            let usage = "Usage: szctl preset duplicate <source_name> <new_name>";
            let src = args.get(2).ok_or_else(|| CliError::usage(usage))?;
            let dst = args.get(3).ok_or_else(|| CliError::usage(usage))?;
            let data = send_command(
                sock,
                &json!({"cmd": "DuplicateChainPreset", "source_name": src, "new_name": dst}),
            )?;
            if json_mode {
                print_json(&data)
            } else {
                println!("Preset duplicated: '{src}' -> '{dst}'.");
                Ok(())
            }
        }
        Some(action @ ("load" | "save" | "delete")) => {
            let name = args
                .get(2)
                .ok_or_else(|| CliError::usage(format!("Usage: szctl preset {action} <name>")))?;
            let payload = match action {
                "load" => json!({"cmd": "ApplyChainPreset", "name": name, "output_id": "primary"}),
                "save" => json!({"cmd": "SaveChainPreset", "name": name}),
                _ => json!({"cmd": "DeleteChainPreset", "name": name}),
            };
            let data = send_command(sock, &payload)?;
            if json_mode {
                print_json(&data)
            } else {
                if action == "load"
                    && let Some(missing_uid) = disconnected_preset_device(&data, name)
                {
                    println!(
                        "Preset load: '{name}' (saved device '{missing_uid}' is disconnected; kept current device)."
                    );
                } else {
                    println!("Preset {action}: '{name}'.");
                }
                Ok(())
            }
        }
        _ => Err(CliError::usage(
            "Usage: szctl preset <list|load|default|save|duplicate|delete> [args]",
        )),
    }
}

fn disconnected_preset_device<'a>(data: &'a Value, preset_name: &str) -> Option<&'a str> {
    let state = data.get("state")?;
    if state.get("consent").and_then(Value::as_str) != Some("Granted") {
        return None;
    }
    let saved_uid = state
        .get("presets")
        .and_then(Value::as_array)?
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some(preset_name))?
        .pointer("/config/selected_device_uid")
        .and_then(Value::as_str)?;
    let selected_uid = state.get("selected_device_uid").and_then(Value::as_str);
    (selected_uid != Some(saved_uid)).then_some(saved_uid)
}

#[cfg(test)]
mod tests {
    use super::disconnected_preset_device;
    use serde_json::json;

    #[test]
    fn reports_disconnected_device_only_when_consent_granted_and_uid_differs() {
        let data = json!({
            "state": {
                "consent": "Granted",
                "selected_device_uid": "BuiltInSpeakerDevice",
                "presets": [
                    { "name": "Babyface", "config": { "selected_device_uid": "BabyfaceProFS" } },
                    { "name": "Speakers", "config": { "selected_device_uid": "BuiltInSpeakerDevice" } },
                    { "name": "HD650", "slots": [] }
                ]
            }
        });
        assert_eq!(
            disconnected_preset_device(&data, "Babyface"),
            Some("BabyfaceProFS")
        );
        assert_eq!(disconnected_preset_device(&data, "Speakers"), None);
        assert_eq!(disconnected_preset_device(&data, "HD650"), None);

        let unclaimed = json!({
            "state": {
                "consent": "Unclaimed",
                "selected_device_uid": null,
                "presets": [
                    { "name": "Babyface", "config": { "selected_device_uid": "BabyfaceProFS" } }
                ]
            }
        });
        assert_eq!(disconnected_preset_device(&unclaimed, "Babyface"), None);
    }
}
