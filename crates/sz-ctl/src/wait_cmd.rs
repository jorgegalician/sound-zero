//! Bounded wait command for deterministic agent/test synchronization (`szctl wait`).

use crate::rpc::{CliError, print_json, send_request};
use serde_json::{Value, json};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

pub(crate) fn print_usage() {
    println!(
        "  wait --ready | --revision <n> | --field <dot.path> --equals <val> [--timeout-ms <ms>] [--json]"
    );
}

fn lookup_field<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = root;
    for part in path.split('.') {
        cur = if let Ok(idx) = part.parse::<usize>() {
            cur.as_array().and_then(|a| a.get(idx))?
        } else {
            cur.get(part)?
        };
    }
    Some(cur)
}

fn value_matches(actual: Option<&Value>, expected_raw: &str) -> bool {
    let Some(actual) = actual else {
        return expected_raw == "null";
    };
    if let Ok(parsed) = serde_json::from_str::<Value>(expected_raw)
        && actual == &parsed
    {
        return true;
    }
    actual.as_str() == Some(expected_raw)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn cmd_wait(sock: &Path, args: &[String], json_mode: bool) -> Result<(), CliError> {
    let mut ready = false;
    let mut min_revision: Option<u64> = None;
    let mut field: Option<String> = None;
    let mut equals: Option<String> = None;
    let mut timeout_ms: u64 = 5_000;

    let mut i = 1;
    while i < args.len() {
        match args.get(i).map(String::as_str) {
            Some("--ready") => {
                ready = true;
                i += 1;
            }
            Some("--revision") => {
                min_revision = args.get(i + 1).and_then(|v| v.parse::<u64>().ok());
                if min_revision.is_none() {
                    return Err(CliError::usage("--revision requires an integer"));
                }
                i += 2;
            }
            Some("--field") => {
                field = args.get(i + 1).cloned();
                if field.is_none() {
                    return Err(CliError::usage("--field requires a dot path"));
                }
                i += 2;
            }
            Some("--equals") => {
                equals = args.get(i + 1).cloned();
                if equals.is_none() {
                    return Err(CliError::usage("--equals requires a value"));
                }
                i += 2;
            }
            Some("--timeout-ms") => {
                timeout_ms = args
                    .get(i + 1)
                    .and_then(|v| v.parse::<u64>().ok())
                    .filter(|&ms| ms <= 60_000)
                    .ok_or_else(|| {
                        CliError::usage("--timeout-ms must be an integer in 0..=60000")
                    })?;
                i += 2;
            }
            Some("--json") => {
                i += 1;
            }
            Some(other) => return Err(CliError::usage(format!("Unknown wait option: {other}"))),
            None => break,
        }
    }

    if !ready && min_revision.is_none() && field.is_none() {
        return Err(CliError::usage(
            "Usage: szctl wait [--ready | --revision <n> | --field <dot.path> --equals <val>] [--timeout-ms <ms>]",
        ));
    }
    if field.is_some() != equals.is_some() {
        return Err(CliError::usage(
            "--field and --equals must be given together",
        ));
    }

    let started = Instant::now();
    let deadline = started + Duration::from_millis(timeout_ms);
    let mut last_data: Option<Value> = None;
    let mut last_err: Option<String>;

    loop {
        match send_request(sock, &json!({"op": "status"})) {
            Ok(data) => {
                let rev = data.get("revision").and_then(Value::as_u64).unwrap_or(0);
                let rev_ok = min_revision.is_none_or(|want| rev >= want);
                let field_ok = match (&field, &equals) {
                    (Some(f), Some(eq)) => value_matches(lookup_field(&data, f), eq),
                    _ => true,
                };
                if rev_ok && field_ok {
                    let result = json!({
                        "matched": true,
                        "elapsed_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                        "revision": rev,
                        "data": data,
                    });
                    if json_mode {
                        return print_json(&result);
                    }
                    println!(
                        "Matched at revision {rev} in {} ms.",
                        started.elapsed().as_millis()
                    );
                    return Ok(());
                }
                last_data = Some(data);
                last_err = None;
            }
            Err(e) => {
                last_err = Some(e.message);
            }
        }
        if Instant::now() >= deadline {
            let last_rev = last_data
                .as_ref()
                .and_then(|d| d.get("revision"))
                .and_then(Value::as_u64);
            let last_field_val = field
                .as_deref()
                .and_then(|f| last_data.as_ref().and_then(|d| lookup_field(d, f)))
                .cloned();
            return Err(CliError::timeout(
                format!(
                    "Timed out after {timeout_ms} ms waiting for condition (last revision: {last_rev:?}, last value: {last_field_val:?}, last error: {last_err:?})."
                ),
                json!({
                    "timeout_ms": timeout_ms,
                    "expected_revision": min_revision,
                    "expected_field": field,
                    "expected_value": equals,
                    "last_revision": last_rev,
                    "last_value": last_field_val,
                    "last_error": last_err,
                }),
            ));
        }
        thread::sleep(Duration::from_millis(25));
    }
}
