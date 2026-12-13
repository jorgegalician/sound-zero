//! Crash-sentinel guard for safe-mode plug-in blocklisting (Invariant I7).
//!
//! - `SafeLoadGuard` writes `loading_plugin.txt` strictly around Main-thread third-party plug-in
//!   calls (`open`, `set_state_bytes`, `open_editor`, `get_state_bytes`) and removes it on `Drop`.
//! - `install_rt_crash_guard` installs an async-signal-safe crash handler (`SIGSEGV`/`SIGBUS`/
//!   `SIGILL`/`SIGFPE`/`SIGABRT`) that writes ONLY the currently executing RT plug-in ID to
//!   `loading_plugin.txt` if a plug-in crashes inside `process_rt`.
//! - Ordinary unclean exits (`kill -9`, Force Quit, power loss, host panic outside plug-in code)
//!   leave no sentinel behind and never blocklist healthy plug-ins.
//!
//! Thread: Main thread for sentinel files and guard installation; wait-free atomic store on Audio.

use crate::ffi::{sz_crash_guard_init, sz_crash_guard_set_rt_plugin};
use std::ffi::{CStr, CString};
use std::fs;
use std::path::{Path, PathBuf};

const SENTINEL_NAME: &str = "loading_plugin.txt";
const LEGACY_ACTIVE_CHAIN_SENTINEL: &str = "active_plugins.txt";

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

/// Removes any leftover legacy `active_plugins.txt` sentinel on startup, sleep, or clean exit.
pub fn clear_active_plugins_sentinel(data_dir: &Path) {
    let _ = fs::remove_file(data_dir.join(LEGACY_ACTIVE_CHAIN_SENTINEL));
}

/// Installs the narrow per-plug-in RT crash handler writing `<data_dir>/loading_plugin.txt`
/// only when a fatal signal fires while a plug-in's `process_rt` is actively executing.
pub fn install_rt_crash_guard(data_dir: &Path) {
    let _ = fs::create_dir_all(data_dir);
    let sentinel = data_dir.join(SENTINEL_NAME);
    if let Ok(c_path) = CString::new(sentinel.to_string_lossy().as_bytes()) {
        unsafe { sz_crash_guard_init(c_path.as_ptr()) };
    }
}

/// Wait-free RAII scope marking which single plug-in is currently executing in `process_rt`.
/// Zero heap allocations, zero locks, zero syscalls (Invariant I2).
pub(crate) struct RtPluginExecGuard;

impl RtPluginExecGuard {
    #[inline]
    pub(crate) fn enter(plugin_id: &CStr) -> Self {
        unsafe { sz_crash_guard_set_rt_plugin(plugin_id.as_ptr()) };
        Self
    }
}

impl Drop for RtPluginExecGuard {
    #[inline]
    fn drop(&mut self) {
        unsafe { sz_crash_guard_set_rt_plugin(core::ptr::null()) };
    }
}

/// RAII sentinel: writes `plugin_id` on creation and removes the file on `Drop` (clean call).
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

        // Legacy active_plugins.txt is cleaned up without triggering blocklisting.
        let _ = fs::write(tmp.join(LEGACY_ACTIVE_CHAIN_SENTINEL), "au:healthy\n");
        clear_active_plugins_sentinel(&tmp);
        assert!(!tmp.join(LEGACY_ACTIVE_CHAIN_SENTINEL).exists());

        let _ = fs::remove_dir_all(&tmp);
    }
}

#[cfg(test)]
mod signal_tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn child_signal_is_attributed_only_to_its_render_thread() -> Result<(), String> {
        if let Some(dir) = std::env::var_os("SZ_TEST_SIGNAL_DIR") {
            install_rt_crash_guard(Path::new(&dir));
            let _guard = RtPluginExecGuard::enter(c"au:test");
            if std::env::var_os("SZ_TEST_OTHER_THREAD").is_some() {
                let _ = std::thread::spawn(|| std::process::abort()).join();
            }
            std::process::abort();
        }
        let dir = std::env::temp_dir().join(format!("sz-signal-{}", std::process::id()));
        for other in [false, true] {
            let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
            cmd.args([
                "--exact",
                "safe_mode::signal_tests::child_signal_is_attributed_only_to_its_render_thread",
            ])
            .env("SZ_TEST_SIGNAL_DIR", &dir)
            .env_remove("SZ_TEST_OTHER_THREAD");
            if other {
                cmd.env("SZ_TEST_OTHER_THREAD", "1");
            }
            let result = cmd.output().map_err(|e| e.to_string())?;
            assert!(!result.status.success());
            assert_eq!(
                take_crashed_plugin_id(&dir).as_deref(),
                (!other).then_some("au:test")
            );
        }
        Ok(())
    }
}
