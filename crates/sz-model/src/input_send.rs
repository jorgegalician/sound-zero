//! How a hardware input reaches the Sound Zero input device (D56), and whether it is armed (D51).
//! Thread: Main thread (pure).

use crate::{AppState, InputId, InputKind, InputNode, OutputNode};
use serde::{Deserialize, Serialize};
use sz_protocol::{ChannelPair, INPUT_DEVICE_CHANNELS, RouteGain};

/// The default passes the input straight through: input 3/4 arrives on channels 3/4 at 0 dB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputSend {
    /// `None` keeps the input's own channel numbers.
    pub channels: Option<ChannelPair>,
    /// `None` = not connected.
    pub gain: Option<RouteGain>,
}

impl Default for InputSend {
    fn default() -> Self {
        Self {
            channels: None,
            gain: Some(RouteGain::UNITY),
        }
    }
}

/// Left out of the JSON when it holds nothing the user chose.
pub(crate) fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl InputSend {
    pub(crate) fn fits(channels: ChannelPair) -> bool {
        channels.right() < INPUT_DEVICE_CHANNELS
    }
}

impl InputNode {
    pub fn hardware_channels(&self) -> Option<ChannelPair> {
        match self.kind {
            InputKind::Hardware { channels } => Some(channels),
            InputKind::System => None,
        }
    }

    /// Where the input arrives on the Sound Zero input device. `None` for System, and for a pair
    /// numbered past that device's last channel until the user picks another.
    pub fn send_channels(&self) -> Option<ChannelPair> {
        let own = self.hardware_channels()?;
        Some(self.send.channels.unwrap_or(own)).filter(|c| InputSend::fits(*c))
    }
}

impl AppState {
    pub fn is_input_armed(&self, id: &InputId) -> bool {
        !self.inputs.iter().any(|i| {
            &i.id == id
                && i.hardware_channels()
                    .is_some_and(|c| self.disarmed_inputs.contains(&c))
        })
    }

    fn while_armed(&self, input: &InputId, gain: RouteGain) -> RouteGain {
        if self.is_input_armed(input) {
            gain
        } else {
            RouteGain::Muted
        }
    }

    /// What `output` hears of `input`: its route gain, or silence while the input is disarmed.
    pub fn heard_gain(&self, output: &OutputNode, input: &InputId) -> Option<RouteGain> {
        Some(self.while_armed(input, output.route_gain(input)?))
    }

    /// What the Sound Zero input device carries of `input`. `None` when it is not connected.
    pub fn sent_gain(&self, input: &InputNode) -> Option<RouteGain> {
        input.send_channels()?;
        Some(self.while_armed(&input.id, input.send.gain?))
    }
}
