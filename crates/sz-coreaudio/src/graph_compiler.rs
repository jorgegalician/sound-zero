//! Compiles desired `sz_model::AppState` into an immutable RT `sz_engine::CompiledGraph`
//! plus atomic per-output meter handles, hardware input pair list, and user-facing error formatting.
//! Thread: Main thread only.

use crate::CoreAudioError;
use crate::plugin_pool::PluginPool;
use std::sync::Arc;
use sz_dsp::StereoMeterState;
use sz_engine::meters::{AtomicOutputMeter, OutputMeterReading};
use sz_engine::{CompiledGraph, CompiledInput, CompiledOutput, InputSource, OutputFeed, RouteFeed};
use sz_model::{AppState, ChainOwner, InputKind};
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

/// One node's levels since the previous read.
#[derive(Debug, Clone)]
pub struct NodeMeterReading {
    pub node_id: String,
    pub reading: OutputMeterReading,
}

/// Compiles desired `AppState` into an immutable RT `CompiledGraph`, the hardware input pairs
/// the IO layer must capture, and one meter per input and output node.
pub fn compile_graph(
    state: &AppState,
    pool: &mut PluginPool,
    rate: SampleRate,
) -> (CompiledGraph, Vec<ChannelPair>, Vec<NodeMeter>) {
    compile_graph_transition(None, state, pool, rate)
}

/// Compiles `state` with optional `previous` state so changed per-connection route gains ramp
/// smoothly from their previous linear gain across the hot-swap (D21).
pub fn compile_graph_transition(
    previous: Option<&AppState>,
    state: &AppState,
    pool: &mut PluginPool,
    rate: SampleRate,
) -> (CompiledGraph, Vec<ChannelPair>, Vec<NodeMeter>) {
    pool.clear_load_error();
    let hw_pairs = hardware_input_pairs(state);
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
            meter: StereoMeterState::new(rate),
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
                        let target = out.route_gain(src).unwrap_or(RouteGain::UNITY).linear();
                        let start = prev_out
                            .filter(|po| !po.mirror_primary)
                            .and_then(|po| po.route_gain(src))
                            .map_or(target, RouteGain::linear);
                        Some(RouteFeed::ramped(idx, start, target))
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
            meter: StereoMeterState::new(rate),
            atomic_meter: meter_for(out.id.as_str(), out.channels),
        });
    }

    pool.retain_owners(&owners);
    let graph = CompiledGraph::new(rate, 4096, state.global_bypass, inputs, outputs);
    (graph, hw_pairs, meters)
}

pub fn hardware_input_pairs(state: &AppState) -> Vec<ChannelPair> {
    state
        .inputs
        .iter()
        .filter_map(|i| match i.kind {
            InputKind::Hardware { channels } => Some(channels),
            InputKind::System => None,
        })
        .collect()
}

pub fn format_controller_error(err: &CoreAudioError) -> String {
    match err {
        CoreAudioError::DriverRejected(sz_protocol::AttachStatus::Busy, _) => {
            "Driver busy: another Sound Zero process (such as sz-engine-cli) is currently attached."
                .to_owned()
        }
        CoreAudioError::DriverRejected(sz_protocol::AttachStatus::Refused, _) => {
            "Driver refused attach: app signature or path is not readable by _coreaudiod."
                .to_owned()
        }
        CoreAudioError::DriverNotInstalled => {
            "SoundZero.driver is not installed or loaded in coreaudiod.".to_owned()
        }
        CoreAudioError::DriverRejected(sz_protocol::AttachStatus::BadVersion, _) => {
            "Update the Sound Zero driver and app together to match their protocol versions."
                .to_owned()
        }
        CoreAudioError::CoreAudioStartFailed(-14) => {
            "Cannot read a supported device rate, transport or buffer size.".to_owned()
        }
        CoreAudioError::CoreAudioStartFailed(-15) => {
            "Virtual driver rejected the hardware sample rate.".to_owned()
        }
        CoreAudioError::DeviceNotFound => "Selected audio device is not connected.".to_owned(),
        other => format!("Audio session error: {other:?}"),
    }
}
