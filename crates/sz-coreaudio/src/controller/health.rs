//! Control-thread history, active-playback adaptation and startup watchdog.
use super::{
    AudioSession, DeviceUid, Duration, Instant, LiveController, SafetyOffsetTuner, SessionTelemetry,
};

/// Why a session closes. Every caller must choose, so no reopen path can forget to keep the
/// macOS default output claimed and leak unprocessed audio to the raw device (D30, D31).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Close {
    /// Another session follows at once: keep `Sound Zero` as the default output.
    Reopen,
    /// Audio stops: hand the default output back.
    Release,
}

#[derive(Debug, Default)]
pub(super) struct Health {
    session_id: u64,
    count: u64,
    pub(super) events: Vec<String>,
    previous: SessionTelemetry,
    progress: Option<Instant>,
    rate_mismatch: Option<Instant>,
    callbacks: u64,
    pub(super) claim_failed: bool,
    pub(super) channels: u32,
    cooldown: u64,
    pending_tightening: Option<SafetyOffsetTuner>,
    stopped_since: Option<Instant>,
    pub(super) main_latency: u32,
    pub(super) slot_latency: Vec<crate::plugin_pool::SlotLatency>,
    pub(super) latency_check: Option<Instant>,
}

pub(super) fn key(uid: &DeviceUid, t: &SessionTelemetry) -> String {
    format!("{}@{:.0}/{}", uid.as_str(), t.sample_rate, t.buffer_frames)
}
pub(super) fn remember(
    state: &mut sz_model::AppState,
    uid: Option<&DeviceUid>,
    telemetry: &SessionTelemetry,
    safety_frames: u32,
) {
    use sz_model::reducer::{Event, reduce};
    if let Some(uid) = uid
        && let Ok(device_uid) = DeviceUid::new(key(uid, telemetry))
        && let Ok((next, _)) = reduce(
            state,
            Event::RecordLearnedSafetyOffset {
                device_uid,
                safety_frames,
            },
        )
    {
        *state = next;
    }
}

impl Health {
    pub(super) fn open(&mut self) {
        self.session_id += 1;
        self.progress = Some(Instant::now());
        self.rate_mismatch = None;
        self.callbacks = 0;
        self.cooldown = 0;
        self.pending_tightening = None;
        self.stopped_since = None;
    }
    pub(super) fn wrong_rate(&mut self, t: &SessionTelemetry) -> bool {
        if (t.driver_sample_rate - t.sample_rate).abs() < 1.0 {
            self.rate_mismatch = None;
            return false;
        }
        self.rate_mismatch
            .get_or_insert_with(Instant::now)
            .elapsed()
            >= Duration::from_secs(2)
    }
    pub(super) fn stalled(&mut self, t: &SessionTelemetry) -> bool {
        if t.callbacks != self.callbacks {
            self.progress = Some(Instant::now());
            self.callbacks = t.callbacks;
        }
        self.progress
            .is_some_and(|p| p.elapsed() >= Duration::from_secs(2))
            || (t.callbacks > 10 && t.driver_holding == 0)
    }
    pub(super) fn record(&mut self, events: &[String]) {
        self.count += events.len() as u64;
        self.events.extend_from_slice(events);
        self.events.drain(..self.events.len().saturating_sub(32));
    }
    pub(super) fn tune(
        &mut self,
        tuner: &mut SafetyOffsetTuner,
        t: &SessionTelemetry,
        shortfall: u32,
        clean: u64,
    ) -> Option<u32> {
        if t.driver_io_running != 0 || clean != 0 || shortfall != 0 {
            self.stopped_since = None;
        }
        if t.applied_safety_frames != t.requested_safety_frames {
            return None;
        }
        if !tuner.can_cover(shortfall) {
            // The producer paused. No reserve worth having hides that, so learn nothing (D38).
            return None;
        }
        let before = tuner.current();
        if shortfall > 0 {
            self.pending_tightening = None;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let rate = t.sample_rate as u64;
            self.cooldown = 30 * rate / u64::from(t.buffer_frames.max(1));
            let guard = if t.is_wireless != 0 {
                t.buffer_frames / 2
            } else {
                16
            };
            tuner.widen(shortfall.saturating_add(guard));
        } else if self.cooldown > 0 {
            self.cooldown = self.cooldown.saturating_sub(clean);
        } else if t.is_wireless == 0 {
            // A HAL safety change can stop and restart I/O. Earn reductions during
            // playback, then apply them together only after the client has stopped.
            let candidate = self.pending_tightening.get_or_insert(*tuner);
            for _ in 0..clean.min(256) {
                candidate.on_clean_callback();
            }
            if t.driver_io_running == 0
                && clean == 0
                && self
                    .stopped_since
                    .get_or_insert_with(Instant::now)
                    .elapsed()
                    >= Duration::from_secs(1)
            {
                *tuner = *candidate;
                self.pending_tightening = None;
            }
        }
        (tuner.current() != before).then(|| tuner.current().frames())
    }
    pub(super) fn totals(&self, mut t: SessionTelemetry) -> SessionTelemetry {
        t.session_id = self.session_id;
        t.recovery_count = self.count;
        t.total_missing_frames = self.previous.total_missing_frames + t.silent_frames;
        t.total_invalid_blocks = self.previous.total_invalid_blocks + t.invalid_blocks;
        t.total_deadline_misses = self.previous.total_deadline_misses + t.deadline_misses;
        t.total_output_gaps = self.previous.total_output_gaps + t.output_gaps;
        t
    }
}
impl LiveController {
    pub(super) fn refresh_latency(&mut self) {
        let Some(sess) = self.session.as_mut() else {
            return;
        };
        if self
            .health
            .latency_check
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
        {
            let (main, max) = self.plugins.path_latency(&self.state, self.health.channels);
            sess.set_plugin_latency(max);
            self.health.main_latency = main;
            self.health.slot_latency = self.plugins.slot_latencies();
            if self.claim_output && self.health.claim_failed {
                self.health.claim_failed = !sess.claim_system_output(self.restore);
            }
            self.health.latency_check = Some(Instant::now());
        }
    }

