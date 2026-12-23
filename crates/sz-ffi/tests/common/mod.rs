//! Runs the real `szctl` binary against an isolated headless app.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use sz_ffi::SzApp;
use sz_model::AppState;

/// A disposable directory for one app's socket and settings.
pub(crate) struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    pub(crate) fn new() -> Result<Self, String> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        // `/tmp`, because a socket path has to stay under 104 bytes.
        let root = PathBuf::from(format!("/tmp/sz-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        Ok(Self { root })
    }

    pub(crate) fn sock(&self) -> PathBuf {
        self.root.join("control.sock")
    }

    pub(crate) fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }

    /// Runs the app until [`Host::stop`]. It never ticks, so replies cannot rely on a tick.
    pub(crate) fn start(&self, initial: AppState) -> Host {
        let stop = Arc::new(AtomicBool::new(false));
        let (stop_bg, sock, data_dir) = (Arc::clone(&stop), self.sock(), self.data_dir());
        let thread = thread::spawn(move || -> Result<(), String> {
            let mut app =
                SzApp::new_isolated(initial, sock, data_dir).map_err(|e| e.to_string())?;
            while !stop_bg.load(Ordering::Relaxed) {
                app.drain_control();
                thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        });
        Host { stop, thread }
    }

    pub(crate) fn szctl(&self, args: &[&str]) -> Result<Output, String> {
        let bin = szctl_bin();
        if !bin.is_file() {
            return Err(format!("szctl binary not found at {}", bin.display()));
        }
        Command::new(bin)
            .arg("--socket")
            .arg(self.sock())
            .args(args)
            .output()
            .map_err(|e| format!("failed to run szctl: {e}"))
    }

    /// Runs a command that must succeed.
    pub(crate) fn ok(&self, args: &[&str]) -> Result<(), String> {
        let out = self.szctl(args)?;
        if out.status.success() {
            return Ok(());
        }
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!("szctl {args:?} failed: {err}"))
    }

    /// Runs a command that must succeed and returns its `--json` output.
    pub(crate) fn json(&self, args: &[&str]) -> Result<Value, String> {
        let out = self.szctl(&[&["--json"], args].concat())?;
        let value = parse_json(&out)?;
        if out.status.success() {
            Ok(value)
        } else {
            Err(format!("szctl {args:?} failed: {value}"))
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub(crate) struct Host {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Result<(), String>>,
}

impl Host {
    pub(crate) fn stop(self) -> Result<(), String> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.join().map_err(|_| "the app thread panicked")?
    }
}

pub(crate) fn parse_json(out: &Output) -> Result<Value, String> {
    let text = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(&text).map_err(|e| format!("invalid JSON ({e}): {text}"))
}

fn szctl_bin() -> PathBuf {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let debug = target.join("debug/szctl");
    if debug.is_file() {
        debug
    } else {
        target.join("release/szctl")
    }
}
