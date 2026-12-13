//! Per-app (HAL client) levels and gains through the driver's client table, and pid -> app.
//! Main thread for UI snapshots, gain worker for resolving new clients.

use crate::{AudioSession, RawSession};
use core::ffi::c_char;

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
struct RawClient {
    slot: u32,
    generation: u32,
    pid: i32,
    peak_left: f32,
    peak_right: f32,
    gain_generation: u32,
    gain: f32,
}

#[repr(C)]
struct RawAppIdentity {
    bundle_id: [c_char; 256],
    name: [c_char; 128],
    bundle_path: [c_char; 1024],
}

unsafe extern "C" {
    fn sz_ca_session_take_clients(
        session: *mut RawSession,
        out: *mut RawClient,
        max: u32,
        peaks: bool,
    ) -> u32;
    fn sz_ca_session_set_client_gain(
        session: *mut RawSession,
        slot: u32,
        generation: u32,
        gain: f32,
    );
    fn sz_ca_app_identity(pid: i32, out: *mut RawAppIdentity) -> bool;
    fn sz_ca_app_identity_for_bundle_id(bundle_id: *const c_char, out: *mut RawAppIdentity)
    -> bool;
}

/// One connected HAL client: its slot, its own peaks (before its gain) since the previous read,
/// and the gain it plays at.
#[derive(Debug, Clone, Copy)]
pub struct ClientLevel {
    pub slot: u32,
    pub generation: u32,
    pub pid: i32,
    pub peak_left: f32,
    pub peak_right: f32,
    /// Target gain, including the protected startup mute.
    pub applied_gain: f32,
}

/// The app a process plays for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppIdentity {
    /// Bundle id, or `proc:<name>` for a process outside any app bundle.
    pub app_id: String,
    pub name: String,
    pub bundle_path: Option<String>,
}

impl AudioSession {
    /// Connected clients; reading resets their peaks.
    pub fn take_clients(&mut self) -> Vec<ClientLevel> {
        let mut raw = [RawClient::default(); sz_protocol::MAX_CLIENTS as usize];
        let n = unsafe {
            sz_ca_session_take_clients(self.raw, raw.as_mut_ptr(), sz_protocol::MAX_CLIENTS, true)
        };
        raw.iter()
            .take(n as usize)
            .map(|c| ClientLevel {
                slot: c.slot,
                generation: c.generation,
                pid: c.pid,
                peak_left: c.peak_left,
                peak_right: c.peak_right,
                applied_gain: if c.gain_generation == c.generation {
                    c.gain
                } else if self.gains.protected {
                    0.0
                } else {
                    1.0
                },
            })
            .collect()
    }

    pub(crate) fn gains_failed(&self) -> bool {
        self.gains.protected
            && self
                .gains
                .thread
                .as_ref()
                .is_none_or(std::thread::JoinHandle::is_finished)
    }

    pub(crate) fn update_gains(&mut self, state: &sz_model::AppState) {
        let enabled = !state.app_volumes.is_empty();
        self.protect_clients(enabled);
        self.gains.update(self.raw, &state.app_volumes);
    }
}

fn text(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c.to_ne_bytes()[0])
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn empty_identity() -> RawAppIdentity {
    RawAppIdentity {
        bundle_id: [0; 256],
        name: [0; 128],
        bundle_path: [0; 1024],
    }
}

/// Resolves `pid` to the app it plays for (its responsible process's app bundle).
pub fn app_identity(pid: i32) -> Option<AppIdentity> {
    let mut raw = empty_identity();
    if !unsafe { sz_ca_app_identity(pid, &raw mut raw) } {
        return None;
    }
    Some(identity_from(&raw))
}

