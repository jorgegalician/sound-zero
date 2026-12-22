//! Remembers what the isolated scan said about each VST3 bundle, good or bad, so that a bundle
//! which hangs or crashes its scan cannot hold up every graph rebuild (D37).
//! Thread: Main thread only; each scan runs on its own worker thread.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, channel};
use std::thread;
use std::time::{Duration, SystemTime};
use sz_host::PluginDescriptor;

/// How long a scan may run before it counts as failed.
pub(crate) const SCAN_LIMIT: Duration = Duration::from_secs(30);
/// How long Main waits for a new scan. Healthy bundles answer in milliseconds.
const MAIN_WAIT: Duration = Duration::from_secs(2);

type Verdict = Result<Vec<PluginDescriptor>, String>;
/// When the parts of a bundle that an update replaces were last written.
type BundleVersion = [Option<SystemTime>; 3];

#[derive(Debug)]
enum Scan {
    Running(Receiver<Verdict>),
    Done(Verdict),
}

impl Scan {
    /// Stores the answer if a running scan has one. Returns whether it did.
    fn collect(&mut self) -> bool {
        let Self::Running(rx) = self else {
            return false;
        };
        let verdict = match rx.try_recv() {
            Ok(verdict) => verdict,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(no_answer()),
        };
        *self = Self::Done(verdict);
        true
    }
}

#[derive(Debug)]
struct Entry {
    version: BundleVersion,
    scan: Scan,
    /// A plug-in slot asked about this bundle during the current graph build.
    wanted: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Vst3Preflight {
    entries: HashMap<PathBuf, Entry>,
}

impl Vst3Preflight {
    /// The verdict for `bundle`. Only the first call for this version of the bundle starts `scan`
    /// and waits for it; until a slow scan answers, later calls return an error at once.
    pub(crate) fn check(
        &mut self,
        bundle: &Path,
        scan: impl FnOnce() -> Verdict + Send + 'static,
    ) -> Verdict {
        self.check_within(MAIN_WAIT, bundle, scan)
    }

    fn check_within(
        &mut self,
        wait: Duration,
        bundle: &Path,
        scan: impl FnOnce() -> Verdict + Send + 'static,
    ) -> Verdict {
        let version = bundle_version(bundle);
        if self
            .entries
            .get(bundle)
            .is_some_and(|e| e.version != version)
        {
            self.entries.remove(bundle);
        }
        let entry = self
            .entries
            .entry(bundle.to_path_buf())
            .or_insert_with(|| Entry {
                version,
                scan: start(wait, scan),
                wanted: true,
            });
        entry.wanted = true;
        entry.scan.collect();
        match &entry.scan {
            Scan::Done(verdict) => verdict.clone(),
            Scan::Running(_) => Err(format!(
                "{} is slow to check. It loads when the check finishes.",
                bundle.file_stem().unwrap_or_default().to_string_lossy()
            )),
        }
    }

    /// Whether a slow scan has answered since the last call, so the graph should be rebuilt.
    pub(crate) fn collect_late(&mut self) -> bool {
        let mut answered = false;
        for entry in self.entries.values_mut() {
            answered |= entry.scan.collect();
        }
        answered
    }

    pub(crate) fn begin_build(&mut self) {
        for entry in self.entries.values_mut() {
            entry.wanted = false;
        }
    }

    /// Forgets bundles without a good verdict that no slot asked about, so removing a plug-in and
    /// adding it again scans it again. A slot without a live instance asks on every build.
    pub(crate) fn end_build(&mut self) {
        self.entries
            .retain(|_, e| e.wanted || matches!(e.scan, Scan::Done(Ok(_))));
    }
}

fn start(wait: Duration, scan: impl FnOnce() -> Verdict + Send + 'static) -> Scan {
    let (tx, rx) = channel();
    // If the thread cannot start, `tx` is dropped with it and the scan counts as failed.
    let _ = thread::Builder::new()
        .name("sz-vst3-preflight".to_owned())
        .spawn(move || {
            let _ = tx.send(scan());
        });
    match rx.recv_timeout(wait) {
        Ok(verdict) => Scan::Done(verdict),
        Err(RecvTimeoutError::Timeout) => Scan::Running(rx),
        Err(RecvTimeoutError::Disconnected) => Scan::Done(Err(no_answer())),
    }
}

fn no_answer() -> String {
    "The VST3 scan stopped without an answer".to_owned()
}

fn bundle_version(bundle: &Path) -> BundleVersion {
    ["", "Contents/Info.plist", "Contents/MacOS"].map(|part| {
        std::fs::metadata(bundle.join(part))
            .and_then(|m| m.modified())
            .ok()
    })
}

#[cfg(test)]
#[path = "vst3_preflight_tests.rs"]
mod tests;
