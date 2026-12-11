//! Real-time audio graph executor with immutable graph configuration and zero-allocation
//! audio callback path (Invariant I2).
//! Thread: Graph construction on Main thread; `process_block_rt` strictly on Audio thread.

#![forbid(unsafe_code)]

pub mod diag;
pub mod meters;

use crate::meters::AtomicOutputMeter;
use std::sync::Arc;
use sz_dsp::StereoMeterState;
use sz_protocol::{ChannelPair, SampleRate};

/// Narrow real-time audio plug-in boundary (AU / VST3 adapters implement this behind C ABI).
pub trait AudioProcessor: Send {
    /// Processes `left` and `right` in-place. Must never allocate, lock, or block (Invariant I2).
    fn process_rt(&mut self, left: &mut [f32], right: &mut [f32]);

    /// Reported processing latency in frames.
    fn latency_frames(&self) -> u32 {
        0
    }
}

/// Simple deterministic gain processor used in tests & simulations.
#[derive(Debug, Clone, Copy)]
pub struct LinearGainProcessor {
    pub gain: f32,
}

impl AudioProcessor for LinearGainProcessor {
    fn process_rt(&mut self, left: &mut [f32], right: &mut [f32]) {
        for s in left.iter_mut() {
            *s *= self.gain;
        }
        for s in right.iter_mut() {
            *s *= self.gain;
        }
    }
}

/// Where an input node's signal comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputSource {
    /// The Sound Zero driver's loopback (everything macOS plays).
    System,
    /// Index into the `hardware_inputs` slice passed to `process_block_rt`.
    Hardware(usize),
}

/// One compiled input node: captured signal, then its own plug-in chain, then its meter.
pub struct CompiledInput {
    pub source: InputSource,
    pub bypassed: bool,
    pub chain: Vec<Box<dyn AudioProcessor>>,
    pub meter: StereoMeterState,
    pub atomic_meter: Option<Arc<AtomicOutputMeter>>,
}

impl core::fmt::Debug for CompiledInput {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CompiledInput")
            .field("source", &self.source)
            .field("bypassed", &self.bypassed)
            .field("chain_len", &self.chain.len())
            .finish_non_exhaustive()
    }
}

/// What an output plays before its own chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputFeed {
    /// Sum of these processed inputs (indices into `CompiledGraph::inputs`).
    Inputs(Vec<usize>),
    /// The first output's signal after its chain ("Mirror main"). The compiler puts the primary
    /// output first; a first output set to mirror plays silence.
    MirrorFirst,
}

/// One compiled output branch (Primary or Secondary output pair on the active interface).
pub struct CompiledOutput {
    pub channels: ChannelPair,
    pub bypassed: bool,
    pub feed: OutputFeed,
    pub chain: Vec<Box<dyn AudioProcessor>>,
    pub meter: StereoMeterState,
    pub atomic_meter: Option<Arc<AtomicOutputMeter>>,
}

impl core::fmt::Debug for CompiledOutput {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CompiledOutput")
            .field("channels", &self.channels)
            .field("bypassed", &self.bypassed)
            .field("feed", &self.feed)
            .field("chain_len", &self.chain.len())
            .field("meter", &self.meter)
            .field("has_atomic_meter", &self.atomic_meter.is_some())
            .finish()
    }
}

#[derive(Debug)]
struct StereoBuf {
    left: Vec<f32>,
    right: Vec<f32>,
}

impl StereoBuf {
    fn new(frames: usize) -> Self {
        Self {
            left: vec![0.0; frames],
            right: vec![0.0; frames],
        }
    }
}

fn add_into(dst: &mut [f32], src: &[f32]) {
    for (d, &s) in dst.iter_mut().zip(src) {
        *d += s;
    }
}

fn run_node(
    chain: &mut [Box<dyn AudioProcessor>],
    process: bool,
    meter: &mut StereoMeterState,
    atomic: Option<&Arc<AtomicOutputMeter>>,
    left: &mut [f32],
    right: &mut [f32],
) {
    if process {
        for proc in chain {
            proc.process_rt(left, right);
        }
    }
    meter.reset_peaks();
    meter.process_block(left, right);
    if let Some(pub_meter) = atomic {
        pub_meter.publish_rt(meter);
    }
}

