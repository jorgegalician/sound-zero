//! Compiles `sz_model::AppState` into an `sz_engine::CompiledGraph`, and formats its errors.
//! Thread: Main thread only.

use crate::CoreAudioError;
use crate::plugin_pool::PluginPool;
use std::sync::Arc;
use sz_engine::meters::{AtomicOutputMeter, OutputMeterReading};
use sz_engine::{
    CompiledGraph, CompiledInput, CompiledOutput, CompiledSend, InputSource, OutputFeed, RouteFeed,
    RouteTarget,
};
use sz_model::{AppState, ChainOwner, DeviceUid, InputId, InputKind, OutputId};
use sz_protocol::{ChannelPair, RouteGain, SampleRate};

/// Live meter handle for one input or output node, keyed by the node's id.
#[derive(Debug, Clone)]
pub struct NodeMeter {
    pub node_id: String,
    pub meter: Arc<AtomicOutputMeter>,
}

impl NodeMeter {
    pub fn take(&self) -> NodeMeterReading {
        NodeMeterReading {
            node_id: self.node_id.clone(),
            reading: self.meter.take_snapshot(),
        }
    }

    pub fn peek(&self) -> NodeMeterReading {
        NodeMeterReading {
            node_id: self.node_id.clone(),
            reading: self.meter.peek_snapshot(),
        }
    }
}

/// Live gain control for one connection in the running graph.
#[derive(Debug)]
pub struct RouteControl {
    /// `None` = the Sound Zero input device.
    output: Option<OutputId>,
    input: InputId,
    target: RouteTarget,
}

impl RouteControl {
    /// Sends the gain `state` asks for to the Audio thread, which ramps to it over ~5 ms.
    pub fn apply(&self, state: &AppState) {
        let gain = match &self.output {
            Some(id) => state
                .outputs
                .iter()
                .find(|o| &o.id == id)
                .and_then(|o| state.heard_gain(o, &self.input)),
            None => sent_gain(state, &self.input),
        };
        if let Some(gain) = gain {
            self.target.set(gain.linear());
        }
    }
}

fn sent_gain(state: &AppState, id: &InputId) -> Option<RouteGain> {
    let input = state.inputs.iter().find(|i| &i.id == id)?;
    state.sent_gain(input)
}

/// What each input adds to the Sound Zero input device, ramping from its level in `previous`.
fn compile_sends(
    previous: Option<&AppState>,
    state: &AppState,
    routes: &mut Vec<RouteControl>,
) -> Vec<CompiledSend> {
    let mut sends = Vec::new();
    for (idx, input) in state.inputs.iter().enumerate() {
        let (Some(channels), Some(gain)) = (input.send_channels(), state.sent_gain(input)) else {
            continue;
        };
        let target = gain.linear();
        let start = previous
            .and_then(|p| sent_gain(p, &input.id))
            .map_or(target, RouteGain::linear);
        let feed = RouteFeed::ramped(idx, start, target);
        routes.push(RouteControl {
            output: None,
            input: input.id.clone(),
            target: feed.target(),
        });
        sends.push(CompiledSend { channels, feed });
    }
    sends
}

/// One node's levels since the previous read.
#[derive(Debug, Clone)]
pub struct NodeMeterReading {
    pub node_id: String,
    pub reading: OutputMeterReading,
}

pub fn compile_graph(
    state: &AppState,
    pool: &mut PluginPool,
    rate: SampleRate,
) -> (CompiledGraph, Vec<NodeMeter>, Vec<RouteControl>) {
    compile_graph_transition(None, state, pool, rate)
}