/// The identity behind an app id (as `app_identity` makes them) without a running process: a
/// favourite listed before it plays. Bundle ids go through Launch Services; `None` if the app is
/// not installed.
pub fn app_identity_for_id(app_id: &str) -> Option<AppIdentity> {
    if let Some(name) = app_id.strip_prefix("proc:") {
        return Some(AppIdentity {
            app_id: app_id.to_owned(),
            name: name.to_owned(),
            bundle_path: None,
        });
    }
    if let Some(path) = app_id.strip_prefix("path:") {
        let file = path.rsplit('/').next().unwrap_or(path);
        return Some(AppIdentity {
            app_id: app_id.to_owned(),
            name: file.strip_suffix(".app").unwrap_or(file).to_owned(),
            bundle_path: Some(path.to_owned()),
        });
    }
    let id = std::ffi::CString::new(app_id).ok()?;
    let mut raw = empty_identity();
    if !unsafe { sz_ca_app_identity_for_bundle_id(id.as_ptr(), &raw mut raw) } {
        return None;
    }
    Some(identity_from(&raw))
}

fn identity_from(raw: &RawAppIdentity) -> AppIdentity {
    let path = text(&raw.bundle_path);
    AppIdentity {
        app_id: text(&raw.bundle_id),
        name: text(&raw.name),
        bundle_path: (!path.is_empty()).then_some(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favourites_resolve_without_a_running_process() {
        let safari = app_identity_for_id("com.apple.Safari");
        assert!(
            safari
                .as_ref()
                .is_some_and(|s| s.app_id == "com.apple.Safari"
                    && s.name == "Safari"
                    && s.bundle_path
                        .as_deref()
                        .is_some_and(|p| p.ends_with("Safari.app"))),
            "{safari:?}"
        );
        assert_eq!(app_identity_for_id("com.soundzero.no-such-app-ever"), None);
        assert_eq!(app_identity_for_id("bad\0id"), None);
        let proc_id = app_identity_for_id("proc:afplay");
        assert!(proc_id.is_some_and(|p| p.name == "afplay" && p.bundle_path.is_none()));
        let path_id = app_identity_for_id("path:/Applications/Foo Bar.app");
        assert!(path_id.is_some_and(|p| p.name == "Foo Bar"
            && p.bundle_path.as_deref() == Some("/Applications/Foo Bar.app")));
    }
}

// A new HAL client must not wait on a busy SwiftUI main thread for its saved gain.
// The worker owns no session resources. AudioSession joins it before detaching.
type Volumes = std::collections::BTreeMap<String, sz_model::AppVolume>;
#[derive(Default, Debug)]
pub(super) struct GainWorker {
    protected: bool,
    tx: Option<std::sync::mpsc::Sender<Volumes>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
struct ClientTable(*mut RawSession);
// SAFETY: accesses only the stable mapping and atomic client fields, has one gain
// writer, and is joined before the mapping can be unmapped. Never drains peaks.
unsafe impl Send for ClientTable {}
impl ClientTable {
    fn run(self, rx: &std::sync::mpsc::Receiver<Volumes>) {
        use std::sync::mpsc::RecvTimeoutError;
        let mut volumes = Volumes::new();
        let mut clients = [RawClient::default(); sz_protocol::MAX_CLIENTS as usize];
        let mut identities = std::collections::HashMap::new();
        loop {
            let update = if volumes.is_empty() {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                rx.recv_timeout(std::time::Duration::from_millis(10))
            };
            match update {
                Err(RecvTimeoutError::Disconnected) => break,
                Ok(next) => volumes = rx.try_iter().last().unwrap_or(next),
                Err(RecvTimeoutError::Timeout) => {}
            }
            let n = unsafe {
                sz_ca_session_take_clients(
                    self.0,
                    clients.as_mut_ptr(),
                    sz_protocol::MAX_CLIENTS,
                    false,
                )
            };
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
                    unsafe {
                        sz_ca_session_set_client_gain(self.0, c.slot, c.generation, gain);
                    }
                }
            }
        }
    }
}
impl GainWorker {
    fn update(&mut self, raw: *mut RawSession, volumes: &Volumes) {
        self.protected = !volumes.is_empty();
        if self.tx.is_none() && self.protected {
            let (tx, rx) = std::sync::mpsc::channel();
            let table = ClientTable(raw);
            if let Ok(handle) = std::thread::Builder::new()
                .name("Sound Zero client gains".to_owned())
                .spawn(move || table.run(&rx))
            {
                self.thread = Some(handle);
                self.tx = Some(tx);
            }
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(volumes.clone());
        }
    }
    pub(super) fn stop(&mut self) {
        self.tx = None;
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}
