//! Compiles desired `sz_model::AppState` into an immutable RT `sz_engine::CompiledGraph`
//! plus atomic per-output meter handles, hardware input pair list, and user-facing error formatting.
//! Thread: Main thread only.

use crate::CoreAudioError;
use crate::plugin_pool::PluginPool;
use std::sync::Arc;
use sz_dsp::StereoMeterState;
use sz_engine::meters::AtomicOutputMeter;
use sz_engine::{CompiledGraph, CompiledOutput};
use sz_model::{AppState, InputId, InputKind};
use sz_protocol::{ChannelPair, SampleRate};

/// Compiles desired `AppState` into an immutable RT `CompiledGraph`, hardware input pairs,
/// and atomic per-output meter handles.
pub fn compile_graph(
    state: &AppState,
    pool: &mut PluginPool,
    rate: SampleRate,
) -> (CompiledGraph, Vec<ChannelPair>, Vec<Arc<AtomicOutputMeter>>) {
    pool.clear_load_error();
    let mut hw_pairs = Vec::new();
    let mut hw_id_to_idx: Vec<(InputId, usize)> = Vec::new();
    for inp in &state.inputs {
        if let InputKind::Hardware { channels } = inp.kind {
            let idx = hw_pairs.len();
            hw_pairs.push(channels);
            hw_id_to_idx.push((inp.id.clone(), idx));
        }
    }

    let mut outputs = Vec::with_capacity(state.outputs.len());
    let mut meters = Vec::with_capacity(state.outputs.len());

    for out in &state.outputs {
        let reads_system = out.sources.iter().any(|s| *s == InputId::system());
        let mut hw_indices = Vec::new();
        for src in &out.sources {
            if let Some((_, idx)) = hw_id_to_idx.iter().find(|(id, _)| id == src) {
                hw_indices.push(*idx);
            }
        }
        let chain = pool.build_chain(&out.id, &out.chain, &state.blocked_plugin_ids, rate);
        let atomic_meter = Arc::new(AtomicOutputMeter::new(out.channels));
        meters.push(Arc::clone(&atomic_meter));
        outputs.push(CompiledOutput {
            channels: out.channels,
            bypassed: out.bypassed,
            reads_system,
            hardware_input_indices: hw_indices,
            chain,
            meter: StereoMeterState::new(rate),
            atomic_meter: Some(atomic_meter),
        });
    }

    let active_output_ids: Vec<_> = state.outputs.iter().map(|o| o.id.clone()).collect();
    pool.retain_outputs(&active_output_ids);

    let graph = CompiledGraph::new(rate, 4096, state.global_bypass, outputs);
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
        CoreAudioError::DeviceNotFound => "Selected audio device is not connected.".to_owned(),
        other => format!("Audio session error: {other:?}"),
    }
}
