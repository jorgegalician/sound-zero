//! Inputs that come from a microphone or interface other than the playing one (D58).
//! Thread: Main thread (pure).

use crate::{AppState, DeviceUid, InputNode};
use serde::{Deserialize, Serialize};
use sz_protocol::{ChannelPair, RouteGain};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputDevice {
    pub uid: DeviceUid,
    /// Shown while the device is not connected.
    pub name: String,
}

/// A disarmed pair of such a device. Pairs of the playing one are in `AppState::disarmed_inputs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisarmedMic {
    pub device_uid: DeviceUid,
    pub channels: ChannelPair,
}

/// Where a hardware input plugs in. Without a device it is whatever interface is playing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Socket {
    pub device: Option<DeviceUid>,
    pub channels: ChannelPair,
}

impl InputNode {
    pub fn device_uid(&self) -> Option<&DeviceUid> {
        self.device.as_ref().map(|d| &d.uid)
    }

    pub(crate) fn socket(&self) -> Option<Socket> {
        Some(Socket {
            device: self.device_uid().cloned(),
            channels: self.hardware_channels()?,
        })
    }
}

impl AppState {
    pub(crate) fn is_socket_disarmed(&self, socket: &Socket) -> bool {
        match &socket.device {
            None => self.disarmed_inputs.contains(&socket.channels),
            Some(uid) => self
                .disarmed_mics
                .iter()
                .any(|d| d.device_uid == *uid && d.channels == socket.channels),
        }
    }

    pub(crate) fn set_socket_disarmed(&mut self, socket: &Socket, disarmed: bool) {
        match &socket.device {
            None => {
                self.disarmed_inputs.retain(|c| *c != socket.channels);
                if disarmed {
                    self.disarmed_inputs.push(socket.channels);
                }
            }
            Some(uid) => {
                self.disarmed_mics
                    .retain(|d| d.device_uid != *uid || d.channels != socket.channels);
                if disarmed {
                    self.disarmed_mics.push(DisarmedMic {
                        device_uid: uid.clone(),
                        channels: socket.channels,
                    });
                }
            }
        }
    }

    /// Whether any output plays this input at all.
    pub fn is_input_heard(&self, input: &InputNode) -> bool {
        self.outputs.iter().filter(|o| !o.mirror_primary).any(|o| {
            self.heard_gain(o, &input.id)
                .is_some_and(|g| g != RouteGain::Muted)
        })
    }

    /// Whether other apps get this input from the Sound Zero input device.
    pub fn is_input_sent(&self, input: &InputNode) -> bool {
        self.sent_gain(input).is_some_and(|g| g != RouteGain::Muted)
    }
}
