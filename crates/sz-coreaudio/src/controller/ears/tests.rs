use super::MediaCommand::{Pause, Play};
use super::Wear::{Disconnected, Unknown, Worn};
use super::*;

/// Music that obeys Pause and Play, an optional game that does not, and the headset.
struct World {
    ears: EarPause,
    activity: AppActivity,
    now: u64,
    music: bool,
    game: bool,
    open: bool,
    sent: Vec<MediaCommand>,
}

impl World {
    fn new(music: bool) -> Self {
        let mut w = Self {
            ears: EarPause::default(),
            activity: AppActivity::default(),
            now: 0,
            music,
            game: false,
            open: true,
            sent: Vec::new(),
        };
        w.wear(Worn(2));
        w.run(2_000);
        w
    }

    fn apply(&mut self, command: Option<MediaCommand>) {
        if let Some(c) = command {
            self.music = c == Play;
            self.sent.push(c);
        }
    }

    fn wear(&mut self, wear: Wear) {
        let c = self.ears.observe(wear, self.open, &self.activity, self.now);
        self.apply(c);
    }

    fn run(&mut self, ms: u64) {
        for _ in 0..ms / 50 {
            self.now += 50;
            if self.music {
                self.activity.heard("music", self.now);
            }
            if self.game {
                self.activity.heard("game", self.now);
            }
            let c = self.ears.step(self.open, &self.activity, self.now);
            self.apply(c);
        }
    }
}

#[test]
fn one_earbud_out_pauses_and_putting_it_back_resumes_even_much_later() {
    for away in [100, 5_000, 600_000] {
        let mut w = World::new(true);
        w.wear(Worn(1));
        assert_eq!(w.sent, [Pause]);
        w.run(away);
        assert_eq!(w.sent, [Pause]);
        w.wear(Worn(2));
        w.run(1_000);
        assert_eq!(w.sent, [Pause, Play], "after {away} ms");
    }
}

#[test]
fn both_earbuds_out_moves_to_the_speakers_and_resumes_only_on_the_headset() {
    let mut w = World::new(true);
    w.wear(Worn(1));
    w.wear(Worn(0));
    w.open = false;
    w.run(4_000);
    w.wear(Worn(1));
    w.run(300);
    assert!(!w.sent.contains(&Play), "never on the speakers");
    w.open = true;
    w.run(100);
    assert_eq!(w.sent, [Pause, Pause, Play]);
}

#[test]
fn after_a_long_break_both_earbuds_have_to_be_back() {
    let mut w = World::new(true);
    w.wear(Worn(0));
    w.run(60_000);
    w.wear(Worn(1));
    w.run(1_000);
    assert_eq!(w.sent, [Pause]);
    w.wear(Worn(2));
    w.run(1_000);
    assert_eq!(w.sent, [Pause, Play]);
}

#[test]
fn nothing_starts_that_was_not_playing() {
    let mut w = World::new(false);
    w.wear(Worn(1));
    w.run(2_000);
    w.wear(Worn(2));
    w.run(6_000);
    assert_eq!(w.sent, [Pause]);

    // A game ignores the pause: Play would start some paused music next to it.
    let mut w = World::new(false);
    w.game = true;
    w.run(1_000);
    w.wear(Worn(1));
    w.run(5_000);
    w.wear(Worn(2));
    w.run(6_000);
    assert_eq!(w.sent, [Pause]);
}

#[test]
fn playback_the_user_started_meanwhile_is_left_alone() {
    let mut w = World::new(true);
    w.wear(Worn(1));
    w.run(5_000);
    w.music = true;
    w.run(3_000);
    w.music = false;
    w.run(3_000);
    w.wear(Worn(2));
    w.run(6_000);
    assert_eq!(w.sent, [Pause]);
}

#[test]
fn a_headset_that_disconnects_pauses_and_never_starts_by_itself() {
    let mut w = World::new(true);
    w.wear(Disconnected);
    w.open = false;
    w.run(3_000);
    w.open = true;
    w.wear(Worn(2));
    w.run(6_000);
    assert_eq!(w.sent, [Pause]);
}

#[test]
fn other_outputs_and_switched_off_ear_detection_do_nothing() {
    let mut w = World::new(true);
    w.wear(Unknown);
    w.wear(Worn(1));
    w.wear(Unknown);
    w.wear(Disconnected);
    assert_eq!(w.sent, []);

    // Sound Zero plays somewhere else: not our pause.
    let mut w = World::new(true);
    w.open = false;
    w.wear(Worn(1));
    w.run(1_000);
    w.wear(Worn(2));
    w.run(6_000);
    assert_eq!(w.sent, []);
}
