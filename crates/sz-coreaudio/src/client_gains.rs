//! Gives each new HAL client its app's saved gain.
//! Thread: the worker's own. A new client must not wait on a busy `SwiftUI` main thread.
//!
//! The worker sleeps until Core Audio announces a new audio process or Main sends new volumes, then
//! looks often for a moment, because the driver's table gains the client slightly before or after
//! the announcement (D39). The worker owns no session resources: `AudioSession` joins it before
//! detaching.

use crate::RawSession;
use crate::clients::{
    RawClient, app_identity, sz_ca_session_set_client_gain, sz_ca_session_take_clients,
};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Mutex, PoisonError};
use std::thread::{Builder, JoinHandle, Thread, park, park_timeout};
use std::time::{Duration, Instant};

type Volumes = BTreeMap<String, sz_model::AppVolume>;

/// How often to look while a client may be connecting.
const FAST: Duration = Duration::from_millis(10);
/// How long to keep looking that often after the last sign of a change.
const BURST: Duration = Duration::from_secs(2);
/// A new client Core Audio did not announce stays muted at most this long.
const SLOW: Duration = Duration::from_millis(100);

static PROCESS_CHANGES: AtomicU64 = AtomicU64::new(0);
/// The running worker, woken by `processes_changed`.
static WAITING: Mutex<Option<Thread>> = Mutex::new(None);

unsafe extern "C" {
    fn sz_ca_watch_audio_processes(changed: extern "C" fn());
}

extern "C" fn processes_changed() {
    PROCESS_CHANGES.fetch_add(1, Ordering::Release);
    if let Some(worker) = &*WAITING.lock().unwrap_or_else(PoisonError::into_inner) {
        worker.unpark();
    }
}

struct ClientTable(*mut RawSession);
// SAFETY: accesses only the stable mapping and atomic client fields, has one gain
// writer, and is joined before the mapping can be unmapped. Never drains peaks.
unsafe impl Send for ClientTable {}

impl ClientTable {
    fn run(self, rx: &Receiver<Volumes>) {
        let mut volumes: Option<Volumes> = None;
        let mut identities = HashMap::new();
        let mut seen = 0;
        let mut fast_until = Instant::now();
        loop {
            let mut changed = false;
            loop {
                match rx.try_recv() {
                    Ok(next) => (volumes, changed) = (Some(next), true),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            let processes = PROCESS_CHANGES.load(Ordering::Acquire);
            changed |= processes != seen;
            seen = processes;
            // Never write a gain before Main has said which apps are turned down.
            let Some(wanted) = &volumes else {
                park();
                continue;
            };
            changed |= self.apply(wanted, &mut identities);
            if changed {
                fast_until = Instant::now() + BURST;
            }
            if wanted.is_empty() {
                park(); // Nothing to protect.
            } else if Instant::now() < fast_until {
                park_timeout(FAST);
            } else {
                park_timeout(SLOW);
            }
        }
    }

    /// Writes every gain that is missing or out of date. Returns whether there was one.
    fn apply(&self, volumes: &Volumes, identities: &mut HashMap<u32, (u32, String)>) -> bool {
        let mut clients = [RawClient::default(); sz_protocol::MAX_CLIENTS as usize];
        let max = sz_protocol::MAX_CLIENTS;
        let n = unsafe { sz_ca_session_take_clients(self.0, clients.as_mut_ptr(), max, false) };
        let mut wrote = false;
        for c in clients.iter().take(n as usize) {
            let gain = if volumes.is_empty() {
                1.0
            } else {
                let entry = identities.entry(c.slot).or_insert((0, String::new()));
                if entry.0 != c.generation {
                    let Some(id) = app_identity(c.pid) else {
                        continue;
                    };
                    *entry = (c.generation, id.app_id);
                }
                volumes
                    .get(&entry.1)
                    .copied()
                    .map_or(1.0, crate::controller::apps::app_gain)
            };
            if c.gain_generation != c.generation || c.gain.to_bits() != gain.to_bits() {
                unsafe { sz_ca_session_set_client_gain(self.0, c.slot, c.generation, gain) };
                wrote = true;
            }
        }
        wrote
    }
}

#[derive(Default, Debug)]
pub(super) struct GainWorker {
    pub(super) protected: bool,
    tx: Option<Sender<Volumes>>,
    thread: Option<JoinHandle<()>>,
}

impl GainWorker {
    pub(super) fn update(&mut self, raw: *mut RawSession, volumes: &Volumes) {
        self.protected = !volumes.is_empty();
        if self.tx.is_none() && self.protected {
            let (tx, rx) = channel();
            let table = ClientTable(raw);
            if let Ok(handle) = Builder::new()
                .name("Sound Zero client gains".to_owned())
                .spawn(move || table.run(&rx))
            {
                *WAITING.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some(handle.thread().clone());
                unsafe { sz_ca_watch_audio_processes(processes_changed) };
                self.thread = Some(handle);
                self.tx = Some(tx);
            }
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(volumes.clone());
        }
        self.wake();
    }

    fn wake(&self) {
        if let Some(handle) = &self.thread {
            handle.thread().unpark();
        }
    }

    /// Whether the worker is missing although some app is turned down.
    pub(super) fn failed(&self) -> bool {
        self.protected && self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub(super) fn stop(&mut self) {
        self.tx = None;
        self.wake();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The worker sleeps without a timeout when nothing is turned down, so stopping has to wake it;
    /// a missed wake would hang Main for good when the output closes.
    #[test]
    fn stopping_wakes_a_sleeping_worker() {
        let turned_down = Volumes::from([("app".to_owned(), sz_model::AppVolume::SILENT)]);
        for last in [Volumes::new(), turned_down.clone()] {
            for _ in 0..50 {
                let mut worker = GainWorker::default();
                // A null session has no clients.
                worker.update(core::ptr::null_mut(), &turned_down);
                worker.update(core::ptr::null_mut(), &last);
                assert!(!worker.failed());
                std::thread::sleep(Duration::from_millis(1));
                worker.stop();
                assert!(worker.thread.is_none());
            }
        }
    }
}
