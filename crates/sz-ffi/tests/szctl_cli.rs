//! `szctl` against a running app: exit codes, JSON shapes and the state each command leaves.

mod common;

use common::{Host, Sandbox, parse_json};
use serde_json::{Value, json};
use sz_model::AppState;

fn started() -> Result<(Sandbox, Host), String> {
    let app = Sandbox::new()?;
    let host = app.start(AppState::initial());
    app.ok(&["wait", "--ready", "--timeout-ms", "3000"])?;
    Ok((app, host))
}

/// The `System` cell of `output_id` in `szctl routes`.
fn system_route(app: &Sandbox, output_id: &str) -> Result<Value, String> {
    app.json(&["routes"])?
        .as_array()
        .and_then(|rows| {
            rows.iter().find(|r| {
                r.pointer("/output_id") == Some(&json!(output_id))
                    && r.pointer("/input_id") == Some(&json!("system"))
            })
        })
        .cloned()
        .ok_or_else(|| format!("no System route on {output_id}"))
}

#[test]
fn without_a_running_app_the_exit_code_is_2() -> Result<(), String> {
    let out = Sandbox::new()?.szctl(&["--json", "status"])?;
    assert_eq!(out.status.code(), Some(2));
    let error = parse_json(&out)?;
    assert_eq!(error.pointer("/ok"), Some(&json!(false)));
    assert_eq!(error.pointer("/code"), Some(&json!("unavailable")));
    Ok(())
}

#[test]
fn wait_reports_readiness_and_times_out_with_exit_code_3() -> Result<(), String> {
    let (app, host) = started()?;
    let ready = app.json(&["wait", "--ready", "--timeout-ms", "3000"])?;
    assert_eq!(ready.pointer("/matched"), Some(&json!(true)));
    assert!(
        ready
            .pointer("/revision")
            .and_then(Value::as_u64)
            .is_some_and(|r| r >= 1)
    );

    let late = [
        "--json",
        "wait",
        "--revision",
        "999999",
        "--timeout-ms",
        "120",
    ];
    let out = app.szctl(&late)?;
    assert_eq!(out.status.code(), Some(3));
    let error = parse_json(&out)?;
    assert_eq!(error.pointer("/code"), Some(&json!("timeout")));
    assert_eq!(
        error.pointer("/details/expected_revision"),
        Some(&json!(999_999))
    );
    host.stop()
}

#[test]
fn capabilities_describe_the_protocol_and_its_limits() -> Result<(), String> {
    let (app, host) = started()?;
    let caps = app.json(&["capabilities"])?;
    assert_eq!(caps.pointer("/control_protocol_version"), Some(&json!(2)));
    assert_eq!(caps.pointer("/route_gain/min_db"), Some(&json!(-60)));
    assert_eq!(caps.pointer("/route_gain/max_db"), Some(&json!(0)));
    assert_eq!(
        caps.pointer("/route_gain/supports_mute"),
        Some(&json!(true))
    );
    assert_eq!(caps.pointer("/max_hardware_inputs"), Some(&json!(4)));
    host.stop()
}

#[test]
fn a_mirrored_output_refuses_its_own_route_gains() -> Result<(), String> {
    let (app, host) = started()?;
    app.ok(&["output", "add", "out-phones", "2", "Phones"])?;
    let locked = app.szctl(&["--json", "route", "gain", "out-phones", "system", "-6"])?;
    assert_eq!(locked.status.code(), Some(1));
    let error = parse_json(&locked)?;
    assert!(
        error
            .pointer("/error")
            .and_then(Value::as_str)
            .is_some_and(|e| e.contains("mirrors Main")),
        "{error}"
    );
    host.stop()
}

#[test]
fn a_route_goes_through_gain_mute_disconnect_and_reconnect() -> Result<(), String> {
    let (app, host) = started()?;
    app.ok(&["input", "add", "in-synth", "2", "Synth"])?;
    app.ok(&["output", "add", "out-phones", "2", "Phones"])?;
    app.ok(&["output", "mirror", "out-phones", "off"])?;

    app.ok(&["route", "gain", "out-phones", "system", "-6"])?;
    let attenuated = system_route(&app, "out-phones")?;
    assert_eq!(attenuated.pointer("/status"), Some(&json!("attenuated")));
    assert_eq!(attenuated.pointer("/gain_db"), Some(&json!(-6)));

    let too_low = app.szctl(&["--json", "route", "gain", "out-phones", "system", "-61"])?;
    assert_eq!(too_low.status.code(), Some(1));
    assert_eq!(system_route(&app, "out-phones")?, attenuated, "unchanged");

    app.ok(&["route", "gain", "out-phones", "system", "mute"])?;
    let muted = system_route(&app, "out-phones")?;
    assert_eq!(muted.pointer("/status"), Some(&json!("muted")));
    assert_eq!(muted.pointer("/connected"), Some(&json!(true)));

    app.ok(&["route", "disconnect", "out-phones", "system"])?;
    let disconnected = system_route(&app, "out-phones")?;
    assert_eq!(disconnected.pointer("/connected"), Some(&json!(false)));
    app.ok(&["route", "connect", "out-phones", "system"])?;
    let reconnected = system_route(&app, "out-phones")?;
    assert_eq!(reconnected.pointer("/status"), Some(&json!("unity")));
    assert_eq!(reconnected.pointer("/gain_db"), Some(&json!(0)));
    host.stop()
}

#[test]
fn default_is_a_reserved_preset_that_keeps_the_monitor_mode() -> Result<(), String> {
    let (app, host) = started()?;
    app.ok(&["output", "monitor", "primary", "side"])?;
    let reserved = app.szctl(&["--json", "preset", "save", "Default"])?;
    assert_eq!(reserved.status.code(), Some(1));

    app.ok(&["preset", "default"])?;
    let state = app.json(&["state"])?;
    assert_eq!(
        state.pointer("/state/outputs/0/monitor_mode"),
        Some(&json!("side"))
    );
    host.stop()?;

    let saved = std::fs::read(app.data_dir().join("state.json")).map_err(|e| e.to_string())?;
    let saved: Value = serde_json::from_slice(&saved).map_err(|e| e.to_string())?;
    assert_eq!(
        saved.pointer("/outputs/0/monitor_mode"),
        Some(&json!("side"))
    );
    Ok(())
}

/// The app here never ticks, so a reply built from a list cached at the last tick would miss
/// each of these changes.
#[test]
fn app_command_replies_show_the_change_they_made() -> Result<(), String> {
    let (app, host) = started()?;
    let music = |args: &[&str]| -> Result<Value, String> {
        let reply = app.json(args)?;
        reply
            .pointer("/apps")
            .and_then(Value::as_array)
            .and_then(|apps| {
                apps.iter()
                    .find(|a| a.pointer("/id") == Some(&json!("com.apple.Music")))
            })
            .cloned()
            .ok_or_else(|| format!("{args:?}: Music is not listed in {reply}"))
    };
    let starred = music(&["app-fav", "com.apple.Music", "on"])?;
    assert_eq!(starred.pointer("/favorite"), Some(&json!(true)));
    let muted = music(&["app-mute", "com.apple.Music", "on"])?;
    assert_eq!(muted.pointer("/muted"), Some(&json!(true)));
    let turned_down = music(&["app-volume", "com.apple.Music", "40"])?;
    assert_eq!(turned_down.pointer("/volume"), Some(&json!(0.4)));
    assert_eq!(turned_down.pointer("/muted"), Some(&json!(false)));
    host.stop()
}
