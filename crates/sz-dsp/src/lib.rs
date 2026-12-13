//! Pure `#![no_std]` real-time audio math: lock-free ring indexing, latency/safety-offset
//! budgeting, and peak/LUFS metering.
//! Thread: Audio (real-time safe — no allocations, no locks, no syscalls).

#![no_std]
#![forbid(unsafe_code)]

pub mod mix;

pub use mix::{GAIN_RAMP_MS, advance_gain, apply_monitor_mode, gain_ramp_step, monitor_sample};
use sz_protocol::{RingCapacityFrames, SafetyOffsetFrames, SampleRate};

/// Maps a monotonic 64-bit sample position into a power-of-two ring buffer slot index.
pub const fn ring_slot(sample_pos: u64, capacity: RingCapacityFrames) -> usize {
    #[allow(clippy::cast_possible_truncation)]
    let idx = (sample_pos & capacity.mask()) as usize;
    idx
}

/// Computes unread frames between producer (`write_pos`) and consumer (`read_pos`),
/// handling monotonic wrapping and clamping overflow/underrun cleanly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingReadStatus {
    /// `available` frames are ready to read safely (`available <= capacity`).
    Ready { available: u32 },
    /// Producer has not caught up to `read_pos` (`missing` frames short).
    Underrun { missing: u64 },
    /// Producer lapped the consumer (`dropped` frames overwritten).
    Overrun { dropped: u64 },
}

pub const fn inspect_ring(
    write_pos: u64,
    read_pos: u64,
    needed_frames: u32,
    capacity: RingCapacityFrames,
) -> RingReadStatus {
    let diff = write_pos.wrapping_sub(read_pos);
    let cap = capacity.frames() as u64;

    // Interpret distances > half the u64 space as consumer ahead of producer (underrun).
    if diff > (u64::MAX / 2) {
        let missing = read_pos.wrapping_sub(write_pos);
        return RingReadStatus::Underrun { missing };
    }
    if diff > cap {
        return RingReadStatus::Overrun {
            dropped: diff - cap,
        };
    }
    if diff < (needed_frames as u64) {
        return RingReadStatus::Underrun {
            missing: (needed_frames as u64) - diff,
        };
    }

    #[allow(clippy::cast_possible_truncation)]
    RingReadStatus::Ready {
        available: diff as u32,
    }
}

/// Added latency of the system-audio path versus playing directly on the interface (Invariant I4).
///
/// The virtual device's safety offset already *contains* the hardware buffer: the app's extra
/// IO hop (read ring -> hardware) is exactly what `compute_safety_floor` reserves as
/// `buffer + headroom`. Adding the buffer again would double-count it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatencyBreakdown {
    pub safety_offset_frames: u32,
    pub plugin_latency_frames: u32,
    pub sample_rate_hz: u32,
}

impl LatencyBreakdown {
    pub const fn new(
        sample_rate: SampleRate,
        safety_offset: SafetyOffsetFrames,
        plugin_latency_frames: u32,
    ) -> Self {
        Self {
            safety_offset_frames: safety_offset.frames(),
            plugin_latency_frames,
            sample_rate_hz: sample_rate.hz(),
        }
    }

    pub const fn total_frames(&self) -> u64 {
        (self.safety_offset_frames as u64) + (self.plugin_latency_frames as u64)
    }

    /// Added latency in milliseconds (excluding external hardware DAC latency).
    pub fn total_ms(&self) -> f64 {
        #[allow(clippy::cast_precision_loss)]
        let frames = self.total_frames() as f64;
        (frames * 1_000.0) / f64::from(self.sample_rate_hz)
    }
}

/// Computes `(initial_safety, min_safety_frames)` from the hardware's *actual* buffer size
/// and whether the output transport is wireless (Bluetooth / `AirPlay`).
///
/// - Wired interfaces (USB/Thunderbolt/Built-in): tight low-latency floor (`buf + 16`, initial `buf + 32`)
///   preserving Invariant I4 (`<= 2.0 ms` at 64 frames / 48 kHz).
/// - Wireless reserves 21.33 ms beyond the native block, scaled with sample rate.
pub const fn compute_safety_floor(
    actual_buffer_frames: u32,
    is_wireless: bool,
) -> (SafetyOffsetFrames, u32) {
    safety_for_rate(actual_buffer_frames, is_wireless, SampleRate::HZ_48000)
}

pub const fn safety_for_rate(
    actual_buffer_frames: u32,
    is_wireless: bool,
    rate: SampleRate,
) -> (SafetyOffsetFrames, u32) {
    let reserve = (rate.hz() * 1024).div_ceil(48000);
    let min_raw = actual_buffer_frames.saturating_add(if is_wireless { reserve } else { 16 });
    let init_raw = actual_buffer_frames.saturating_add(if is_wireless { reserve } else { 32 });
    let min_clamped = SafetyOffsetFrames::clamp(min_raw).frames();
    let initial = SafetyOffsetFrames::clamp(init_raw);
    (initial, min_clamped)
}

