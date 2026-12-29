//! While a microphone of another device is added, makes the Sound Zero input the Mac's input, so
//! apps record it with its plug-ins (D58). One choice made afterwards by the user wins.
//! Thread: Main thread only.

use super::LiveController;
use super::mics::{MicReading, MicStatus};
use crate::device::{default_input_uid, set_default_input};
use std::time::{Duration, Instant};
use sz_model::AppState;
use sz_protocol::INPUT_DEVICE_UID;

/// macOS picks a headset's microphone some seconds after it connects; that is not the user's choice.
const SETTLE: Duration = Duration::from_secs(10);
const EVERY: Duration = Duration::from_millis(500);

#[derive(Debug, Default)]
pub(super) struct InputClaim {
    claim: Claim,
    /// The input to go back to.
    previous: Option<String>,
    settle_until: Option<Instant>,
    inputs: Vec<String>,
    looked_at: Option<Instant>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Claim {
    #[default]
    None,
    /// Not the Mac's input yet: the device needs a moment to appear.
    Asked,
    Held,
    /// The user picked another input since.
    Released,
}

impl InputClaim {
    pub(super) fn active(&self) -> bool {
        self.claim != Claim::None
    }

    /// `inputs` are the connected devices with a microphone. Returns the input to switch to.
    fn step(
        &mut self,
        want: bool,
        current: Option<&str>,
        inputs: Vec<String>,
        now: Instant,
    ) -> Option<String> {
        let ours = current == Some(INPUT_DEVICE_UID);
        if !want {
            let held = core::mem::take(&mut self.claim) != Claim::None;
            let previous = self.previous.take();
            return previous.filter(|_| held && ours);
        }
        if self.claim == Claim::None || inputs.iter().any(|uid| !self.inputs.contains(uid)) {
            self.settle_until = Some(now + SETTLE);
        }
        self.inputs = inputs;
        if self.claim == Claim::None {
            self.claim = Claim::Asked;
        }
        if ours {
            self.claim = Claim::Held;
            return None;
        }
        if self.claim == Claim::Released {
            return None;
        }
        if self.settle_until.is_none_or(|until| now >= until) {
            self.claim = Claim::Released;
            return None;
        }
        if let Some(uid) = current {
            // macOS moving to a headset that just joined is not an input to go back to.
            self.previous.get_or_insert_with(|| uid.to_owned());
        }
        Some(INPUT_DEVICE_UID.to_owned())
    }
}

/// Whether the Sound Zero input has a separate microphone to offer. Switching that microphone off or
/// muting it changes nothing here: the Mac must not fall back to the same microphone, unmuted.
fn carries_microphone(state: &AppState, mics: &[MicReading]) -> bool {
    mics.iter().any(|m| {
        !matches!(m.status, MicStatus::Disconnected | MicStatus::KeptClosed)
            && state.inputs.iter().any(|i| {
                i.id.as_str() == m.input_id && i.send.gain.is_some() && i.send_channels().is_some()
            })
    })
}

impl LiveController {
    pub(super) fn sync_input_claim(&mut self) {
        let want = self.claim_output && carries_microphone(&self.state, &self.mics.readings);
        if !(want || self.input_claim.active()) {
            return;
        }
        let now = Instant::now();
        if self.session.is_none() {
            // The output reopens in the middle of a call; that must not give the input back. After
            // a sleep the device was hidden, and what macOS chose meanwhile is not the user's pick.
            self.input_claim.settle_until = Some(now + SETTLE);
            return;
        }
        let recent = |t: Instant| now.duration_since(t) < EVERY;
        if want && self.input_claim.looked_at.is_some_and(recent) {
            return;
        }
        self.input_claim.looked_at = Some(now);
        let inputs = self
            .mics
            .devices()
            .iter()
            .filter(|d| d.input_channels > 0)
            .map(|d| d.uid.clone())
            .collect();
        let current = default_input_uid();
        if let Some(uid) = self.input_claim.step(want, current.as_deref(), inputs, now) {
            set_default_input(&uid);
        }
    }
}

/// Quitting puts the input back, as it does the system output.
impl Drop for InputClaim {
    fn drop(&mut self) {
        if self.active()
            && let Some(uid) = self.step(
                false,
                default_input_uid().as_deref(),
                Vec::new(),
                Instant::now(),
            )
        {
            set_default_input(&uid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OURS: Option<&str> = Some(INPUT_DEVICE_UID);

    fn inputs(uids: &[&str]) -> Vec<String> {
        uids.iter().map(|u| (*u).to_owned()).collect()
    }

    #[test]
    fn a_microphone_switched_off_never_hands_the_input_to_the_raw_one()
    -> Result<(), sz_model::DomainError> {
        use sz_model::reducer::{Event, reduce};
        let id = sz_model::InputId::new("in-1")?;
        let mut state = AppState::initial();
        for event in [
            Event::AddHardwareInput {
                id: id.clone(),
                name: "Mac".to_owned(),
                device: Some(sz_model::InputDevice {
                    uid: sz_model::DeviceUid::new("Mac")?,
                    name: "Mac".to_owned(),
                }),
                channels: sz_protocol::ChannelPair::PAIR_1_2,
            },
            Event::SetInputArmed {
                input_id: id.clone(),
                armed: false,
            },
        ] {
            state = reduce(&state, event)?.0;
        }
        let carries = |state: &AppState, status| {
            let reading = MicReading {
                input_id: "in-1".to_owned(),
                status,
                latency_us: 0,
                misses: 0,
            };
            carries_microphone(state, &[reading])
        };
        assert!(carries(&state, MicStatus::Off));
        assert!(carries(&state, MicStatus::Idle));
        // A call would hear nothing at all.
        assert!(!carries(&state, MicStatus::KeptClosed));
        assert!(!carries(&state, MicStatus::Disconnected));
        let unsent = Event::SetInputSendGain {
            input_id: id,
            gain: None,
        };
        assert!(!carries(&reduce(&state, unsent)?.0, MicStatus::Live));
        Ok(())
    }

    #[test]
    fn holds_the_input_until_the_user_picks_another_or_the_microphone_goes() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut c = InputClaim::default();
        let both = || inputs(&["Mac", "AirPods"]);
        // Asked again until the device is there.
        for s in 0..3 {
            let next = c.step(true, Some("Mac"), both(), at(s));
            assert_eq!(next.as_deref(), OURS);
        }
        assert_eq!(c.step(true, OURS, both(), at(3)), None);
        // Long after, the user picks another one, and it stays; nothing is put back later.
        assert_eq!(c.step(true, Some("Mac"), both(), at(60)), None);
        assert_eq!(c.step(true, Some("Mac"), both(), at(61)), None);
        assert_eq!(c.step(false, Some("Mac"), both(), at(62)), None);
        // Added again: a new choice. Removing it brings back what was there before.
        assert_eq!(c.step(true, Some("Mac"), both(), at(63)).as_deref(), OURS);
        assert_eq!(c.step(true, OURS, both(), at(64)), None);
        assert_eq!(c.step(false, OURS, both(), at(65)).as_deref(), Some("Mac"));
        assert!(!c.active());
        std::mem::forget(c);
    }

    #[test]
    fn a_headset_that_joins_does_not_take_the_input_away() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut c = InputClaim::default();
        assert!(c.step(true, Some("Mac"), inputs(&["Mac"]), t).is_some());
        assert_eq!(c.step(true, OURS, inputs(&["Mac"]), at(1)), None);
        let joined = || inputs(&["Mac", "AirPods"]);
        assert_eq!(c.step(true, OURS, joined(), at(60)), None);
        assert_eq!(
            c.step(true, Some("AirPods"), joined(), at(64)).as_deref(),
            OURS
        );
        assert_eq!(c.step(true, OURS, joined(), at(65)), None);
        assert_eq!(
            c.step(false, OURS, joined(), at(66)).as_deref(),
            Some("Mac")
        );
        std::mem::forget(c);
    }
}