    pub(super) fn live_telemetry(&self) -> SessionTelemetry {
        let mut t = self.health.totals(
            self.session
                .as_ref()
                .map_or_else(SessionTelemetry::default, AudioSession::telemetry),
        );
        t.main_latency_frames = u64::from(self.health.main_latency);
        t
    }
    pub(super) fn close_session(&mut self, reason: Close) {
        if let Some(mut s) = self.session.take() {
            if reason == Close::Reopen && self.claim_output {
                self.restore = s.disarm_restore_on_drop();
            }
            self.health.previous = self.health.totals(s.telemetry());
            self.incidents
                .collect(&s, self.active_uid.as_ref(), &self.health.previous, true);
            self.incidents.end_session();
        }
        self.mics.session_closed();
        if reason == Close::Release {
            self.mics.close();
        }
        self.health.claim_failed = false;
    }
    pub(super) fn error(&self) -> Option<String> {
        self.last_error
            .clone()
            .or_else(|| {
                self.session
                    .as_ref()
                    .is_some_and(AudioSession::gains_failed)
                    .then(|| "App volume worker stopped. New clients are muted.".to_owned())
            })
            .or_else(|| {
                self.health
                    .claim_failed
                    .then(|| "Could not claim both system audio outputs".to_owned())
            })
            .or_else(|| self.plugins.render_error())
            .or_else(|| self.plugins.last_load_error().map(str::to_owned))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use sz_protocol::SafetyOffsetFrames;
    fn wired_stream() -> SessionTelemetry {
        SessionTelemetry {
            buffer_frames: 64,
            sample_rate: 48000.0,
            applied_safety_frames: 96,
            requested_safety_frames: 96,
            driver_io_running: 1,
            ..Default::default()
        }
    }

    #[test]
    fn healthy_take_never_reconfigures_the_running_device() {
        let mut h = Health::default();
        let mut t = wired_stream();
        let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(96), 80, 352);
        let mut requests = Vec::new();
        for _ in 0..100 {
            if let Some(frames) = h.tune(&mut tuner, &t, 0, 100) {
                requests.push(frames);
                t.applied_safety_frames = frames;
                t.requested_safety_frames = frames;
            }
        }
        assert_eq!(requests, Vec::<u32>::new());
        assert_eq!(h.tune(&mut tuner, &t, 0, 0), None);
        // A real shortfall must widen from the live reserve with the full guard.
        assert_eq!(h.tune(&mut tuner, &t, 12, 0), Some(124));
    }