/// Compiles `state` with optional `previous` state so changed per-connection route gains ramp
/// smoothly from their previous linear gain across the hot-swap (D21).
pub fn compile_graph_transition(
    previous: Option<&AppState>,
    state: &AppState,
    pool: &mut PluginPool,
    rate: SampleRate,
) -> (CompiledGraph, Vec<NodeMeter>, Vec<RouteControl>) {
    pool.begin_build();
    let mut routes = Vec::new();
    let mut meters = Vec::with_capacity(state.inputs.len() + state.outputs.len());
    let mut owners = Vec::with_capacity(meters.capacity());
    let mut meter_for = |id: &str, channels: ChannelPair| {
        let m = Arc::new(AtomicOutputMeter::new(channels));
        meters.push(NodeMeter {
            node_id: id.to_owned(),
            meter: Arc::clone(&m),
        });
        Some(m)
    };

    let mut inputs = Vec::with_capacity(state.inputs.len());
    let mut hw_idx = 0_usize;
    for inp in &state.inputs {
        let (source, channels) = match inp.kind {
            InputKind::System => (InputSource::System, ChannelPair::PAIR_1_2),
            InputKind::Hardware { channels } => {
                hw_idx += 1;
                (InputSource::Hardware(hw_idx - 1), channels)
            }
        };
        let owner = ChainOwner::Input(inp.id.clone());
        let chain = pool.build_chain(&owner, &inp.chain, &state.blocked_plugin_ids, rate);
        owners.push(owner);
        inputs.push(CompiledInput {
            source,
            bypassed: inp.bypassed,
            chain,
            monitor_mode: inp.monitor_mode,
            atomic_meter: meter_for(inp.id.as_str(), channels),
        });
    }

    // The primary goes first: mirroring outputs copy the first output's post-chain signal.
    let ordered = state
        .outputs
        .iter()
        .filter(|o| o.is_primary)
        .chain(state.outputs.iter().filter(|o| !o.is_primary));
    let mut outputs = Vec::with_capacity(state.outputs.len());
    for out in ordered {
        let feed = if out.mirror_primary {
            OutputFeed::MirrorFirst
        } else {
            let prev_out = previous.and_then(|p| p.outputs.iter().find(|o| o.id == out.id));
            OutputFeed::Inputs(
                out.sources
                    .iter()
                    .filter_map(|src| {
                        let idx = state.inputs.iter().position(|i| &i.id == src)?;
                        let target = state
                            .heard_gain(out, src)
                            .unwrap_or(RouteGain::UNITY)
                            .linear();
                        let start = previous
                            .zip(prev_out.filter(|po| !po.mirror_primary))
                            .and_then(|(p, po)| p.heard_gain(po, src))
                            .map_or(target, RouteGain::linear);
                        let feed = RouteFeed::ramped(idx, start, target);
                        routes.push(RouteControl {
                            output: Some(out.id.clone()),
                            input: src.clone(),
                            target: feed.target(),
                        });
                        Some(feed)
                    })
                    .collect(),
            )
        };
        let owner = ChainOwner::Output(out.id.clone());
        let chain = pool.build_chain(&owner, &out.chain, &state.blocked_plugin_ids, rate);
        owners.push(owner);
        outputs.push(CompiledOutput {
            channels: out.channels,
            bypassed: out.bypassed,
            monitor_mode: out.monitor_mode,
            feed,
            chain,
            atomic_meter: meter_for(out.id.as_str(), out.channels),
        });
    }

    pool.retain_owners(&owners);
    let mut graph = CompiledGraph::new(rate, 4096, state.global_bypass, inputs, outputs);
    graph.sends = compile_sends(previous, state, &mut routes);
    (graph, meters, routes)
}

/// One entry per hardware input: the channels of the `playing` device it takes, or `None` when it
/// comes from another device (D58).
pub fn hardware_input_pairs(
    state: &AppState,
    playing: Option<&DeviceUid>,
) -> Vec<Option<ChannelPair>> {
    state
        .inputs
        .iter()
        .filter_map(|i| {
            let channels = i.hardware_channels()?;
            let own = i.device_uid().is_none_or(|uid| Some(uid) == playing);
            Some(own.then_some(channels))
        })
        .collect()
}

/// What the panel and `szctl` show. No wildcard arm: a new error needs a sentence of its own.
/// The panel's header label looks for the word "busy".
pub fn format_controller_error(err: &CoreAudioError) -> String {
    use sz_protocol::AttachStatus;
    match err {
        CoreAudioError::DriverRejected(AttachStatus::Busy, _) => {
            "The Sound Zero driver is busy with another copy of Sound Zero. Quit the other copy."
        }
        CoreAudioError::DriverRejected(AttachStatus::Refused, _) => {
            "The Sound Zero driver did not accept this copy of the app. Reinstall Sound Zero."
        }
        CoreAudioError::DriverRejected(AttachStatus::BadVersion, _) => {
            "The Sound Zero app and driver are different versions. Reinstall Sound Zero."
        }
        CoreAudioError::DriverRejected(AttachStatus::BadMessage | AttachStatus::Ok, _)
        | CoreAudioError::DriverNoReply => {
            "The Sound Zero driver is not responding. Sound Zero will keep trying."
        }
        CoreAudioError::DriverNotInstalled => {
            "The Sound Zero driver is not running. Install it in Settings."
        }
        CoreAudioError::DeviceNotFound => "Selected audio device is not connected.",
        CoreAudioError::InvalidDeviceUid => {
            "The selected output could not be recognized. Choose it again."
        }
        CoreAudioError::NoOutputChannels => {
            "This device has no output channels. Choose another output."
        }
        CoreAudioError::CoreAudioStartFailed(-14) => {
            "This output's sample rate or buffer size is not supported."
        }
        CoreAudioError::CoreAudioStartFailed(-15) => {
            "The Sound Zero driver could not switch to this output's sample rate."
        }
        CoreAudioError::CoreAudioStartFailed(code) => {
            return format!(
                "This output could not start. Sound Zero will keep trying. (Error {code})"
            );
        }
    }
    .to_owned()
}
