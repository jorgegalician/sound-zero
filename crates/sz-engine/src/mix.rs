//! Per-connection smoothed route gain mixing for `sz-engine` (D21, Invariant I2).
//! Thread: Audio (`process_block_rt` — zero allocations, zero locks).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use sz_dsp::advance_gain;

/// A route's target gain (0..=1), shared so the Main thread can move it while the graph plays.
/// Wait-free on both sides; the Audio thread reads it once per block and ramps towards it.
#[derive(Debug, Clone)]
pub struct RouteTarget(Arc<AtomicU32>);

impl RouteTarget {
    fn new(gain: f32) -> Self {
        Self(Arc::new(AtomicU32::new(gain.clamp(0.0, 1.0).to_bits())))
    }

    pub fn set(&self, gain: f32) {
        self.0
            .store(gain.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// One connected input feeding an output with smoothed per-connection attenuation (D21).
#[derive(Debug)]
pub struct RouteFeed {
    pub input_index: usize,
    current_gain: f32,
    target: RouteTarget,
}

impl RouteFeed {
    pub fn unity(input_index: usize) -> Self {
        Self::ramped(input_index, 1.0, 1.0)
    }

    pub fn ramped(input_index: usize, from_gain: f32, target_gain: f32) -> Self {
        Self {
            input_index,
            current_gain: from_gain.clamp(0.0, 1.0),
            target: RouteTarget::new(target_gain),
        }
    }

    /// Handle for changing this route's gain without rebuilding the graph (D32).
    pub fn target(&self) -> RouteTarget {
        self.target.clone()
    }
}

pub(crate) fn add_scaled(
    dst_l: &mut [f32],
    dst_r: &mut [f32],
    src_l: &[f32],
    src_r: &[f32],
    route: &mut RouteFeed,
    gain_step: f32,
) {
    let target = route.target.get();
    if (route.current_gain - target).abs() <= f32::EPSILON {
        route.current_gain = target;
        if target == 0.0 {
            return;
        }
        if (target - 1.0).abs() <= f32::EPSILON {
            for (d, &s) in dst_l.iter_mut().zip(src_l) {
                *d += s;
            }
            for (d, &s) in dst_r.iter_mut().zip(src_r) {
                *d += s;
            }
        } else {
            for (d, &s) in dst_l.iter_mut().zip(src_l) {
                *d += s * target;
            }
            for (d, &s) in dst_r.iter_mut().zip(src_r) {
                *d += s * target;
            }
        }
        return;
    }

    let mut cur = route.current_gain;
    for (((dl, dr), &sl), &sr) in dst_l.iter_mut().zip(dst_r.iter_mut()).zip(src_l).zip(src_r) {
        cur = advance_gain(cur, target, gain_step);
        *dl += sl * cur;
        *dr += sr * cur;
    }
    route.current_gain = cur;
}
