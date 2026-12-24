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
fn a_favourite_keeps_its_preselected_volume_when_playback_starts() {
    let mut state = AppState::initial();
    let id = "com.apple.Music";
    state.favorite_apps.push(id.to_owned());
    let mut tracker = AppTracker::default();
    let lookup = |id: &str| Some(ident(id, "Music"));
    let silent = tracker.levels(&state, &[], 0, lookup);
    assert!(matches!(silent.as_slice(), [app] if app.favorite && !app.playing));

    let volume = AppVolume::from_scalar(0.5).unwrap_or(AppVolume::FULL);
    state.app_volumes.insert(id.to_owned(), volume);
    let clients = [(client(10, 0.8, app_gain(volume)), ident(id, "Music"))];
    let playing = tracker.levels(&state, &clients, 100, lookup);
    assert!(
        matches!(playing.as_slice(), [app] if app.favorite && app.playing
        && (app.volume - 0.5).abs() < 1e-6)
    );
}

#[test]
fn apps_merge_clients_and_show_only_playing_or_starred() -> Result<(), String> {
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
    let [safari, zoom] = levels.as_slice() else {
        return Err(format!("{levels:?}"));
    };
    assert!(
        (safari.peak_left - 0.15).abs() < 1e-6,
        "merged clients take the max, after the app's gain"
    );
    assert!(safari.playing && (safari.volume - 0.5).abs() < 1e-6);
    assert!(!zoom.playing && zoom.favorite);
    Ok(())
}

#[test]
fn system_sounds_are_never_listed_even_when_playing_and_starred() {
    let mut state = AppState::initial();
    let id = "proc:systemsoundserverd";
    let clients = [
        (client(10, 0.5, 1.0), ident(id, "systemsoundserverd")),
        (client(11, 0.5, 1.0), ident("com.apple.Safari", "Safari")),
    ];
    let mut t = AppTracker::default();
    assert_eq!(names(&t.levels(&state, &clients, 0, no_lookup)), ["Safari"]);
    state.favorite_apps.push(id.to_owned());
    assert_eq!(names(&t.levels(&state, &clients, 1, no_lookup)), ["Safari"]);
    assert_eq!(names(&t.current(&state)), ["Safari"]);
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
fn a_read_between_ticks_shows_volume_mute_and_star_changes_made_since() -> Result<(), String> {
    let mut state = AppState::initial();
    state.favorite_apps.push("us.zoom.xos".to_owned());
    let mut t = AppTracker::default();
    let clients = [
        (client(10, 0.3, 1.0), ident("com.apple.Safari", "Safari")),
        (client(12, 0.0, 1.0), ident("us.zoom.xos", "zoom.us")),
    ];
    t.levels(&state, &clients, 0, no_lookup);

    // Commands land between ticks: mute and turn down Safari, unstar the silent Zoom,
    // star Music, which has not played.
    state.muted_apps.push("com.apple.Safari".to_owned());
    state.app_volumes.insert(
        "com.apple.Safari".to_owned(),
        AppVolume::from_scalar(0.3).unwrap_or(AppVolume::FULL),
    );
    state.favorite_apps = vec!["com.apple.Music".to_owned()];
    let lookup = |id: &str| (id == "com.apple.Music").then(|| ident(id, "Music"));
    let rows = t.rows(&state, lookup);
    assert_eq!(
        names(&rows),
        ["Music", "Safari"],
        "Zoom unlisted, Music listed"
    );
    let [music, safari] = rows.as_slice() else {
        return Err(format!("{rows:?}"));
    };
    assert!(music.favorite && !music.playing);
    assert!(safari.muted && safari.playing && (safari.volume - 0.3).abs() < 1e-6);
    assert!(
        (safari.peak_left - 0.3).abs() < 1e-6,
        "peaks are the last tick's"
    );
    Ok(())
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
    assert!(app_gain(AppVolume::from_scalar(0.0).unwrap_or(AppVolume::FULL)).abs() < f32::EPSILON);
}
