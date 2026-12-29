//! Opens the microphones the user added from devices other than the playing one, and hands them to
//! the running session (D58). They stay open while the output reopens.
//! Thread: Main thread only.

use super::LiveController;
use super::headset_mic::headset_mic;
use crate::device::transport::Transport;
use crate::mic::{Mic, input_device_in_use};
use crate::{AudioDeviceInfo, AudioSession, device_info_generation, list_devices};
use std::time::{Duration, Instant};
use sz_model::{AppState, DeviceUid, InputNode};
use sz_protocol::ChannelPair;

const MAX_MICS: usize = sz_model::MAX_HARDWARE_INPUTS;
/// Apps close and open their recording between two takes; a headset needs a second to follow.
const LINGER: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_secs(2);
const NO_AUDIO: Duration = Duration::from_secs(2);

/// What the Rack says under an input of another device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicStatus {
    Live,
    Starting,
    /// A Bluetooth microphone nobody records from or listens to. Opening it lowers the headset's
    /// quality, so it waits.
    Idle,
    Off,
    Disconnected,
    /// "Keep headphones in high quality" holds it closed (D53).
    KeptClosed,
    Failed,
}

impl MicStatus {
    /// Wire name in the tick JSON.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Starting => "starting",
            Self::Idle => "idle",
            Self::Off => "off",
            Self::Disconnected => "disconnected",
            Self::KeptClosed => "kept_closed",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicReading {
    pub input_id: String,
    pub status: MicStatus,
    pub latency_us: u32,
    pub misses: u64,
}

type Socket = (DeviceUid, u16);

#[derive(Debug)]
struct OpenMic {
    socket: Socket,
    mic: Mic,
    needed_at: Instant,
    callbacks: u64,
    progress_at: Instant,
    /// To be closed and opened again.
    broken: bool,
}

/// Dropped after the session, which reads these from its audio thread.
#[derive(Debug, Default)]
pub(super) struct Mics {
    open: Vec<OpenMic>,
    /// What the running session reads, by hardware input index.
    attached: [Option<Socket>; MAX_MICS],
    failed: Vec<(Socket, Instant)>,
    devices: Vec<AudioDeviceInfo>,
    generation: Option<u64>,
    pub(super) readings: Vec<MicReading>,
}

/// The device an input needs opened separately. The playing device brings its own inputs along.
pub(super) fn separate_device<'a>(
    input: &'a InputNode,
    active: Option<&DeviceUid>,
) -> Option<&'a DeviceUid> {
    input.device_uid().filter(|uid| Some(*uid) != active)
}

/// Whether an input should be open now, and if not, why.
fn wanted(
    state: &AppState,
    input: &InputNode,
    device: Option<&AudioDeviceInfo>,
    playing_mic: Option<&str>,
    recording: bool,
) -> Result<(), MicStatus> {
    let left = input.hardware_channels().map_or(0, ChannelPair::left);
    let Some(device) = device.filter(|d| d.input_channels > u32::from(left)) else {
        return Err(MicStatus::Disconnected);
    };
    if !state.is_input_armed(&input.id) {
        return Err(MicStatus::Off);
    }
    if device.transport != Transport::Bluetooth {
        return Ok(());
    }
    if state.keep_headphones_hq && playing_mic == Some(device.uid.as_str()) {
        return Err(MicStatus::KeptClosed);
    }
    if state.is_input_heard(input) || (recording && state.is_input_sent(input)) {
        Ok(())
    } else {
        Err(MicStatus::Idle)
    }
}

impl Mics {
    fn refresh_devices(&mut self) {
        let generation = device_info_generation();
        if self.generation.replace(generation) != Some(generation) {
            self.devices = list_devices();
        }
    }

    pub(super) fn device(&self, uid: &DeviceUid) -> Option<&AudioDeviceInfo> {
        self.devices.iter().find(|d| d.uid == uid.as_str())
    }

    pub(super) fn devices(&self) -> &[AudioDeviceInfo] {
        &self.devices
    }

    /// The session that read them is gone.
    pub(super) fn session_closed(&mut self) {
        self.attached = Default::default();
    }

    /// Closes every microphone, so nothing listens while audio is stopped.
    pub(super) fn close(&mut self) {
        self.session_closed();
        self.open.clear();
        self.readings.clear();
    }

    /// Keeps it open if it is. False when it is not.
    fn touch(&mut self, socket: &Socket, now: Instant) -> bool {
        let open = self.open.iter_mut().find(|m| m.socket == *socket);
        open.map(|m| m.needed_at = now).is_some()
    }

