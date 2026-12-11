//! Per-app (HAL client) levels and gains through the driver's client table, and pid -> app.
//! Thread: Main thread only.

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
    fn sz_ca_session_take_clients(session: *mut RawSession, out: *mut RawClient, max: u32) -> u32;
    fn sz_ca_session_set_client_gain(
        session: *mut RawSession,
        slot: u32,
        generation: u32,
        gain: f32,
    );
    fn sz_ca_app_identity(pid: i32, out: *mut RawAppIdentity) -> bool;
}

/// One connected HAL client: its slot, peaks since the previous read, and the gain it plays at.
#[derive(Debug, Clone, Copy)]
pub struct ClientLevel {
    pub slot: u32,
    pub generation: u32,
    pub pid: i32,
    pub peak_left: f32,
    pub peak_right: f32,
    /// The gain the driver applies to this client now (1 until the app sets one for it).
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
            sz_ca_session_take_clients(self.raw, raw.as_mut_ptr(), sz_protocol::MAX_CLIENTS)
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
                } else {
                    1.0
                },
            })
            .collect()
    }

    /// Sets the gain (0..1, clamped again by the driver) for the client in `slot` while it is
    /// still `generation`.
    pub fn set_client_gain(&mut self, slot: u32, generation: u32, gain: f32) {
        unsafe { sz_ca_session_set_client_gain(self.raw, slot, generation, gain.clamp(0.0, 1.0)) }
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

/// Resolves `pid` to the app it plays for (its responsible process's app bundle).
pub fn app_identity(pid: i32) -> Option<AppIdentity> {
    let mut raw = RawAppIdentity {
        bundle_id: [0; 256],
        name: [0; 128],
        bundle_path: [0; 1024],
    };
    if !unsafe { sz_ca_app_identity(pid, &raw mut raw) } {
        return None;
    }
    let path = text(&raw.bundle_path);
    Some(AppIdentity {
        app_id: text(&raw.bundle_id),
        name: text(&raw.name),
        bundle_path: (!path.is_empty()).then_some(path),
    })
}
