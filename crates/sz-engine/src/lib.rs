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

/// One compiled output branch (Primary or Secondary output pair on the active interface).
pub struct CompiledOutput {
    pub channels: ChannelPair,
    pub bypassed: bool,
    pub reads_system: bool,
    pub hardware_input_indices: Vec<usize>,
    pub chain: Vec<Box<dyn AudioProcessor>>,
    pub meter: StereoMeterState,
    pub atomic_meter: Option<Arc<AtomicOutputMeter>>,
}

impl core::fmt::Debug for CompiledOutput {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CompiledOutput")
            .field("channels", &self.channels)
            .field("bypassed", &self.bypassed)
            .field("reads_system", &self.reads_system)
            .field("hardware_input_indices", &self.hardware_input_indices)
            .field("chain_len", &self.chain.len())
            .field("meter", &self.meter)
            .field("has_atomic_meter", &self.atomic_meter.is_some())
            .finish()
    }
}

/// Pre-allocated, fixed-topology audio graph executed on the audio callback thread.
/// All scratch buffers are allocated on the Main thread when building the graph so
/// `process_block_rt` performs **zero** heap allocations (proven by `rt_alloc_trap` tests).
#[derive(Debug)]
pub struct CompiledGraph {
    pub sample_rate: SampleRate,
    pub global_bypass: bool,
    pub outputs: Vec<CompiledOutput>,
    scratch_left: Vec<f32>,
    scratch_right: Vec<f32>,
}

impl CompiledGraph {
    pub fn new(
        sample_rate: SampleRate,
        max_block_frames: usize,
        global_bypass: bool,
        outputs: Vec<CompiledOutput>,
    ) -> Self {
        Self {
            sample_rate,
            global_bypass,
            outputs,
            scratch_left: vec![0.0; max_block_frames],
            scratch_right: vec![0.0; max_block_frames],
        }
    }

    /// Real-time audio callback step.
    /// Mixes configured inputs (`system` + `hardware_inputs`) into each output's channel pair
    /// in `device_out_channels`, runs the output's plug-in chain unless bypassed, and updates meters.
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
            .min(self.scratch_left.len())
            .min(self.scratch_right.len());

        for out in &mut self.outputs {
            let (Some(sl), Some(sr)) = (
                self.scratch_left.get_mut(..frames),
                self.scratch_right.get_mut(..frames),
            ) else {
                continue;
            };

            sl.fill(0.0);
            sr.fill(0.0);

            if out.reads_system {
                for (dst, &src) in sl.iter_mut().zip(system_left.iter().take(frames)) {
                    *dst += src;
                }
                for (dst, &src) in sr.iter_mut().zip(system_right.iter().take(frames)) {
                    *dst += src;
                }
            }

            for &hw_idx in &out.hardware_input_indices {
                if let Some(&(hw_l, hw_r)) = hardware_inputs.get(hw_idx) {
                    for (dst, &src) in sl.iter_mut().zip(hw_l.iter().take(frames)) {
                        *dst += src;
                    }
                    for (dst, &src) in sr.iter_mut().zip(hw_r.iter().take(frames)) {
                        *dst += src;
                    }
                }
            }

            if !self.global_bypass && !out.bypassed {
                for proc in &mut out.chain {
                    proc.process_rt(sl, sr);
                }
            }

            out.meter.reset_peaks();
            out.meter.process_block(sl, sr);
            if let Some(ref pub_meter) = out.atomic_meter {
                pub_meter.publish_rt(&out.meter);
            }

            let left_ch = usize::from(out.channels.left());
            let right_ch = usize::from(out.channels.right());
            if let Some(dst_l) = device_out_channels.get_mut(left_ch) {
                let n = frames.min(dst_l.len());
                if let (Some(d), Some(s)) = (dst_l.get_mut(..n), sl.get(..n)) {
                    d.copy_from_slice(s);
                }
            }
            if let Some(dst_r) = device_out_channels.get_mut(right_ch) {
                let n = frames.min(dst_r.len());
                if let (Some(d), Some(s)) = (dst_r.get_mut(..n), sr.get(..n)) {
                    d.copy_from_slice(s);
                }
            }
        }
    }
}