    /// Opens it if needed. A device that changed its rate or fell silent is opened again.
    fn keep_open(&mut self, socket: &Socket, now: Instant) -> MicStatus {
        self.failed
            .retain(|(_, at)| now.duration_since(*at) < RETRY);
        let rate = self.device(&socket.0).map(|d| d.nominal_sample_rate);
        if let Some(m) = self.open.iter_mut().find(|m| m.socket == *socket) {
            m.needed_at = now;
            let stats = m.mic.stats();
            if stats.callbacks != m.callbacks {
                m.callbacks = stats.callbacks;
                m.progress_at = now;
            }
            let same_rate = rate.is_none_or(|r| (r - stats.rate).abs() < 1.0);
            if same_rate && now.duration_since(m.progress_at) < NO_AUDIO {
                return if m.callbacks == 0 {
                    MicStatus::Starting
                } else {
                    MicStatus::Live
                };
            }
            m.broken = true;
            if !same_rate {
                return MicStatus::Starting;
            }
            self.failed.push((socket.clone(), now));
            return MicStatus::Failed;
        }
        if self.failed.iter().any(|(s, _)| s == socket) {
            return MicStatus::Failed;
        }
        if let Ok(mic) = Mic::open(socket.0.as_str(), socket.1) {
            let now = Instant::now();
            self.open.push(OpenMic {
                socket: socket.clone(),
                mic,
                needed_at: now,
                callbacks: 0,
                progress_at: now,
                broken: false,
            });
            MicStatus::Starting
        } else {
            self.failed.push((socket.clone(), Instant::now()));
            MicStatus::Failed
        }
    }

    /// Gives the session the microphones in `attach`, then closes the ones nobody needs.
    fn hand_over(
        &mut self,
        session: &mut AudioSession,
        attach: &[Option<Socket>; MAX_MICS],
        stale: &[Socket],
        now: Instant,
    ) {
        let keep = |m: &OpenMic| {
            !m.broken
                && now.saturating_duration_since(m.needed_at) < LINGER
                && !stale.contains(&m.socket)
                && attach.contains(&Some(m.socket.clone()))
        };
        let Mics { open, attached, .. } = self;
        let find = |want: &Option<Socket>| {
            open.iter()
                .find(|m| want.as_ref() == Some(&m.socket) && keep(m))
        };
        // All the old ones go first: each read moves a microphone's position, so two inputs must
        // never read the same one, not even while they swap.
        for (index, (want, have)) in attach.iter().zip(&mut *attached).enumerate() {
            if have.is_some() && *have != find(want).map(|m| m.socket.clone()) {
                session.set_mic(index, None);
                *have = None;
            }
        }
        for (index, (want, have)) in attach.iter().zip(&mut *attached).enumerate() {
            if have.is_none()
                && let Some(m) = find(want)
            {
                session.set_mic(index, Some(&m.mic));
                *have = Some(m.socket.clone());
            }
        }
        open.retain(keep);
    }
}

impl LiveController {
    /// Costs nothing until an input of another device is added.
    pub(super) fn sync_mics(&mut self) {
        let active = self.active_uid.clone();
        let hardware: Vec<InputNode> = self
            .state
            .inputs
            .iter()
            .filter(|i| i.hardware_channels().is_some())
            .cloned()
            .collect();
        let separate = |i: &InputNode| separate_device(i, active.as_ref()).cloned();
        let any = hardware.iter().any(|i| separate(i).is_some());
        if !any && self.mics.open.is_empty() && self.mics.readings.is_empty() {
            return;
        }
        let Some(session) = self.session.as_mut() else {
            return;
        };
        self.mics.refresh_devices();
        let now = Instant::now();
        let recording = any && input_device_in_use();
        let playing_mic = active
            .as_ref()
            .and_then(|uid| headset_mic(uid.as_str(), &self.mics.devices))
            .map(str::to_owned);

        let mut attach: [Option<Socket>; MAX_MICS] = Default::default();
        let mut stale: Vec<Socket> = Vec::new();
        let mut readings = Vec::new();
        for (input, slot) in hardware.iter().zip(&mut attach) {
            let (Some(uid), Some(channels)) = (separate(input), input.hardware_channels()) else {
                continue;
            };
            let device = self.mics.device(&uid);
            let device_is_bluetooth = device.is_some_and(|d| d.transport == Transport::Bluetooth);
            let want = wanted(
                &self.state,
                input,
                device,
                playing_mic.as_deref(),
                recording,
            );
            let socket = (uid, channels.left());
            let status = match want {
                Ok(()) => self.mics.keep_open(&socket, now),
                Err(why) => why,
            };
            // Switched off in the middle of a call, a headset's microphone stays open and silent:
            // closing it changes the headset's quality, with a gap in what the user hears.
            let muted = status == MicStatus::Off
                && recording
                && device_is_bluetooth
                && self.mics.touch(&socket, now);
            let open = self.mics.open.iter().find(|m| m.socket == socket);
            let heard = open.map(|m| m.mic.stats()).unwrap_or_default();
            // Any other disarmed microphone closes at once; an idle one lingers.
            let closed = matches!(
                status,
                MicStatus::Failed | MicStatus::Off | MicStatus::KeptClosed
            );
            if closed && !muted {
                stale.push(socket);
            } else if open.is_some() {
                *slot = Some(socket);
            }
            readings.push(MicReading {
                input_id: input.id.as_str().to_owned(),
                status,
                latency_us: heard.latency_us,
                misses: heard.misses,
            });
        }

        self.mics.hand_over(session, &attach, &stale, now);

        if any {
            let feeds = hardware.iter().any(|i| match separate(i) {
                Some(uid) => self.mics.device(&uid).is_some_and(|d| d.input_channels > 0),
                None => i
                    .hardware_channels()
                    .is_some_and(|c| u32::from(c.left()) < session.telemetry().input_channel_count),
            });
            session.set_input_active(feeds);
        }
        self.mics.readings = readings;
    }
}

#[cfg(test)]
mod tests;
