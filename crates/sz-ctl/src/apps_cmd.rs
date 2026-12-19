//! `szctl apps | app-volume | app-mute | app-fav`: the APPS list (favourites plus apps heard in
//! the last 10 s, D18) and per-app volume, mute and favourites over `control.sock`.

use crate::rpc::{CliError, send_request};
use serde_json::{Value, json};
use std::path::Path;

pub(crate) fn print_usage() {
    for line in [
        "apps [--json]                     List favourite apps and apps heard in the last 10 s",
        "app-volume <app> <0-100>          Set an app's volume (name or bundle id); unmutes it",
        "app-mute <app> <on|off>           Mute or unmute an app (keeps its volume)",
        "app-fav <app> <on|off>            Star or unstar an app (always listed while starred)",
    ] {
        println!("  {line}");
    }
}

fn listed_apps(sock: &Path) -> Result<Vec<Value>, CliError> {
    let cur = send_request(sock, &json!({"op": "status"}))?;
    Ok(cur
        .get("apps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

/// A listed app by exact id, exact name, or a unique name fragment (case-insensitive); else an
/// id-shaped query is taken as-is, so an app can be starred before it plays.
fn resolve_app_id(apps: &[Value], query: &str) -> Result<String, CliError> {
    let id_of = |a: &Value| a.get("id").and_then(Value::as_str).map(str::to_owned);
    let name_of = |a: &Value| {
        a.get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase()
    };
    let q = query.to_lowercase();
    if let Some(a) = apps
        .iter()
        .find(|a| id_of(a).as_deref() == Some(query))
        .or_else(|| apps.iter().find(|a| name_of(a) == q))
    {
        return id_of(a).ok_or_else(|| CliError::command("app without id"));
    }
    let partial: Vec<&Value> = apps.iter().filter(|a| name_of(a).contains(&q)).collect();
    match partial.as_slice() {
        [one] => id_of(one).ok_or_else(|| CliError::command("app without id")),
        [] if query.contains('.') || query.contains(':') => Ok(query.to_owned()),
        [] => Err(CliError::command(format!(
            "No listed app matching '{query}'"
        ))),
        _ => Err(CliError::command(format!(
            "'{query}' matches several apps; use its bundle id"
        ))),
    }
}

fn print_apps(apps: &[Value]) {
    if apps.is_empty() {
        println!("(no favourite apps and none heard in the last 10 s)");
    }
    for a in apps {
        let flag = |k: &str| a.get(k).and_then(Value::as_bool).unwrap_or(false);
        let num = |k: &str| a.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        println!(
            "{} {:<24} {:>4.0}% {} {:<8} {:>6.1} dBFS  {}",
            if flag("favorite") { "*" } else { " " },
            a.get("name").and_then(Value::as_str).unwrap_or("?"),
            num("volume") * 100.0,
            if flag("muted") { "muted" } else { "     " },
            if flag("playing") { "playing" } else { "silent" },
            num("peak_left_dbfs").max(num("peak_right_dbfs")),
            a.get("id").and_then(Value::as_str).unwrap_or("?"),
        );
    }
}

pub(crate) fn cmd_apps(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    let apps = listed_apps(sock)?;
    if json_mode || args.get(1).map(String::as_str) == Some("--json") {
        let out =
            serde_json::to_string_pretty(&apps).map_err(|e| CliError::command(e.to_string()))?;
        println!("{out}");
    } else {
        print_apps(&apps);
    }
    Ok(())
}

pub(crate) fn cmd_app_volume(
    sock: &Path,
    args: &[String],
    json_mode: bool,
) -> Result<(), CliError> {
    let usage = || CliError::usage("Usage: szctl app-volume <app> <0-100>");
    let query = args.get(1).ok_or_else(usage)?;
    let pct: f64 = args
        .get(2)
        .and_then(|v| v.trim_end_matches('%').parse().ok())
        .filter(|v: &f64| (0.0..=100.0).contains(v))
        .ok_or_else(usage)?;
    let id = resolve_app_id(&listed_apps(sock)?, query)?;
    let req = json!({"op": "command", "payload": {
        "cmd": "SetAppVolume", "app_id": id, "volume": pct / 100.0
    }});
    let data = send_request(sock, &req)?;
    if json_mode {
        crate::rpc::print_json(&data)?;
    } else {
        print_apps(
            data.get("apps")
                .and_then(Value::as_array)
                .map_or(&[], Vec::as_slice),
        );
    }
    Ok(())
}

pub(crate) fn cmd_app_fav(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    send_app_switch(sock, args, json_mode, "SetAppFavorite", "favorite")
}

pub(crate) fn cmd_app_mute(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    send_app_switch(sock, args, json_mode, "SetAppMuted", "muted")
}

/// `<verb> <app> <on|off>` -> `{"cmd": cmd, "app_id": .., field: bool}`.
fn send_app_switch(
    sock: &Path,
    args: &[String],
    json_mode: bool,
    cmd: &str,
    field: &str,
) -> Result<(), CliError> {
    let verb = args.first().map_or("", String::as_str);
    let usage = || CliError::usage(format!("Usage: szctl {verb} <app> <on|off>"));
    let query = args.get(1).ok_or_else(usage)?;
    let on = match args.get(2).map(String::as_str) {
        Some("on") => true,
        Some("off") => false,
        _ => return Err(usage()),
    };
    let id = resolve_app_id(&listed_apps(sock)?, query)?;
    let mut payload = serde_json::Map::new();
    payload.insert("cmd".to_owned(), json!(cmd));
    payload.insert("app_id".to_owned(), json!(id));
    payload.insert(field.to_owned(), json!(on));
    let data = send_request(sock, &json!({"op": "command", "payload": payload}))?;
    if json_mode {
        crate::rpc::print_json(&data)?;
    } else {
        print_apps(
            data.get("apps")
                .and_then(Value::as_array)
                .map_or(&[], Vec::as_slice),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_resolve_by_id_name_or_unique_fragment() {
        let apps = vec![
            json!({"id": "com.apple.Safari", "name": "Safari"}),
            json!({"id": "com.apple.Music", "name": "Music"}),
            json!({"id": "com.apple.MusicRecognition", "name": "Music Recognition"}),
        ];
        let r = |q: &str| resolve_app_id(&apps, q).map_err(|e| e.message);
        assert_eq!(r("com.apple.Music"), Ok("com.apple.Music".to_owned()));
        assert_eq!(
            r("music"),
            Ok("com.apple.Music".to_owned()),
            "exact name wins"
        );
        assert_eq!(r("saf"), Ok("com.apple.Safari".to_owned()));
        assert!(r("mus").is_err(), "ambiguous");
        assert_eq!(
            r("us.zoom.xos"),
            Ok("us.zoom.xos".to_owned()),
            "unlisted ids pass through"
        );
        assert!(r("zoom").is_err());
    }
}
