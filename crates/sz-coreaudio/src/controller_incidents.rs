//! Control-thread history across hardware reopens. Exports also peek at the
//! producer queue, so exporting immediately never depends on the next UI tick.
use super::{AudioSession, DeviceUid, LiveController, SessionTelemetry};
use crate::RawSession;
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

const CAPACITY: usize = 128;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct CallbackEvent {
    age_us: u64,
    pub callback: u64,
    pub render_us: u64,
    pub ring_epoch: u64,
    pub clock_resets: u64,
    pub hardware_overloads: u64,
    pub virtual_overloads: u64,
    pub output_sample: i64,
    pub output_gap_frames: i64,
    pub margin_frames: i64,
    pub slack_us: i64,
    pub frames: u32,
    pub writer_frames: u32,
    pub missing_frames: u32,
    pub applied_safety: u32,
    pub requested_safety: u32,
    pub running: u32,
    pub settling: u32,
    pub invalidated: u32,
    pub invalid_output: u32,
    pub render_overrun: u32,
    pub deadline_miss: u32,
    pub clock_restarted: u32,
    pub valid_start: i64,
    pub write_end: i64,
    pub writer_advance_frames: i64,
    pub entry_interval_us: u64,
    pub preroll_frames: u32,
    pub writer_continuous: u32,
}

const _: () = assert!(size_of::<CallbackEvent>() == 176);

unsafe extern "C" {
    fn sz_ca_session_incidents(
        session: *mut RawSession,
        out: *mut CallbackEvent,
        capacity: u32,
        consume: bool,
        drops: *mut u64,
    ) -> u32;
}

#[derive(Clone, Debug)]
pub struct Incident {
    pub unix_us: u64,
    pub session_id: u64,
    pub device_uid: Option<DeviceUid>,
    pub sample_rate: f64,
    pub buffer_frames: u32,
    pub event: CallbackEvent,
}

#[derive(Clone, Debug, Default)]
pub struct IncidentHistory {
    pub recent: VecDeque<Incident>,
    pub evicted: u64,
    pub dropped: u64,
    session_drops: u64,
    scratch: Vec<CallbackEvent>,
}

impl IncidentHistory {
    fn append(&mut self, incident: Incident) {
        if self.recent.len() == CAPACITY {
            self.recent.pop_front();
            self.evicted += 1;
        }
        self.recent.push_back(incident);
    }

    pub(super) fn collect(
        &mut self,
        session: &AudioSession,
        uid: Option<&DeviceUid>,
        t: &SessionTelemetry,
        consume: bool,
    ) {
        self.scratch.resize(CAPACITY, CallbackEvent::default());
        let mut drops = 0;
        // SAFETY: the live session owns the queue. Only the single control
        // thread can read/release slots. C copies at most self.scratch.len() records.
        let count = unsafe {
            sz_ca_session_incidents(
                session.raw,
                self.scratch.as_mut_ptr(),
                u32::try_from(self.scratch.len()).unwrap_or_default(),
                consume,
                &raw mut drops,
            )
        };
        self.dropped += drops.saturating_sub(self.session_drops);
        self.session_drops = drops;
        if count == 0 {
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let unix_us = u64::try_from(now.as_micros()).unwrap_or_default();
        for index in 0..count as usize {
            let Some(&event) = self.scratch.get(index) else {
                break;
            };
            self.append(Incident {
                unix_us: unix_us.saturating_sub(event.age_us),
                session_id: t.session_id,
                device_uid: uid.cloned(),
                sample_rate: t.sample_rate,
                buffer_frames: t.buffer_frames,
                event,
            });
        }
    }

    pub(super) fn end_session(&mut self) {
        self.session_drops = 0;
    }
}

impl LiveController {
    pub fn audio_incidents(&self) -> IncidentHistory {
        let mut history = self.incidents.clone();
        if let Some(session) = &self.session {
            history.collect(
                session,
                self.active_uid.as_ref(),
                &self.live_telemetry(),
                false,
            );
        }
        history
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_retains_recent_incidents_across_reopens() {
        let mut history = IncidentHistory::default();
        for id in 0..=CAPACITY {
            history.append(Incident {
                unix_us: id as u64,
                session_id: id as u64,
                device_uid: None,
                sample_rate: 48000.0,
                buffer_frames: 64,
                event: CallbackEvent::default(),
            });
            history.end_session();
        }
        assert_eq!(history.evicted, 1);
        assert_eq!(history.recent.len(), CAPACITY);
        assert_eq!(history.recent.front().map(|i| i.session_id), Some(1));
        assert_eq!(history.recent.back().map(|i| i.session_id), Some(128));
    }
}
