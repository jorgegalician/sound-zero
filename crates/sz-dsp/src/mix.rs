//! Real-time stereo audition monitoring (D22) and per-sample gain ramp smoothing (D21).
//! Thread: Audio (`#![no_std]`, zero allocations).

use sz_protocol::{MonitorMode, SampleRate};

/// Default smoothing duration in milliseconds for per-connection gain changes (~5 ms).
pub const GAIN_RAMP_MS: u32 = 5;

/// Computes the per-sample maximum gain step for a `GAIN_RAMP_MS` linear ramp from 0 to 1.
pub fn gain_ramp_step(sample_rate: SampleRate) -> f32 {
    let samples = (u64::from(sample_rate.hz()) * u64::from(GAIN_RAMP_MS)) / 1_000;
    #[allow(clippy::cast_precision_loss)]
    let denom = if samples == 0 {
        1.0_f32
    } else {
        samples as f32
    };
    1.0_f32 / denom
}

/// Advances `current` monotonically toward `target` by at most `step` without overshooting.
#[inline]
pub fn advance_gain(current: f32, target: f32, step: f32) -> f32 {
    if !current.is_finite() || !target.is_finite() || !step.is_finite() || step <= 0.0 {
        return if target.is_finite() {
            target.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
    let clamped_target = target.clamp(0.0, 1.0);
    let diff = clamped_target - current;
    if diff.abs() <= step {
        clamped_target
    } else if diff > 0.0 {
        (current + step).min(clamped_target)
    } else {
        (current - step).max(clamped_target)
    }
}

/// Applies the approved stereo audition monitoring equations (D22) in-place to a stereo pair:
/// - `Stereo`: `(l, r)`
/// - `Mono`: `(0.5 * (l + r), 0.5 * (l + r))`
/// - `Left`: `(l, l)`
/// - `Right`: `(r, r)`
/// - `Side`: `(0.5 * (l - r), 0.5 * (l - r))`
#[inline]
pub fn monitor_sample(mode: MonitorMode, l: f32, r: f32) -> (f32, f32) {
    match mode {
        MonitorMode::Stereo => (l, r),
        MonitorMode::Mono => {
            let m = f32::midpoint(l, r);
            (m, m)
        }
        MonitorMode::Left => (l, l),
        MonitorMode::Right => (r, r),
        MonitorMode::Side => {
            let s = f32::midpoint(l, -r);
            (s, s)
        }
    }
}

/// Applies `mode` in-place across a stereo block (zero allocations, RT-safe).
pub fn apply_monitor_mode(mode: MonitorMode, left: &mut [f32], right: &mut [f32]) {
    if mode == MonitorMode::Stereo {
        return;
    }
    for (l, r) in left.iter_mut().zip(right.iter_mut()) {
        let (nl, nr) = monitor_sample(mode, *l, *r);
        *l = nl;
        *r = nr;
    }
}
