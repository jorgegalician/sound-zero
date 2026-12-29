//! Makes the microphone of the Bluetooth headset that Sound Zero plays on the Mac's input (D50), or
//! keeps it from being the input when the user wants full quality instead (D53).
//! macOS does the first itself only when it is macOS that switches the output.
//! Thread: Main thread only.

use super::LiveController;
use crate::device::transport::Transport;
use crate::device::{default_input_uid, set_default_input};
use crate::{AudioDeviceInfo, device_info_generation, list_devices};
use sz_model::DeviceUid;

#[derive(Debug, Default)]
pub(super) struct HeadsetMic {
    /// The chosen output already dealt with, so a reopen never undoes a microphone picked later.
    output: Option<DeviceUid>,
    replaced: Option<Replaced>,
    /// The last input that was not a Bluetooth microphone, to go back to.
    other: Option<String>,
    /// The setting and device generation `watch_headset_mic` last looked at.
    seen: Option<(bool, u64)>,
}

#[derive(Debug, PartialEq, Eq)]
struct Replaced {
    mic: String,
    previous: String,
}

impl HeadsetMic {
    /// The user's chosen output has opened.
    pub(super) fn follow(
        &mut self,
        output: &DeviceUid,
        keep_hq: bool,
        devices: &[AudioDeviceInfo],
    ) {
        let current = default_input_uid();
        let next = if keep_hq {
            self.avoid(output, current.as_deref(), devices)
        } else {
            self.choose(output, current.as_deref(), devices)
        };
        if let Some(uid) = next {
            set_default_input(&uid);
        }
    }

    /// Another input to use while `output`'s own microphone is the Mac's input, if there is one.
    fn avoid(
        &mut self,
        output: &DeviceUid,
        current: Option<&str>,
        devices: &[AudioDeviceInfo],
    ) -> Option<String> {
        // Turning the setting off again counts as choosing the headset anew.
        self.output = None;
        if let Some(r) = self.replaced.take() {
            self.other = Some(r.previous);
        }
        let current = current?;
        let usable = |d: &&AudioDeviceInfo| {
            d.input_channels > 0 && d.transport.last_resort_rank().is_some_and(|rank| rank < 3)
        };
        if headset_mic(output.as_str(), devices) != Some(current) {
            if devices.iter().filter(usable).any(|d| d.uid == current) {
                self.other = Some(current.to_owned());
            }
            return None;
        }
        let mut inputs: Vec<_> = devices.iter().filter(usable).collect();
        inputs.sort_by_key(|d| {
            (
                Some(&d.uid) != self.other.as_ref(),
                d.transport.last_resort_rank(),
            )
        });
        inputs.first().map(|d| d.uid.clone())
    }

    /// A headset that left and comes back counts as chosen again.
    pub(super) fn note_devices(&mut self, devices: &[AudioDeviceInfo]) {
        let connected = |uid: &DeviceUid| devices.iter().any(|d| d.uid == uid.as_str());
        self.output = self.output.take().filter(connected);
    }

    /// The input to switch to, if any.
    fn choose(
        &mut self,
        output: &DeviceUid,
        current: Option<&str>,
        devices: &[AudioDeviceInfo],
    ) -> Option<String> {
        if self.output.as_ref() == Some(output) {
            return None;
        }
        self.output = Some(output.clone());
        let previous = self.take_previous(current);
        let Some(mic) = headset_mic(output.as_str(), devices) else {
            return previous;
        };
        if current == Some(mic) {
            return None;
        }
        self.replaced = previous
            .or_else(|| current.map(str::to_owned))
            .map(|previous| Replaced {
                mic: mic.to_owned(),
                previous,
            });
        Some(mic.to_owned())
    }

    /// The input from before the headset, unless the user has picked another one since.
    fn take_previous(&mut self, current: Option<&str>) -> Option<String> {
        self.replaced
            .take()
            .filter(|r| current == Some(r.mic.as_str()))
            .map(|r| r.previous)
    }
}

impl LiveController {
    /// macOS can pick the headset's microphone some time after it connects, and the user can change
    /// the setting while it plays. Costs one comparison per tick unless something changed.
    pub(super) fn watch_headset_mic(&mut self) {
        let keep_hq = self.state.keep_headphones_hq;
        let now = (keep_hq, device_info_generation());
        let before = self.headset_mic.seen.replace(now);
        let setting_changed = before.is_some_and(|(keep, _)| keep != keep_hq);
        if before == Some(now)
            || !(keep_hq || setting_changed)
            || !self.claim_output
            || self.input_claim.active()
        {
            return;
        }
        if let Some(uid) = self.active_uid.clone()
            && self.state.selected_device_uid.as_ref() == Some(&uid)
        {
            self.headset_mic.follow(&uid, keep_hq, &list_devices());
        }
    }
}

/// Quitting puts the input back, as it does the system output.
impl Drop for HeadsetMic {
    fn drop(&mut self) {
        if self.replaced.is_some()
            && let Some(uid) = self.take_previous(default_input_uid().as_deref())
        {
            set_default_input(&uid);
        }
    }
}

