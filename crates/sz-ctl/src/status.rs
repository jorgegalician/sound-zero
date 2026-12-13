//! Read-only status formatting for the CLI.
use serde_json::Value;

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
