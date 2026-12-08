//! Crash-sentinel guard for safe-mode plug-in blocklisting (Invariant I7).
//! Writes `loading_plugin.txt` before instantiating a third-party plug-in and deletes it once
//! instantiation succeeds. If a plug-in crashes the process mid-load, the next launch calls
//! `take_crashed_plugin_id` and records `Event::RecordPluginCrash`.
//! Thread: Main thread only.

use std::fs;
use std::path::{Path, PathBuf};

const SENTINEL_NAME: &str = "loading_plugin.txt";

/// Checks for a leftover crash sentinel from a previous crashed launch and removes it.
pub fn take_crashed_plugin_id(data_dir: &Path) -> Option<String> {
    let sentinel = data_dir.join(SENTINEL_NAME);
    let content = fs::read_to_string(&sentinel).ok()?;
    let _ = fs::remove_file(&sentinel);
    let trimmed = content.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// RAII sentinel: writes `plugin_id` on creation and removes the file on `Drop` (clean load).
#[derive(Debug)]
pub struct SafeLoadGuard {
    sentinel_path: PathBuf,
}

impl SafeLoadGuard {
    pub fn enter(data_dir: &Path, plugin_id: &str) -> Self {
        let _ = fs::create_dir_all(data_dir);
        let sentinel_path = data_dir.join(SENTINEL_NAME);
        let _ = fs::write(&sentinel_path, plugin_id);
        Self { sentinel_path }
    }
}

impl Drop for SafeLoadGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.sentinel_path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_sentinel_detects_unclean_load_and_clears_on_clean_drop() {
        let tmp = std::env::temp_dir().join("sound-zero-safe-mode-test");
        let _ = fs::remove_dir_all(&tmp);

        // Simulate clean load: guard drops and removes sentinel.
        {
            let _guard = SafeLoadGuard::enter(&tmp, "au:good");
        }
        assert_eq!(take_crashed_plugin_id(&tmp), None);

        // Simulate crash mid-load: leak guard without running Drop.
        let guard = SafeLoadGuard::enter(&tmp, "vst3:crashing-plugin");
        core::mem::forget(guard);
        assert_eq!(
            take_crashed_plugin_id(&tmp),
            Some("vst3:crashing-plugin".to_owned())
        );
        // Consumed once.
        assert_eq!(take_crashed_plugin_id(&tmp), None);
        let _ = fs::remove_dir_all(&tmp);
    }
}
