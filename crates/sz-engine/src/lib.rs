//! Real-time audio graph executor with immutable graph configuration and zero-allocation
//! audio callback path (Invariant I2).
//! Thread: Graph construction on Main thread; `process_block_rt` strictly on Audio thread.

#![forbid(unsafe_code)]

pub mod diag;
mod loudness;
pub mod meters;
pub mod mix;
use loudness::Loudness;
pub use mix::RouteFeed;

use crate::meters::AtomicOutputMeter;
use std::sync::Arc;
use sz_dsp::{StereoMeterState, apply_monitor_mode, gain_ramp_step};
use sz_protocol::{ChannelPair, MonitorMode, SampleRate};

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
#[derive(Debug, Clone, PartialEq)]
pub enum OutputFeed {
    /// Weighted sum of these processed inputs (each with its own smoothed gain, D21).
    Inputs(Vec<RouteFeed>),
    /// The first output's signal after its chain ("Mirror main"). The compiler puts the primary
    /// output first; a first output set to mirror plays silence.
    MirrorFirst,
}

/// One compiled output branch (Primary or Secondary output pair on the active interface).
pub struct CompiledOutput {
    pub channels: ChannelPair,
    pub bypassed: bool,
    pub monitor_mode: MonitorMode,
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
            .field("monitor_mode", &self.monitor_mode)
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

fn copy_or_zero(dst: &mut [f32], src: &[f32]) {
    if let Some(data) = src.get(..dst.len()) {
        dst.copy_from_slice(data);
    } else {
        dst.fill(0.0);
        add_into(dst, src);
    }
}
fn add_into(dst: &mut [f32], src: &[f32]) {
    for (d, &s) in dst.iter_mut().zip(src) {
        *d += s;
    }
}

fn run_chain_and_sanitize(
    chain: &mut [Box<dyn AudioProcessor>],
    process: bool,
    left: &mut [f32],
    right: &mut [f32],
) {
    if process {
        for proc in chain {
            proc.process_rt(left, right);
        }
    }
    for x in left.iter_mut().chain(right.iter_mut()) {
        if !x.is_finite() || x.abs() > 64.0 {
            *x = 0.0;
        }
    }
}

fn publish_meter(
    meter: &mut StereoMeterState,
    loudness: &mut Loudness,
    atomic: Option<&Arc<AtomicOutputMeter>>,
    left: &[f32],
    right: &[f32],
) {
    meter.reset_peaks();
    meter.process_block(left, right);
    if let Some(pub_meter) = atomic {
        pub_meter.publish_rt(meter, loudness.power(left, right));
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
    gain_step: f32,
    input_bufs: Vec<StereoBuf>,
    levels: Vec<Loudness>,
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
            gain_step: gain_ramp_step(sample_rate),
            levels: (0..inputs.len() + outputs.len())
                .map(|_| Loudness::new(sample_rate))
                .collect(),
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

    /// Updates a connected route's target gain in-place (smoothed over ~5 ms in `process_block_rt`).
    pub fn set_route_target_gain(&mut self, output_idx: usize, input_idx: usize, target_gain: f32) {
        if let Some(out) = self.outputs.get_mut(output_idx)
            && let OutputFeed::Inputs(routes) = &mut out.feed
        {
            for r in routes {
                if r.input_index == input_idx {
                    r.target_gain = target_gain.clamp(0.0, 1.0);
                }
            }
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

        let mut levels = self.levels.iter_mut();
        for ((inp, buf), level) in self
            .inputs
            .iter_mut()
            .zip(&mut self.input_bufs)
            .zip(&mut levels)
        {
            let (Some(l), Some(r)) = (buf.left.get_mut(..frames), buf.right.get_mut(..frames))
            else {
                continue;
            };

            let src = match inp.source {
                InputSource::System => Some((system_left, system_right)),
                InputSource::Hardware(idx) => hardware_inputs.get(idx).copied(),
            };
            if let Some((sl, sr)) = src {
                copy_or_zero(l, sl);
                copy_or_zero(r, sr);
            } else {
                l.fill(0.0);
                r.fill(0.0);
            }
            run_chain_and_sanitize(&mut inp.chain, active && !inp.bypassed, l, r);
            publish_meter(&mut inp.meter, level, inp.atomic_meter.as_ref(), l, r);
        }

        let (Some(ml), Some(mr)) = (
            self.mirror.left.get_mut(..frames),
            self.mirror.right.get_mut(..frames),
        ) else {
            return;
        };
        let mirror_needed = self
            .outputs
            .iter()
            .any(|o| o.feed == OutputFeed::MirrorFirst);
        let mut main = ChannelPair::PAIR_1_2;

        for ((idx, out), level) in self.outputs.iter_mut().enumerate().zip(levels) {
            let fits = usize::from(out.channels.right()) < device_out_channels.len();
            if idx == 0 && fits {
                main = out.channels;
            }
            if idx > 0 && (!fits || main.overlaps(out.channels)) {
                continue;
            }
            let channels = if idx == 0 { main } else { out.channels };
            let (Some(sl), Some(sr)) = (
                self.scratch.left.get_mut(..frames),
                self.scratch.right.get_mut(..frames),
            ) else {
                continue;
            };

            mix_feed(
                &mut out.feed,
                idx,
                &self.input_bufs,
                sl,
                sr,
                ml,
                mr,
                self.gain_step,
            );
            run_chain_and_sanitize(&mut out.chain, active && !out.bypassed, sl, sr);
            // Mirror tap sits immediately after Main's chain and BEFORE Main's listening monitor
            // mode (D22), so auditioning Mono/Side on Main never alters mirrored secondary outputs.
            if idx == 0 && mirror_needed {
                ml.copy_from_slice(sl);
                mr.copy_from_slice(sr);
            }
            apply_monitor_mode(out.monitor_mode, sl, sr);
            publish_meter(&mut out.meter, level, out.atomic_meter.as_ref(), sl, sr);

            for (ch, src) in [(channels.left(), &*sl), (channels.right(), &*sr)] {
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

#[allow(clippy::too_many_arguments)]
fn mix_feed(
    feed: &mut OutputFeed,
    idx: usize,
    inputs: &[StereoBuf],
    sl: &mut [f32],
    sr: &mut [f32],
    ml: &[f32],
    mr: &[f32],
    gain_step: f32,
) {
    match feed {
        OutputFeed::Inputs(routes) => {
            sl.fill(0.0);
            sr.fill(0.0);
            for route in routes {
                if let Some(buf) = inputs.get(route.input_index) {
                    mix::add_scaled(sl, sr, &buf.left, &buf.right, route, gain_step);
                }
            }
        }
        OutputFeed::MirrorFirst if idx == 0 => {
            sl.fill(0.0);
            sr.fill(0.0);
        }
        OutputFeed::MirrorFirst => {
            sl.copy_from_slice(ml);
            sr.copy_from_slice(mr);
        }
    }
}