/// macOS lists a Bluetooth headset as two devices, `<address>:output` and `<address>:input`.
pub(super) fn headset_mic<'a>(output: &str, devices: &'a [AudioDeviceInfo]) -> Option<&'a str> {
    let address = output.strip_suffix(":output")?;
    devices
        .iter()
        .filter(|d| d.transport == Transport::Bluetooth && d.input_channels > 0)
        .map(|d| d.uid.as_str())
        .find(|uid| uid.strip_suffix(":input") == Some(address))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACE_MIC: &str = "80-4A:input";
    const BUILT_IN: Option<&str> = Some("BuiltInMic");

    fn device(uid: &str, transport: Transport, inputs: u32) -> AudioDeviceInfo {
        AudioDeviceInfo {
            device_id: 1,
            uid: uid.to_owned(),
            name: uid.to_owned(),
            output_channels: if inputs == 0 { 2 } else { 0 },
            input_channels: inputs,
            output_pair_names: Vec::new(),
            input_pair_names: Vec::new(),
            nominal_sample_rate: 48_000.0,
            is_default_output: false,
            is_built_in: false,
            transport,
            headphones: false,
            hardware_volume: None,
            hardware_mute: None,
        }
    }

    fn devices() -> Vec<AudioDeviceInfo> {
        vec![
            device("BuiltInMic", Transport::BuiltIn, 1),
            device("Babyface", Transport::Usb, 14),
            device("20-52:input", Transport::Bluetooth, 1),
            device("20-52:output", Transport::Bluetooth, 0),
            device("80-4A:output", Transport::Bluetooth, 0),
            device(ACE_MIC, Transport::Bluetooth, 1),
        ]
    }

    #[test]
    fn choosing_a_headset_uses_its_own_microphone_and_leaving_it_gives_the_old_one_back()
    -> Result<(), sz_model::DomainError> {
        let (ace, airpods) = (
            DeviceUid::new("80-4A:output")?,
            DeviceUid::new("20-52:output")?,
        );
        let babyface = DeviceUid::new("Babyface")?;
        let devices = devices();
        let mut mic = HeadsetMic::default();
        let ace_mic = Some(ACE_MIC.to_owned());
        assert_eq!(mic.choose(&babyface, BUILT_IN, &devices), None);
        assert_eq!(mic.choose(&ace, BUILT_IN, &devices), ace_mic);
        // Straight to another headset: the microphone from before both is remembered.
        assert_eq!(
            mic.choose(&airpods, Some(ACE_MIC), &devices).as_deref(),
            Some("20-52:input")
        );
        assert_eq!(
            mic.choose(&babyface, Some("20-52:input"), &devices)
                .as_deref(),
            BUILT_IN
        );
        assert_eq!(mic.replaced, None);
        Ok(())
    }

    #[test]
    fn keeping_quality_leaves_the_headset_for_the_input_used_before_it()
    -> Result<(), sz_model::DomainError> {
        let ace = DeviceUid::new("80-4A:output")?;
        let devices = devices();
        let mut mic = HeadsetMic::default();
        let built_in = BUILT_IN.map(str::to_owned);
        // macOS chose the headset's microphone before anything else was seen.
        assert_eq!(mic.avoid(&ace, Some(ACE_MIC), &devices), built_in);
        // A microphone the user picks is left alone, and is the one to come back to.
        assert_eq!(mic.avoid(&ace, Some("Babyface"), &devices), None);
        assert_eq!(
            mic.avoid(&ace, Some(ACE_MIC), &devices).as_deref(),
            Some("Babyface")
        );
        // Another headset's microphone does not lower this one's quality, but is never chosen.
        assert_eq!(mic.avoid(&ace, Some("20-52:input"), &devices), None);
        // With no other input there is nothing to switch to.
        let headset_only = devices.get(4..).unwrap_or_default();
        assert_eq!(mic.avoid(&ace, Some(ACE_MIC), headset_only), None);
        // Turning the setting off makes the headset whole again (D50).
        assert_eq!(
            mic.choose(&ace, BUILT_IN, &devices).as_deref(),
            Some(ACE_MIC)
        );
        Ok(())
    }

    #[test]
    fn a_microphone_the_user_picked_stays_until_the_headset_reconnects()
    -> Result<(), sz_model::DomainError> {
        let ace = DeviceUid::new("80-4A:output")?;
        let babyface = DeviceUid::new("Babyface")?;
        let mut devices = devices();
        let mut mic = HeadsetMic::default();
        assert!(mic.choose(&ace, BUILT_IN, &devices).is_some());
        // The user picks the interface's microphone; the output reopens for a call.
        mic.note_devices(&devices);
        assert_eq!(mic.choose(&ace, Some("Babyface"), &devices), None);

        let headset = devices.split_off(4);
        mic.note_devices(&devices);
        devices.extend(headset);
        mic.note_devices(&devices);
        assert_eq!(
            mic.choose(&ace, BUILT_IN, &devices).as_deref(),
            Some(ACE_MIC)
        );

        // Changed by hand again: leaving the headset must not touch that choice.
        assert_eq!(mic.choose(&babyface, Some("Babyface"), &devices), None);
        assert_eq!(mic.replaced, None);
        Ok(())
    }
}
