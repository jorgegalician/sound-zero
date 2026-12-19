//! Per-app levels for the APPS row: maps the driver's HAL clients to apps, keeps each client's
//! driver gain equal to its app's volume, and lists favourites plus apps heard in the last 10 s
//! (`sz_model::app_list`, D18).
//! Thread: Main thread only.

use super::LiveController;
use crate::clients::{AppIdentity, ClientLevel, app_identity, app_identity_for_id};
use std::collections::HashMap;
use std::time::Instant;
use sz_model::app_list::AppActivity;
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
    /// The list from the last tick, for read-only snapshots.
    last: Vec<AppLevel>,
}

impl AppTracker {
    pub(crate) fn last(&self) -> &[AppLevel] {
        &self.last
    }

    /// Milliseconds on this tracker's monotonic clock.
    fn now_ms(&mut self, now: Instant) -> u64 {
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
        let mut peaks: HashMap<&str, (f32, f32)> = HashMap::new();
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
            let p = peaks.entry(ident.app_id.as_str()).or_insert((0.0, 0.0));
            *p = (p.0.max(c.peak_left * g), p.1.max(c.peak_right * g));
        }
        let listed = self.activity.listed(&state.favorite_apps, now_ms);
        self.known.retain(|id, _| listed.contains(id));
        let mut levels: Vec<AppLevel> = listed
            .into_iter()
            .map(|id| {
                let ident = self
                    .known
                    .entry(id.clone())
                    .or_insert_with(|| resolve(&id))
                    .clone();
                let (peak_left, peak_right) = peaks.get(id.as_str()).copied().unwrap_or_default();
                AppLevel {
                    name: ident
                        .as_ref()
                        .map_or_else(|| id.clone(), |i| i.name.clone()),
                    bundle_path: ident.and_then(|i| i.bundle_path),
                    peak_left,
                    peak_right,
                    volume: state.app_volume(&id).scalar(),
                    muted: state.is_app_muted(&id),
                    playing: self.activity.is_playing(&id, now_ms),
                    favorite: state.favorite_apps.contains(&id),
                    app_id: id,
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
        let levels = tracker.levels(&self.state, &known, now_ms, app_identity_for_id);
        tracker.last.clone_from(&levels);
        levels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sz_model::app_list::{LIST_HOLD_MS, PLAYING_HOLD_MS};

    fn client(pid: i32, peak: f32, gain: f32) -> ClientLevel {
        ClientLevel {
            slot: 0,
            generation: 1,
            pid,
            peak_left: peak,
            peak_right: peak / 2.0,
            applied_gain: gain,
        }
    }

    fn ident(id: &str, name: &str) -> AppIdentity {
        AppIdentity {
            app_id: id.to_owned(),
            name: name.to_owned(),
            bundle_path: None,
        }
    }

    fn no_lookup(_: &str) -> Option<AppIdentity> {
        None
    }

    fn names(levels: &[AppLevel]) -> Vec<&str> {
        levels.iter().map(|l| l.name.as_str()).collect()
    }

    #[test]
    fn apps_merge_clients_and_show_only_playing_or_starred() {
        let mut state = AppState::initial();
        state.favorite_apps.push("us.zoom.xos".to_owned());
        state.app_volumes.insert(
            "com.apple.Safari".to_owned(),
            AppVolume::from_scalar(0.5).unwrap_or(AppVolume::FULL),
        );
        let mut t = AppTracker::default();
        let clients = [
            (client(10, 0.2, 0.25), ident("com.apple.Safari", "Safari")),
            (client(11, 0.6, 0.25), ident("com.apple.Safari", "Safari")),
            (client(12, 0.0, 1.0), ident("us.zoom.xos", "zoom.us")),
            (client(13, 0.0, 1.0), ident("com.apple.Notes", "Notes")),
        ];
        let levels = t.levels(&state, &clients, 0, no_lookup);
        assert_eq!(
            names(&levels),
            ["Safari", "zoom.us"],
            "silent, unstarred Notes is hidden"
        );
        let (Some(safari), Some(zoom)) = (levels.first(), levels.get(1)) else {
            return;
        };
        assert!(
            (safari.peak_left - 0.15).abs() < 1e-6,
            "merged clients take the max, after the app's gain"
        );
        assert!(safari.playing && (safari.volume - 0.5).abs() < 1e-6);
        assert!(!zoom.playing && zoom.favorite);
    }

    #[test]
    fn a_silent_app_stays_listed_for_ten_seconds_even_after_it_disconnects() {
        let state = AppState::initial();
        let mut t = AppTracker::default();
        let safari = || ident("com.apple.Safari", "Safari");
        assert_eq!(
            names(&t.levels(&state, &[(client(10, 0.3, 1.0), safari())], 0, no_lookup)),
            ["Safari"]
        );
        let quiet = t.levels(
            &state,
            &[(client(10, 0.0, 1.0), safari())],
            PLAYING_HOLD_MS,
            no_lookup,
        );
        assert!(quiet.first().is_some_and(|s| !s.playing), "dims after 2 s");
        // The client leaves (the app closed its stream); the row stays, with its name.
        let gone = t.levels(&state, &[], LIST_HOLD_MS - 1, no_lookup);
        assert_eq!(names(&gone), ["Safari"]);
        assert_eq!(
            names(&t.levels(&state, &[], LIST_HOLD_MS, no_lookup)),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn an_app_that_vanishes_while_playing_is_held_from_when_it_vanished() {
        let state = AppState::initial();
        let mut t = AppTracker::default();
        let music = || (client(30, 0.3, 1.0), ident("com.apple.Music", "Music"));
        assert_eq!(
            names(&t.levels(&state, &[music()], 0, no_lookup)),
            ["Music"]
        );
        // Its process exits between ticks: the slot (and the peaks since tick 0) are gone, but it
        // played until then, so the 10 s run from this tick.
        let at = 500;
        assert!(
            t.levels(&state, &[], at, no_lookup)
                .first()
                .is_some_and(|m| m.playing)
        );
        assert_eq!(
            names(&t.levels(&state, &[], at + LIST_HOLD_MS - 1, no_lookup)),
            ["Music"]
        );
        assert_eq!(
            names(&t.levels(&state, &[], at + LIST_HOLD_MS, no_lookup)),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn one_of_several_streams_vanishing_while_playing_also_holds_from_then() {
        let state = AppState::initial();
        let mut t = AppTracker::default();
        let tab = |slot, peak| {
            let mut c = client(40, peak, 1.0);
            c.slot = slot;
            (c, ident("com.apple.Safari", "Safari"))
        };
        t.levels(&state, &[tab(0, 0.0), tab(1, 0.3)], 0, no_lookup);
        // The playing tab's stream closes; the silent one stays connected.
        t.levels(&state, &[tab(0, 0.0)], 500, no_lookup);
        let held = t.levels(&state, &[tab(0, 0.0)], 500 + LIST_HOLD_MS - 1, no_lookup);
        assert_eq!(names(&held), ["Safari"]);
        let gone = t.levels(&state, &[tab(0, 0.0)], 500 + LIST_HOLD_MS, no_lookup);
        assert_eq!(names(&gone), Vec::<&str>::new());
    }

    #[test]
    fn a_muted_app_that_keeps_playing_stays_listed() {
        let mut state = AppState::initial();
        state.app_volumes.insert(
            "com.spotify.client".to_owned(),
            AppVolume::from_scalar(0.0).unwrap_or(AppVolume::FULL),
        );
        let mut t = AppTracker::default();
        let spotify = || (client(20, 0.4, 0.0), ident("com.spotify.client", "Spotify"));
        for ms in [0, 5_000, 30_000] {
            let l = t.levels(&state, &[spotify()], ms, no_lookup);
            assert!(
                l.first().is_some_and(|s| s.playing && s.peak_left == 0.0),
                "listed and playing at {ms} ms, with a silent meter: {l:?}"
            );
        }
    }

    #[test]
    fn a_muted_app_keeps_its_slider_and_reads_as_muted() {
        let mut state = AppState::initial();
        state.app_volumes.insert(
            "com.spotify.client".to_owned(),
            AppVolume::from_scalar(0.6).unwrap_or(AppVolume::FULL),
        );
        state.muted_apps.push("com.spotify.client".to_owned());
        let mut t = AppTracker::default();
        let spotify = (client(20, 0.4, 0.0), ident("com.spotify.client", "Spotify"));
        let l = t.levels(&state, &[spotify], 0, no_lookup);
        assert!(
            l.first()
                .is_some_and(|s| s.muted && s.playing && (s.volume - 0.6).abs() < 1e-6),
            "{l:?}"
        );
    }

    #[test]
    fn favourites_never_seen_this_session_are_looked_up_by_id() {
        let mut state = AppState::initial();
        state.favorite_apps = vec!["com.apple.Music".to_owned(), "gone.app".to_owned()];
        let mut t = AppTracker::default();
        let lookup = |id: &str| (id == "com.apple.Music").then(|| ident(id, "Music"));
        let l = t.levels(&state, &[], 0, lookup);
        assert_eq!(
            names(&l),
            ["gone.app", "Music"],
            "an uninstalled favourite shows its id"
        );
        assert!(
            l.iter()
                .all(|a| a.favorite && !a.playing && a.peak_left == 0.0)
        );
        state.favorite_apps.clear();
        assert_eq!(
            names(&t.levels(&state, &[], 1, lookup)),
            Vec::<&str>::new(),
            "unstarring removes it"
        );
    }

    #[test]
    fn app_gain_is_an_attenuating_taper() {
        assert!((app_gain(AppVolume::FULL) - 1.0).abs() < f32::EPSILON);
        let half = AppVolume::from_scalar(0.5).unwrap_or(AppVolume::FULL);
        assert!((app_gain(half) - 0.25).abs() < 1e-6);
        assert!(
            app_gain(AppVolume::from_scalar(0.0).unwrap_or(AppVolume::FULL)).abs() < f32::EPSILON
        );
    }
}
