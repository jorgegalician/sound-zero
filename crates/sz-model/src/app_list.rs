//! Per-app volume, and which apps the APPS row lists and which of them read as playing (D14, D18).
//! Thread: Main thread (pure: the caller passes a monotonic clock in milliseconds).
//!
//! The rule, in one line: an app is listed while it is a favourite or for `LIST_HOLD_MS` after
//! the last block in which it emitted audio. "Emitted" is measured on the app's own signal,
//! before its per-app volume, so an app turned down to 0 still counts as playing and stays
//! reachable in the list.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One app's volume in thousandths of full scale (0..=1000). Per-app volume only attenuates: the
/// driver clamps the gain to 0..1 as well (Z3 Proof 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub struct AppVolume(u16);

impl AppVolume {
    pub const FULL: Self = Self(1000);
    pub const SILENT: Self = Self(0);

    /// `None` unless `scalar` is a finite value in 0..=1.
    pub fn from_scalar(scalar: f32) -> Option<Self> {
        if !(0.0..=1.0).contains(&scalar) {
            return None;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Some(Self((scalar * 1000.0).round() as u16))
    }

    pub fn scalar(self) -> f32 {
        f32::from(self.0) / 1000.0
    }
}

impl TryFrom<u16> for AppVolume {
    type Error = &'static str;

    fn try_from(v: u16) -> Result<Self, Self::Error> {
        if v <= 1000 {
            Ok(Self(v))
        } else {
            Err("app volume above full scale")
        }
    }
}

impl From<AppVolume> for u16 {
    fn from(v: AppVolume) -> Self {
        v.0
    }
}

/// Whether `app_id` plays the Mac's own alert sounds instead of being an app. It never appears in
/// the APPS list and always plays at full scale, because a volume could not be undone there.
pub fn is_system_sounds(app_id: &str) -> bool {
    app_id == "proc:systemsoundserverd"
}

impl crate::AppState {
    /// The volume of `app_id`'s slider (full scale unless turned down), whether or not muted.
    pub fn app_volume(&self, app_id: &str) -> AppVolume {
        self.app_volumes
            .get(app_id)
            .copied()
            .unwrap_or(AppVolume::FULL)
    }

    pub fn is_app_muted(&self, app_id: &str) -> bool {
        self.muted_apps.iter().any(|a| a == app_id)
    }

    /// What the driver applies per app: each slider's volume, with muted apps at silence.
    /// Apps not listed play at full scale.
    pub fn driver_app_volumes(&self) -> BTreeMap<String, AppVolume> {
        let mut volumes = self.app_volumes.clone();
        for app_id in &self.muted_apps {
            volumes.insert(app_id.clone(), AppVolume::SILENT);
        }
        volumes.retain(|app_id, _| !is_system_sounds(app_id));
        volumes
    }
}

/// A source peak above this (about -80 dBFS) counts as emitting audio.
pub const AUDIBLE_FLOOR: f32 = 1e-4;
/// An app reads as playing (bright icon) this long after its last audible block.
pub const PLAYING_HOLD_MS: u64 = 2_000;
/// An app that is not a favourite stays listed this long after its last audible block.
pub const LIST_HOLD_MS: u64 = 10_000;

/// When each app last emitted audio. Holds only apps heard within `LIST_HOLD_MS`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AppActivity {
    last_audible_ms: BTreeMap<String, u64>,
}

impl AppActivity {
    /// Records one reading of `app_id`'s source peak (the max since the previous reading).
    /// NaN and peaks at or below `AUDIBLE_FLOOR` are silence.
    pub fn observe(&mut self, app_id: &str, source_peak: f32, now_ms: u64) {
        if source_peak > AUDIBLE_FLOOR {
            self.heard(app_id, now_ms);
        }
    }

    pub fn last_heard(&self, app_id: &str) -> Option<u64> {
        self.last_audible_ms.get(app_id).copied()
    }

    /// Apps that emitted audio at `since_ms` or later, without the Mac's alert sounds.
    pub fn heard_since(&self, since_ms: u64) -> impl Iterator<Item = &str> {
        self.last_audible_ms
            .iter()
            .filter(move |(id, t)| **t >= since_ms && !is_system_sounds(id))
            .map(|(id, _)| id.as_str())
    }

    /// Records that `app_id` emitted audio at `now_ms`. For an app whose stream closed since the
    /// previous reading while it was audible: its last peaks went with the stream, so it counts
    /// as playing until it vanished, never shorter.
    pub fn heard(&mut self, app_id: &str, now_ms: u64) {
        let t = self.last_audible_ms.entry(app_id.to_owned()).or_insert(0);
        *t = (*t).max(now_ms);
    }

    pub fn is_playing(&self, app_id: &str, now_ms: u64) -> bool {
        self.last_audible_ms
            .get(app_id)
            .is_some_and(|t| now_ms.saturating_sub(*t) < PLAYING_HOLD_MS)
    }

