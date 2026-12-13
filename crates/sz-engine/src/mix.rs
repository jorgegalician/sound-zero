//! Per-connection smoothed route gain mixing for `sz-engine` (D21, Invariant I2).
//! Thread: Audio (`process_block_rt` — zero allocations, zero locks).

use sz_dsp::advance_gain;

/// One connected input feeding an output with smoothed per-connection attenuation (D21).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RouteFeed {
    pub input_index: usize,
    pub current_gain: f32,
    pub target_gain: f32,
}

impl RouteFeed {
    pub const fn unity(input_index: usize) -> Self {
        Self::steady(input_index, 1.0)
    }

    pub const fn steady(input_index: usize, gain: f32) -> Self {
        let clamped = gain.clamp(0.0, 1.0);
        Self {
            input_index,
            current_gain: clamped,
            target_gain: clamped,
        }
    }

    pub const fn ramped(input_index: usize, from_gain: f32, target_gain: f32) -> Self {
        Self {
            input_index,
            current_gain: from_gain.clamp(0.0, 1.0),
            target_gain: target_gain.clamp(0.0, 1.0),
        }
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
    let target = route.target_gain.clamp(0.0, 1.0);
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
