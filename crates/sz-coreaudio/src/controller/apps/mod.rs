//! Per-app levels for the APPS row: maps the driver's HAL clients to apps, keeps each client's
//! driver gain equal to its app's volume, and lists favourites plus apps heard in the last 10 s
//! (`sz_model::app_list`, D18).
//! Thread: Main thread only.

use super::LiveController;
use crate::clients::{AppIdentity, ClientLevel, app_identity, app_identity_for_id};
use std::collections::HashMap;
use std::time::Instant;
use sz_model::app_list::{AppActivity, is_system_sounds};
use sz_model::{AppState, AppVolume};

/// One app in the APPS row (its clients merged).
#[derive(Debug, Clone, PartialEq)]
pub struct AppLevel {
    pub app_id: String,
    pub name: String,
    pub bundle_path: Option<String>,
    /// What the app plays at after its volume (source peak x gain), for the meter.
    pub peak_left: f32,
    pub peak_right: f32,
    /// Slider position, 0..1 (kept while muted).
    pub volume: f32,
    pub muted: bool,
    /// Emitted audio in the last 2 s (measured before its volume, so a muted app still plays).
    pub playing: bool,
    pub favorite: bool,
}

/// Slider position -> linear gain on an audio taper (squared): half way is about -12 dB.
pub fn app_gain(volume: AppVolume) -> f32 {
    let v = volume.scalar();
    v * v
}

#[derive(Debug, Default)]
pub(crate) struct AppTracker {
    identities: HashMap<i32, Option<AppIdentity>>,
    activity: AppActivity,
    /// Identities of listed apps, so an app stays listed (with its name and icon) after its
    /// last client disconnects. Favourites that never played are looked up by id once.
    known: HashMap<String, Option<AppIdentity>>,
    epoch: Option<Instant>,
    /// Clients (slot, generation) audible at the previous tick, with their app. A client that is
    /// gone by the next tick took its last peaks with its slot, so its app counts as heard until
    /// the client vanished.
    audible_last_tick: Vec<(u32, u32, String)>,
    /// What the last tick measured. Rows are rebuilt from it with the current state, so a
    /// read between ticks (a `control.sock` reply) shows a volume, mute or star just set.
    last: Observed,
}

#[derive(Debug, Default)]
struct Observed {
    /// Apps heard within `LIST_HOLD_MS`, sorted.
    heard: Vec<String>,
    playing: Vec<String>,
    /// Per app: what it played at after its gain, for the meter.
    peaks: HashMap<String, (f32, f32)>,
}

impl AppTracker {
    /// The last tick's list with volume, mute and favourites from `state`, for read-only
    /// snapshots. Names an app starred since that tick through Launch Services.
    pub(crate) fn current(&self, state: &AppState) -> Vec<AppLevel> {
        self.rows(state, app_identity_for_id)
    }

    pub(super) const fn activity(&self) -> &AppActivity {
        &self.activity
    }

    /// Milliseconds on this tracker's monotonic clock.
    pub(super) fn now_ms(&mut self, now: Instant) -> u64 {
        let epoch = *self.epoch.get_or_insert(now);
        u64::try_from(now.saturating_duration_since(epoch).as_millis()).unwrap_or(u64::MAX)
    }

    /// The APPS list from each connected client's source peaks and identity. `resolve` names
    /// a listed app that has no client and was not seen this session (a favourite after launch).
    fn levels(
        &mut self,
        state: &AppState,
        clients: &[(ClientLevel, AppIdentity)],
        now_ms: u64,
        resolve: impl Fn(&str) -> Option<AppIdentity>,
    ) -> Vec<AppLevel> {
        let mut peaks: HashMap<String, (f32, f32)> = HashMap::new();
        for (slot, generation, id) in &self.audible_last_tick {
            let alive = clients
                .iter()
                .any(|(c, _)| c.slot == *slot && c.generation == *generation);
            if !alive {
                self.activity.heard(id, now_ms);
            }
        }
        self.audible_last_tick.clear();
        for (c, ident) in clients {
            let source = c.peak_left.max(c.peak_right);
            self.activity.observe(&ident.app_id, source, now_ms);
            if source > sz_model::app_list::AUDIBLE_FLOOR {
                self.audible_last_tick
                    .push((c.slot, c.generation, ident.app_id.clone()));
            }
            self.known.insert(ident.app_id.clone(), Some(ident.clone()));
            let g = c.applied_gain;
            let p = peaks.entry(ident.app_id.clone()).or_insert((0.0, 0.0));
            *p = (p.0.max(c.peak_left * g), p.1.max(c.peak_right * g));
        }
        let heard = self.activity.listed(&[], now_ms);
        let listed = self.activity.listed(&state.favorite_apps, now_ms);
        self.known.retain(|id, _| listed.contains(id));
        for id in &listed {
            if !self.known.contains_key(id) {
                let ident = resolve(id);
                self.known.insert(id.clone(), ident);
            }
        }
        self.last = Observed {
            playing: heard
                .iter()
                .filter(|id| self.activity.is_playing(id, now_ms))
                .cloned()
                .collect(),
            heard,
            peaks,
        };
        self.rows(state, resolve)
    }

    /// Favourites plus apps heard at the last tick, sorted by name, without system sounds. `resolve` names an app
    /// with no known identity (one starred since the last tick).
    fn rows(
        &self,
        state: &AppState,
        resolve: impl Fn(&str) -> Option<AppIdentity>,
    ) -> Vec<AppLevel> {
        let mut ids: Vec<&String> = self.last.heard.iter().chain(&state.favorite_apps).collect();
        ids.retain(|id| !is_system_sounds(id));
        ids.sort();
        ids.dedup();
        let mut levels: Vec<AppLevel> = ids
            .into_iter()
            .map(|id| {
                let ident = self.known.get(id).cloned().unwrap_or_else(|| resolve(id));
                let (peak_left, peak_right) = self.last.peaks.get(id).copied().unwrap_or_default();
                AppLevel {
                    name: ident
                        .as_ref()
                        .map_or_else(|| id.clone(), |i| i.name.clone()),
                    bundle_path: ident.and_then(|i| i.bundle_path),
                    peak_left,
                    peak_right,
                    volume: state.app_volume(id).scalar(),
                    muted: state.is_app_muted(id),
                    playing: self.last.playing.contains(id),
                    favorite: state.favorite_apps.contains(id),
                    app_id: id.clone(),
                }
            })
            .collect();
        levels.sort_by(|a, b| {
            (a.name.to_lowercase(), &a.app_id).cmp(&(b.name.to_lowercase(), &b.app_id))
        });
        levels
    }
}

impl LiveController {
    /// Reads the client gains and returns the APPS list
    /// (also kept for read-only `control.sock` snapshots).
    pub(super) fn sync_apps(&mut self) -> Vec<AppLevel> {
        let clients = self
            .session
            .as_mut()
            .map(crate::AudioSession::take_clients)
            .unwrap_or_default();
        let tracker = &mut self.apps;
        tracker
            .identities
            .retain(|pid, _| clients.iter().any(|c| c.pid == *pid));
        let mut known = Vec::with_capacity(clients.len());
        for c in clients {
            let ident = tracker
                .identities
                .entry(c.pid)
                .or_insert_with(|| app_identity(c.pid))
                .clone();
            let Some(ident) = ident else {
                tracker.identities.remove(&c.pid);
                continue;
            };
            known.push((c, ident));
        }
        let now_ms = tracker.now_ms(Instant::now());
        tracker.levels(&self.state, &known, now_ms, app_identity_for_id)
    }
}

#[cfg(test)]
mod tests;
