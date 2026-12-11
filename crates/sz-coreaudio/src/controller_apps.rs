//! Per-app levels for the APPS row: maps the driver's HAL clients to apps, keeps each client's
//! driver gain equal to its app's volume, and reports which apps are playing.
//! Thread: Main thread only.

use super::LiveController;
use crate::clients::{AppIdentity, ClientLevel, app_identity};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use sz_model::{AppState, AppVolume};

/// Peaks above about -80 dBFS count as playing.
const PLAYING_FLOOR: f32 = 1e-4;
/// An app stays "playing" this long after its last audible block.
const PLAYING_HOLD: Duration = Duration::from_secs(2);

/// One app in the APPS row (its clients merged).
#[derive(Debug, Clone, PartialEq)]
pub struct AppLevel {
    pub app_id: String,
    pub name: String,
    pub bundle_path: Option<String>,
    pub peak_left: f32,
    pub peak_right: f32,
    /// Slider position, 0..1.
    pub volume: f32,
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
    last_loud: HashMap<String, Instant>,
    /// Every app seen this session, so a starred app stays listed after its last client leaves.
    seen: HashMap<String, AppIdentity>,
}

impl AppTracker {
    /// Merges clients into apps (playing or starred), given each client's identity. Starred apps
    /// seen earlier this session but not connected now are listed silent.
    fn levels(
        &mut self,
        state: &AppState,
        clients: &[(ClientLevel, AppIdentity)],
        now: Instant,
    ) -> Vec<AppLevel> {
        let mut levels: Vec<AppLevel> = Vec::new();
        for (c, ident) in clients {
            if c.peak_left.max(c.peak_right) > PLAYING_FLOOR {
                self.last_loud.insert(ident.app_id.clone(), now);
            }
            if !self.seen.contains_key(&ident.app_id) {
                self.seen.insert(ident.app_id.clone(), ident.clone());
            }
            if let Some(l) = levels.iter_mut().find(|l| l.app_id == ident.app_id) {
                l.peak_left = l.peak_left.max(c.peak_left);
                l.peak_right = l.peak_right.max(c.peak_right);
                continue;
            }
            levels.push(AppLevel {
                app_id: ident.app_id.clone(),
                name: ident.name.clone(),
                bundle_path: ident.bundle_path.clone(),
                peak_left: c.peak_left,
                peak_right: c.peak_right,
                volume: volume_of(state, &ident.app_id).scalar(),
                playing: false,
                favorite: state.favorite_apps.contains(&ident.app_id),
            });
        }
        for id in &state.favorite_apps {
            if let (false, Some(ident)) =
                (levels.iter().any(|l| &l.app_id == id), self.seen.get(id))
            {
                levels.push(AppLevel {
                    app_id: id.clone(),
                    name: ident.name.clone(),
                    bundle_path: ident.bundle_path.clone(),
                    peak_left: 0.0,
                    peak_right: 0.0,
                    volume: volume_of(state, id).scalar(),
                    playing: false,
                    favorite: true,
                });
            }
        }
        self.last_loud
            .retain(|_, t| now.duration_since(*t) < PLAYING_HOLD);
        for l in &mut levels {
            l.playing = self.last_loud.contains_key(&l.app_id);
        }
        levels.retain(|l| l.playing || l.favorite);
        levels.sort_by_key(|l| l.name.to_lowercase());
        levels
    }
}

fn volume_of(state: &AppState, app_id: &str) -> AppVolume {
    state
        .app_volumes
        .get(app_id)
        .copied()
        .unwrap_or(AppVolume::FULL)
}

impl LiveController {
    /// Pushes every connected client's app volume into the driver and returns the APPS list.
    pub(super) fn sync_apps(&mut self) -> Vec<AppLevel> {
        let Some(sess) = self.session.as_mut() else {
            return Vec::new();
        };
        let clients = sess.take_clients();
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
            let Some(ident) = ident else { continue };
            let gain = app_gain(volume_of(&self.state, &ident.app_id));
            if (c.applied_gain - gain).abs() > f32::EPSILON {
                sess.set_client_gain(c.slot, c.generation, gain);
            }
            known.push((c, ident));
        }
        tracker.levels(&self.state, &known, Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(pid: i32, peak: f32) -> ClientLevel {
        ClientLevel {
            slot: 0,
            generation: 1,
            pid,
            peak_left: peak,
            peak_right: peak / 2.0,
            applied_gain: 1.0,
        }
    }

    fn ident(id: &str, name: &str) -> AppIdentity {
        AppIdentity {
            app_id: id.to_owned(),
            name: name.to_owned(),
            bundle_path: None,
        }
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
        let now = Instant::now();
        let clients = [
            (client(10, 0.2), ident("com.apple.Safari", "Safari")),
            (client(11, 0.6), ident("com.apple.Safari", "Safari")),
            (client(12, 0.0), ident("us.zoom.xos", "zoom.us")),
            (client(13, 0.0), ident("com.apple.Notes", "Notes")),
        ];
        let levels = t.levels(&state, &clients, now);
        let names: Vec<&str> = levels.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            names,
            ["Safari", "zoom.us"],
            "silent, unstarred Notes is hidden"
        );
        let (Some(safari), Some(zoom)) = (levels.first(), levels.get(1)) else {
            return;
        };
        assert!(
            (safari.peak_left - 0.6).abs() < 1e-6,
            "merged clients take the max"
        );
        assert!(safari.playing && (safari.volume - 0.5).abs() < 1e-6);
        assert!(!zoom.playing && zoom.favorite);

        // Safari keeps "playing" through a short gap, then drops out once the hold expires.
        // Zoom has no client left, but it is starred and was seen, so it stays listed, silent.
        let quiet = [(client(10, 0.0), ident("com.apple.Safari", "Safari"))];
        assert_eq!(
            t.levels(&state, &quiet, now + Duration::from_millis(500))
                .len(),
            2
        );
        let later = now + PLAYING_HOLD + Duration::from_millis(1);
        let gone = t.levels(&state, &quiet, later);
        assert_eq!(gone.len(), 1);
        assert!(
            gone.first()
                .is_some_and(|z| z.name == "zoom.us" && z.favorite && !z.playing)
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