/// Adaptive safety-offset tuner: widens quickly on underrun, tightens slowly after stable epochs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SafetyOffsetTuner {
    current: SafetyOffsetFrames,
    min_frames: u32,
    stable_callbacks: u32,
}

impl SafetyOffsetTuner {
    pub const STEP_UP_FRAMES: u32 = 16;
    pub const STEP_DOWN_FRAMES: u32 = 4;
    pub const STABLE_CALLBACKS_BEFORE_TIGHTEN: u32 = 2_000;

    pub const fn new(initial: SafetyOffsetFrames, min_frames: u32) -> Self {
        let clamped_min = SafetyOffsetFrames::clamp(min_frames).frames();
        let current = if initial.frames() < clamped_min {
            SafetyOffsetFrames::clamp(clamped_min)
        } else {
            initial
        };
        Self {
            current,
            min_frames: clamped_min,
            stable_callbacks: 0,
        }
    }

    pub const fn current(&self) -> SafetyOffsetFrames {
        self.current
    }

    pub const fn on_underrun(&mut self) -> SafetyOffsetFrames {
        self.widen(Self::STEP_UP_FRAMES)
    }

    pub const fn widen(&mut self, frames: u32) -> SafetyOffsetFrames {
        self.stable_callbacks = 0;
        let next = self.current.frames().saturating_add(frames);
        self.current = SafetyOffsetFrames::clamp(next);
        self.current
    }

    pub const fn on_clean_callback(&mut self) -> SafetyOffsetFrames {
        self.stable_callbacks = self.stable_callbacks.saturating_add(1);
        if self.stable_callbacks >= Self::STABLE_CALLBACKS_BEFORE_TIGHTEN {
            self.stable_callbacks = 0;
            let decreased = self.current.frames().saturating_sub(Self::STEP_DOWN_FRAMES);
            let target = if decreased < self.min_frames {
                self.min_frames
            } else {
                decreased
            };
            self.current = SafetyOffsetFrames::clamp(target);
        }
        self.current
    }
}

/// Stereo peak & energy accumulator for real-time metering (no allocations, NaN-safe).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StereoMeterState {
    peak_left: f32,
    peak_right: f32,
    mean_square_ema: f32,
    ema_alpha: f32,
}

impl StereoMeterState {
    /// Creates a meter tuned for short-term (~3 s) energy tracking at `sample_rate`.
    pub fn new(sample_rate: SampleRate) -> Self {
        // Approximate 3-second time constant alpha per sample: 1 / (3 * sr)
        #[allow(clippy::cast_precision_loss)]
        let alpha = 1.0_f32 / (3.0_f32 * (sample_rate.hz() as f32));
        Self {
            peak_left: 0.0,
            peak_right: 0.0,
            mean_square_ema: 0.0,
            ema_alpha: alpha,
        }
    }

    /// Loudest sample the meter accepts (+120 dBFS). Anything beyond is plug-in garbage; without
    /// the clamp a finite 1e20 squares to `inf` and turns the mean square NaN for good (Kani find).
    pub const MAX_SAMPLE: f32 = 1.0e6;

    /// Processes a stereo audio block. Non-finite samples are sanitized to 0.0 and finite ones
    /// clamped to `±MAX_SAMPLE`.
    pub fn process_block(&mut self, left: &[f32], right: &[f32]) {
        for (&l_raw, &r_raw) in left.iter().zip(right.iter()) {
            let l = Self::sanitize(l_raw);
            let r = Self::sanitize(r_raw);
            let al = l.abs();
            let ar = r.abs();
            if al > self.peak_left {
                self.peak_left = al;
            }
            if ar > self.peak_right {
                self.peak_right = ar;
            }
            let power = f32::midpoint(l * l, r * r);
            self.mean_square_ema += self.ema_alpha * (power - self.mean_square_ema);
        }
    }

    const fn sanitize(x: f32) -> f32 {
        if x.is_finite() {
            x.clamp(-Self::MAX_SAMPLE, Self::MAX_SAMPLE)
        } else {
            0.0
        }
    }

    pub const fn peak_left(&self) -> f32 {
        self.peak_left
    }

    pub const fn peak_right(&self) -> f32 {
        self.peak_right
    }

    pub const fn mean_square(&self) -> f32 {
        self.mean_square_ema
    }

    pub const fn reset_peaks(&mut self) {
        self.peak_left = 0.0;
        self.peak_right = 0.0;
    }
}

#[cfg(kani)]
mod proofs;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