    #[test]
    fn coalesce_earned_reductions_only_after_sustained_stop() {
        let mut h = Health::default();
        let mut t = wired_stream();
        let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(96), 80, 352);
        for _ in 0..40 {
            assert_eq!(h.tune(&mut tuner, &t, 0, 200), None);
        }
        t.driver_io_running = 0;
        assert_eq!(h.tune(&mut tuner, &t, 0, 0), None);
        h.stopped_since = Instant::now().checked_sub(Duration::from_secs(2));
        t.driver_io_running = 1;
        assert_eq!(h.tune(&mut tuner, &t, 0, 0), None);
        t.driver_io_running = 0;
        assert_eq!(h.tune(&mut tuner, &t, 0, 0), None);
        h.stopped_since = Instant::now().checked_sub(Duration::from_secs(2));
        assert_eq!(h.tune(&mut tuner, &t, 0, 0), Some(80));
        assert_eq!(h.tune(&mut tuner, &t, 0, 0), None);
    }

    /// One pause of the producer used to add its whole length to the latency and save it (D38).
    #[test]
    fn a_paused_producer_teaches_nothing_and_real_lateness_stays_bounded() {
        let mut t = wired_stream();
        for (wireless, frames, pause) in [(0, 32, 480), (0, 64, 8192), (1, 480, 8192)] {
            t.is_wireless = wireless;
            t.buffer_frames = frames;
            let (initial, min, max) = sz_dsp::compute_safety_floor(frames, wireless != 0);
            let mut tuner = SafetyOffsetTuner::new(initial, min, max);
            let mut h = Health::default();
            for _ in 0..5 {
                assert_eq!(h.tune(&mut tuner, &t, pause, 0), None);
            }
            assert_eq!(h.cooldown, 0);
            for _ in 0..1_000 {
                h.tune(&mut tuner, &t, 100, 0);
            }
            assert_eq!(tuner.current().frames(), max);
        }
    }

    #[test]
    fn a_pause_keeps_reductions_already_earned() {
        let mut h = Health::default();
        let mut t = wired_stream();
        let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(96), 80, 352);
        for _ in 0..40 {
            assert_eq!(h.tune(&mut tuner, &t, 0, 200), None);
        }
        assert_eq!(h.tune(&mut tuner, &t, 4_000, 0), None);
        t.driver_io_running = 0;
        assert_eq!(h.tune(&mut tuner, &t, 0, 0), None);
        h.stopped_since = Instant::now().checked_sub(Duration::from_secs(2));
        assert_eq!(h.tune(&mut tuner, &t, 0, 0), Some(80));
    }

    #[test]
    fn stalls_and_history_survive_reopen() {
        for n in [0, 1, 10, 11] {
            let mut h = Health::default();
            h.open();
            let t = SessionTelemetry {
                callbacks: n,
                driver_holding: 1,
                silent_frames: 17,
                ..Default::default()
            };
            assert!(!h.stalled(&t));
            h.progress = Instant::now().checked_sub(Duration::from_secs(3));
            assert!(h.stalled(&t));
            h.previous = h.totals(t);
            h.record(&vec!["gap".to_owned(); 40]);
            h.open();
            let x = h.totals(SessionTelemetry::default());
            assert_eq!(
                (
                    x.session_id,
                    x.recovery_count,
                    x.total_missing_frames,
                    h.events.len()
                ),
                (2, 40, 17, 32)
            );
        }
    }
    #[test]
    fn wireless_covers_a_burst_and_never_tightens_on_idle() {
        let mut h = Health::default();
        let t = SessionTelemetry {
            is_wireless: 1,
            buffer_frames: 512,
            ..Default::default()
        };
        let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(1536), 1536, 3936);
        assert_eq!(h.tune(&mut tuner, &t, 512, 0), Some(2304));
        for n in [0, 100_000, 100_000] {
            assert_eq!(h.tune(&mut tuner, &t, 0, n), None);
        }
    }
}