    /// The app ids to list now: every favourite plus every app heard within `LIST_HOLD_MS`,
    /// sorted and without duplicates. Also forgets apps whose hold has expired.
    pub fn listed(&mut self, favorites: &[String], now_ms: u64) -> Vec<String> {
        self.last_audible_ms
            .retain(|_, t| now_ms.saturating_sub(*t) < LIST_HOLD_MS);
        let mut ids: Vec<String> = self
            .last_audible_ms
            .keys()
            .chain(favorites)
            .cloned()
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_volume_saved_for_system_sounds_is_not_applied() {
        let mut state = crate::AppState::initial();
        let id = "proc:systemsoundserverd".to_owned();
        state.app_volumes.insert(id.clone(), AppVolume::SILENT);
        state.muted_apps.push(id);
        assert!(state.driver_app_volumes().is_empty());
    }

    fn favs(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn app_volume_is_thousandths_of_full_scale_and_never_above_it() {
        let v = |s| AppVolume::from_scalar(s).map(AppVolume::scalar);
        assert_eq!(v(0.25), Some(0.25));
        assert_eq!(v(0.0), Some(0.0));
        assert_eq!(v(1.0), Some(1.0));
        assert_eq!(AppVolume::from_scalar(0.1234).map(u16::from), Some(123));
        for bad in [1.001, -0.001, f32::NAN, f32::INFINITY] {
            assert_eq!(AppVolume::from_scalar(bad), None, "{bad}");
        }
        assert_eq!(AppVolume::try_from(1000).map(AppVolume::scalar), Ok(1.0));
        assert!(AppVolume::try_from(1001).is_err());
    }

    #[test]
    fn a_silent_app_stays_listed_for_ten_seconds_then_leaves() {
        let mut a = AppActivity::default();
        a.observe("music", 0.5, 1_000);
        a.observe("music", 0.0, 1_500);
        assert!(a.is_playing("music", 2_999));
        assert!(
            !a.is_playing("music", 3_000),
            "dims 2 s after the last sound"
        );
        assert_eq!(a.listed(&[], 10_999), ["music"]);
        assert_eq!(a.listed(&[], 11_000), Vec::<String>::new());
    }

    #[test]
    fn favourites_are_listed_whether_or_not_they_play() {
        let mut a = AppActivity::default();
        assert_eq!(a.listed(&favs(&["zoom"]), 0), ["zoom"]);
        a.observe("zoom", 0.3, 5);
        a.observe("safari", 0.3, 5);
        assert_eq!(a.listed(&favs(&["zoom"]), 6), ["safari", "zoom"]);
        assert_eq!(a.listed(&favs(&["zoom"]), 60_000), ["zoom"]);
    }

    #[test]
    fn noise_floor_and_nan_are_silence() {
        let mut a = AppActivity::default();
        a.observe("x", AUDIBLE_FLOOR, 0);
        a.observe("x", f32::NAN, 0);
        a.observe("x", -1.0, 0);
        assert_eq!(a.listed(&[], 0), Vec::<String>::new());
        a.observe("x", AUDIBLE_FLOOR * 1.01, 0);
        assert_eq!(a.listed(&[], 0), ["x"]);
    }

    const APPS: [&str; 4] = ["a", "b", "c", "d"];

    proptest! {
        /// Against a brute-force reference over the whole history: listed == favourites ∪ apps
        /// with an audible reading less than `LIST_HOLD_MS` ago; playing likewise with
        /// `PLAYING_HOLD_MS`; and playing implies listed.
        #[test]
        fn listing_matches_the_reference_rule(
            steps in proptest::collection::vec(
                (0usize..4, prop_oneof![Just(0.0f32), Just(AUDIBLE_FLOOR), 0.0f32..1.0], 0u64..4_000),
                1..80,
            ),
            fav_mask in 0u8..16,
        ) {
            let favorites: Vec<String> = APPS
                .iter()
                .enumerate()
                .filter(|(i, _)| fav_mask & (1 << i) != 0)
                .map(|(_, s)| (*s).to_owned())
                .collect();
            let mut a = AppActivity::default();
            let mut history: Vec<(usize, f32, u64)> = Vec::new();
            let mut now = 0u64;
            for (app, peak, dt) in steps {
                now += dt;
                let id = APPS.get(app).copied().unwrap_or("a");
                a.observe(id, peak, now);
                history.push((app, peak, now));
                let heard_within = |i: usize, hold: u64| {
                    history.iter().any(|&(h, p, t)| h == i && p > AUDIBLE_FLOOR && now - t < hold)
                };
                for (i, id) in APPS.iter().enumerate() {
                    let playing = a.is_playing(id, now);
                    prop_assert_eq!(playing, heard_within(i, PLAYING_HOLD_MS));
                    prop_assert!(!playing || heard_within(i, LIST_HOLD_MS));
                }
                let mut want: Vec<String> = APPS
                    .iter()
                    .enumerate()
                    .filter(|&(i, id)| heard_within(i, LIST_HOLD_MS) || favorites.iter().any(|f| f == id))
                    .map(|(_, s)| (*s).to_owned())
                    .collect();
                want.sort();
                prop_assert_eq!(a.listed(&favorites, now), want);
            }
        }
    }
}
