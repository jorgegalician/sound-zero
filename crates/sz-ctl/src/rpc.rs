//! Local Unix domain socket transport and structured error handling for `szctl` (Invariant I9).

use serde_json::{Value, json};
use std::env;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone)]
pub(crate) struct CliError {
    pub exit_code: u8,
    pub code: &'static str,
    pub message: String,
    pub details: Option<Value>,
}

impl CliError {
    pub(crate) fn usage(msg: impl Into<String>) -> Self {
        Self {
            exit_code: 1,
            code: "usage_error",
            message: msg.into(),
            details: None,
        }
    }

    pub(crate) fn command(msg: impl Into<String>) -> Self {
        Self {
            exit_code: 1,
            code: "command_failed",
            message: msg.into(),
            details: None,
        }
    }

    pub(crate) fn unavailable(msg: impl Into<String>) -> Self {
        Self {
            exit_code: 2,
            code: "unavailable",
            message: msg.into(),
            details: None,
        }
    }

    pub(crate) fn permission(msg: impl Into<String>) -> Self {
        Self {
            exit_code: 2,
            code: "permission_denied",
            message: msg.into(),
            details: None,
        }
    }

    pub(crate) fn timeout(msg: impl Into<String>, details: Value) -> Self {
        Self {
            exit_code: 3,
            code: "timeout",
            message: msg.into(),
            details: Some(details),
        }
    }
}

impl From<String> for CliError {
    fn from(message: String) -> Self {
        Self::command(message)
    }
}

pub(crate) fn default_socket_path() -> PathBuf {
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

pub(crate) fn send_request(sock: &Path, req: &Value) -> Result<Value, CliError> {
    let mut stream = UnixStream::connect(sock).map_err(|e| match e.kind() {
        ErrorKind::PermissionDenied => CliError::permission(format!(
            "Permission denied opening control socket {} ({e}). Socket is owner-only (0600).",
            sock.display()
        )),
        _ => CliError::unavailable(format!(
            "Cannot connect to Sound Zero.app at {} ({e}). Start Sound Zero.app or pass --socket / SZ_CONTROL_SOCK.",
            sock.display()
        )),
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    writeln!(stream, "{req}").map_err(|e| CliError::unavailable(format!("write failed: {e}")))?;
    stream
        .flush()
        .map_err(|e| CliError::unavailable(format!("flush failed: {e}")))?;

    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    let n = reader
        .read_line(&mut line)
        .map_err(|e| CliError::unavailable(format!("read failed: {e}")))?;
    if n == 0 {
        return Err(CliError::unavailable(
            "Sound Zero closed the control socket before replying (check permissions or app health)."
                .to_owned(),
        ));
    }
    let resp: Value = serde_json::from_str(&line)
        .map_err(|e| CliError::command(format!("invalid JSON reply from app: {e}")))?;
    if resp.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(resp.get("data").cloned().unwrap_or(Value::Null))
    } else {
        let msg = resp
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        Err(CliError::command(msg))
    }
}

pub(crate) fn send_command(sock: &Path, payload: &Value) -> Result<Value, CliError> {
    send_request(sock, &json!({"op": "command", "payload": payload}))
}

pub(crate) fn print_json(val: &Value) -> Result<(), CliError> {
    let text = serde_json::to_string_pretty(val)
        .map_err(|e| CliError::command(format!("JSON encode failed: {e}")))?;
    println!("{text}");
    Ok(())
}
