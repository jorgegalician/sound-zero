//! `state.json` on disk: flushed atomic saves, one previous good copy, and recovery from a damaged
//! file without losing it (D34).
//! Thread: Main thread only.
//!
//! Every message starts with "Settings" so the app can tell it from an audio error.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use sz_model::AppState;
use sz_model::storage::{StorageError, deserialize_and_migrate, serialize_state};

const FILE: &str = "state.json";
const BACKUP: &str = "state.backup.json";

enum OnDisk {
    Missing,
    Good { state: Box<AppState>, raw: Vec<u8> },
    Damaged,
}

/// `Err` means the file must stay untouched: a newer app version wrote it, or it cannot be read.
fn inspect(path: &Path) -> Result<OnDisk, String> {
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(OnDisk::Missing),
        Err(e) => return Err(format!("Settings cannot be read or saved: {e}")),
    };
    let Ok(text) = std::str::from_utf8(&raw) else {
        return Ok(OnDisk::Damaged);
    };
    match deserialize_and_migrate(text) {
        Ok(state) => Ok(OnDisk::Good {
            state: Box::new(state),
            raw,
        }),
        Err(StorageError::UnsupportedSchema(_)) => Err(
            "Settings were saved by a newer version of Sound Zero. Changes will not be saved."
                .to_owned(),
        ),
        Err(StorageError::Parse(_) | StorageError::Domain(_)) => Ok(OnDisk::Damaged),
    }
}

/// Loads the settings at launch, with a message for the user when something went wrong.
pub(crate) fn load_or_recover(dir: &Path) -> (AppState, Option<String>) {
    match inspect(&dir.join(FILE)) {
        Ok(OnDisk::Missing) => (AppState::initial(), None),
        Ok(OnDisk::Good { state, .. }) => (*state, None),
        Ok(OnDisk::Damaged) => {
            let (state, outcome) = match inspect(&dir.join(BACKUP)) {
                Ok(OnDisk::Good { state, .. }) => (*state, "Your previous save was restored"),
                _ => (
                    AppState::initial(),
                    "Sound Zero started with default settings",
                ),
            };
            let message = match replace(dir, &state) {
                Ok(Some(kept)) => format!(
                    "Settings file was damaged. {outcome}. The damaged file was kept as {}.",
                    kept.file_name().unwrap_or_default().to_string_lossy()
                ),
                Ok(None) => format!("Settings file was damaged. {outcome}."),
                Err(e) => e,
            };
            (state, Some(message))
        }
        Err(e) => (AppState::initial(), Some(e)),
    }
}

pub(crate) fn persist_state(dir: &Path, state: &AppState) -> Result<(), String> {
    replace(dir, state).map(|_| ())
}

/// Saves `state`. Returns where a damaged file was kept, if that is what it replaced.
/// `state.json` always exists throughout: it is only ever replaced by a rename.
fn replace(dir: &Path, state: &AppState) -> Result<Option<PathBuf>, String> {
    let failed = |e: std::io::Error| format!("Settings could not be saved: {e}");
    let json = serialize_state(state).map_err(|e| format!("Settings are invalid: {e:?}"))?;
    let dst = dir.join(FILE);
    fs::create_dir_all(dir).map_err(failed)?;
    let kept = match inspect(&dst)? {
        OnDisk::Good { raw, .. } if raw == json.as_bytes() => return Ok(None),
        OnDisk::Good { raw, .. } => {
            write_atomic(&dir.join(BACKUP), &raw).map_err(failed)?;
            None
        }
        OnDisk::Damaged => {
            let millis = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            let kept = dir.join(format!("state.damaged-{millis}.json"));
            fs::copy(&dst, &kept).map_err(failed)?;
            Some(kept)
        }
        OnDisk::Missing => None,
    };
    write_atomic(&dst, json.as_bytes()).map_err(failed)?;
    Ok(kept)
}

/// Flushes the new contents before the rename, so a power cut leaves the old file or the new one,
/// never an empty one.
fn write_atomic(dst: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = dst.with_extension(format!("{}.tmp", std::process::id()));
    let result = fs::File::create(&tmp)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| fs::rename(&tmp, dst));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
#[path = "settings_file_tests.rs"]
mod tests;
