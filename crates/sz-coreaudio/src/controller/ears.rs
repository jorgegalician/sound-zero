//! Pauses playback when an earbud leaves the ear and resumes it when it returns (D59). macOS does
//! this only for the device that is its own output, and that is `Sound Zero`.
//! Thread: Main thread only.

use super::LiveController;
use crate::device_info_generation;
use std::time::Instant;
use sz_model::DeviceUid;
use sz_model::app_list::AppActivity;

unsafe extern "C" {
    fn sz_ca_worn_earbuds(uid: *const core::ffi::c_char) -> i32;
    fn sz_ca_send_media_command(play: bool);
}

/// With both earbuds out, macOS resumes at the first one back only within this time.
const SOON_MS: u64 = 15_000;
/// An app counts as playing when it was heard this recently before the earbud came out.
const PLAYING_MS: u64 = 1_000;
/// Silence that means an app has paused, longer than the gap while the output reopens.
const QUIET_MS: u64 = 500;
/// An app that falls silent later than this was not paused by us.
const OBEYS_WITHIN_MS: u64 = 3_000;
/// The headset has this long to open again before playback resumes.
const REOPEN_MS: u64 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wear {
    Worn(u8),
    /// No ear detection, or it is switched off in the headset's settings.
    Unknown,
    Disconnected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaCommand {
    Play,
    Pause,
}

#[derive(Debug, Default)]
pub(super) struct EarPause {
    headset: Option<DeviceUid>,
    worn: Option<u8>,
    paused: Option<Paused>,
    seen: Option<u64>,
}

/// macOS does not say what plays, so this follows what is heard: only an app that fell silent after
/// the pause, and has not been started again since, is worth resuming.
#[derive(Debug)]
struct Paused {
    at_ms: u64,
    /// Earbuds worn before.
    worn: u8,
    playing: Vec<String>,
    stopped: Vec<String>,
    returned_ms: Option<u64>,
}

impl EarPause {
    /// `through_us`: the headset plays Sound Zero's audio, so macOS leaves the pause to us.
    fn observe(
        &mut self,
        wear: Wear,
        through_us: bool,
        activity: &AppActivity,
        now_ms: u64,
    ) -> Option<MediaCommand> {
        let now_worn = match wear {
            Wear::Worn(n) => Some(n),
            Wear::Unknown | Wear::Disconnected => None,
        };
        let before = std::mem::replace(&mut self.worn, now_worn);
        let Some(worn) = now_worn else {
            self.paused = None;
            let was_worn = before.is_some_and(|n| n > 0);
            return (wear == Wear::Disconnected && was_worn && through_us)
                .then_some(MediaCommand::Pause);
        };
        let before = before?;
        if worn > before {
            if let Some(p) = &mut self.paused
                && (worn >= p.worn || now_ms.saturating_sub(p.at_ms) <= SOON_MS)
            {
                p.returned_ms = Some(now_ms);
            }
            return None;
        }
        if worn == before {
            return None;
        }
        // The second earbud leaving, or one leaving again before playback resumed.
        if let Some(p) = &mut self.paused {
            p.returned_ms = None;
            p.at_ms = now_ms;
        } else if through_us {
            self.paused = Some(Paused {
                at_ms: now_ms,
                worn: before,
                playing: activity
                    .heard_since(now_ms.saturating_sub(PLAYING_MS))
                    .map(str::to_owned)
                    .collect(),
                stopped: Vec::new(),
                returned_ms: None,
            });
        }
        through_us.then_some(MediaCommand::Pause)
    }

    /// Follows the paused apps, and resumes once the headset is back and `open`.
    fn step(&mut self, open: bool, activity: &AppActivity, now_ms: u64) -> Option<MediaCommand> {
        let p = self.paused.as_mut()?;
        let quiet = |id: &String| {
            activity
                .last_heard(id)
                .is_none_or(|t| now_ms.saturating_sub(t) >= QUIET_MS)
        };
        p.stopped.retain(quiet);
        let (stopped, playing) = std::mem::take(&mut p.playing).into_iter().partition(quiet);
        p.playing = playing;
        p.stopped.extend::<Vec<_>>(stopped);
        if now_ms.saturating_sub(p.at_ms) > OBEYS_WITHIN_MS {
            p.playing.clear();
        }
        let expired = p
            .returned_ms
            .is_some_and(|t| now_ms.saturating_sub(t) > REOPEN_MS);
        if expired || (p.playing.is_empty() && p.stopped.is_empty()) {
            self.paused = None;
            return None;
        }
        if p.returned_ms.is_none() || !open || p.stopped.is_empty() {
            return None;
        }
        self.paused = None;
        Some(MediaCommand::Play)
    }
}

fn worn_earbuds(uid: &DeviceUid) -> Wear {
    let Ok(uid) = std::ffi::CString::new(uid.as_str()) else {
        return Wear::Unknown;
    };
    match unsafe { sz_ca_worn_earbuds(uid.as_ptr()) } {
        -2 => Wear::Disconnected,
        n => u8::try_from(n).map_or(Wear::Unknown, Wear::Worn),
    }
}

impl LiveController {
    /// Runs before the output reopens, so that the pause comes before the loudspeakers. Costs a
    /// comparison per tick unless a device changed or playback is paused.
    pub(super) fn watch_ears(&mut self) {
        if self.sleeping || !self.claim_output {
            return;
        }
        let selected = self.state.selected_device_uid.as_ref();
        if self.ears.headset.as_ref() != selected {
            self.ears = EarPause {
                headset: selected.cloned(),
                ..EarPause::default()
            };
        }
        let Some(uid) = selected else { return };
        let open = self.active_uid.as_ref() == Some(uid);
        let now_ms = self.apps.now_ms(Instant::now());
        let activity = self.apps.activity();
        let generation = device_info_generation();
        let mut command = None;
        if self.ears.seen.replace(generation) != Some(generation) {
            command = self.ears.observe(worn_earbuds(uid), open, activity, now_ms);
        }
        if let Some(c) = command.or_else(|| self.ears.step(open, activity, now_ms)) {
            unsafe { sz_ca_send_media_command(c == MediaCommand::Play) };
        }
    }
}

#[cfg(test)]
mod tests;