/// Pre-allocated, fixed-topology audio graph executed on the audio callback thread.
/// All scratch buffers are allocated on the Main thread when building the graph so
/// `process_block_rt` performs **zero** heap allocations (proven by `rt_alloc_trap` tests).
#[derive(Debug)]
pub struct CompiledGraph {
    pub sample_rate: SampleRate,
    pub global_bypass: bool,
    pub inputs: Vec<CompiledInput>,
    pub outputs: Vec<CompiledOutput>,
    input_bufs: Vec<StereoBuf>,
    mirror: StereoBuf,
    scratch: StereoBuf,
}

impl CompiledGraph {
    pub fn new(
        sample_rate: SampleRate,
        max_block_frames: usize,
        global_bypass: bool,
        inputs: Vec<CompiledInput>,
        outputs: Vec<CompiledOutput>,
    ) -> Self {
        Self {
            sample_rate,
            global_bypass,
            input_bufs: inputs
                .iter()
                .map(|_| StereoBuf::new(max_block_frames))
                .collect(),
            inputs,
            outputs,
            mirror: StereoBuf::new(max_block_frames),
            scratch: StereoBuf::new(max_block_frames),
        }
    }

    /// Real-time audio callback step.
    /// 1. Each input captures its source (system loopback or a hardware pair) and runs its own
    ///    chain unless bypassed. 2. Each output sums its inputs (or copies the first output's
    ///    post-chain signal when mirroring), runs its chain unless bypassed, and writes its pair
    ///    in `device_out_channels`. Every node publishes its meter.
    ///
    /// ZERO heap allocations, ZERO locks, ZERO syscalls (Invariant I2).
    pub fn process_block_rt(
        &mut self,
        system_left: &[f32],
        system_right: &[f32],
        hardware_inputs: &[(&[f32], &[f32])],
        device_out_channels: &mut [&mut [f32]],
    ) {
        let frames = system_left
            .len()
            .min(system_right.len())
            .min(self.scratch.left.len());
        let active = !self.global_bypass;

        for (inp, buf) in self.inputs.iter_mut().zip(&mut self.input_bufs) {
            let (Some(l), Some(r)) = (buf.left.get_mut(..frames), buf.right.get_mut(..frames))
            else {
                continue;
            };
            l.fill(0.0);
            r.fill(0.0);
            let src = match inp.source {
                InputSource::System => Some((system_left, system_right)),
                InputSource::Hardware(idx) => hardware_inputs.get(idx).copied(),
            };
            if let Some((sl, sr)) = src {
                add_into(l, sl);
                add_into(r, sr);
            }
            run_node(
                &mut inp.chain,
                active && !inp.bypassed,
                &mut inp.meter,
                inp.atomic_meter.as_ref(),
                l,
                r,
            );
        }

        let (Some(ml), Some(mr)) = (
            self.mirror.left.get_mut(..frames),
            self.mirror.right.get_mut(..frames),
        ) else {
            return;
        };
        ml.fill(0.0);
        mr.fill(0.0);

        for (idx, out) in self.outputs.iter_mut().enumerate() {
            let (Some(sl), Some(sr)) = (
                self.scratch.left.get_mut(..frames),
                self.scratch.right.get_mut(..frames),
            ) else {
                continue;
            };
            sl.fill(0.0);
            sr.fill(0.0);
            match &out.feed {
                OutputFeed::Inputs(indices) => {
                    for &i in indices {
                        if let Some(buf) = self.input_bufs.get(i) {
                            add_into(sl, &buf.left);
                            add_into(sr, &buf.right);
                        }
                    }
                }
                OutputFeed::MirrorFirst => {
                    sl.copy_from_slice(ml);
                    sr.copy_from_slice(mr);
                }
            }
            run_node(
                &mut out.chain,
                active && !out.bypassed,
                &mut out.meter,
                out.atomic_meter.as_ref(),
                sl,
                sr,
            );
            if idx == 0 {
                ml.copy_from_slice(sl);
                mr.copy_from_slice(sr);
            }

            for (ch, src) in [(out.channels.left(), &*sl), (out.channels.right(), &*sr)] {
                if let Some(dst) = device_out_channels.get_mut(usize::from(ch)) {
                    let n = frames.min(dst.len());
                    if let (Some(d), Some(s)) = (dst.get_mut(..n), src.get(..n)) {
                        d.copy_from_slice(s);
                    }
                }
            }
        }
    }
}
