//! Pure `#![no_std]` real-time audio math: lock-free ring indexing, latency/safety-offset
//! budgeting, and peak/LUFS metering.
//! Thread: Audio (real-time safe — no allocations, no locks, no syscalls).

#![no_std]
#![forbid(unsafe_code)]

use sz_protocol::{BufferFrames, RingCapacityFrames, SafetyOffsetFrames, SampleRate};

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

/// End-to-end latency breakdown for an output path (Invariant I4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatencyBreakdown {
    pub buffer_frames: u32,
    pub safety_offset_frames: u32,
    pub plugin_latency_frames: u32,
    pub sample_rate_hz: u32,
}

impl LatencyBreakdown {
    pub const fn new(
        sample_rate: SampleRate,
        buffer: BufferFrames,
        safety_offset: SafetyOffsetFrames,
        plugin_latency_frames: u32,
    ) -> Self {
        Self {
            buffer_frames: buffer.frames(),
            safety_offset_frames: safety_offset.frames(),
            plugin_latency_frames,
            sample_rate_hz: sample_rate.hz(),
        }
    }

    pub const fn total_frames(&self) -> u64 {
        (self.buffer_frames as u64)
            + (self.safety_offset_frames as u64)
            + (self.plugin_latency_frames as u64)
    }

    /// Added latency in milliseconds (excluding external hardware DAC latency).
    pub fn total_ms(&self) -> f64 {
        #[allow(clippy::cast_precision_loss)]
        let frames = self.total_frames() as f64;
        (frames * 1_000.0) / f64::from(self.sample_rate_hz)
    }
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
        self.stable_callbacks = 0;
        let next = self.current.frames().saturating_add(Self::STEP_UP_FRAMES);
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

    /// Processes a stereo audio block. Non-finite samples are sanitized to 0.0.
    pub fn process_block(&mut self, left: &[f32], right: &[f32]) {
        for (&l_raw, &r_raw) in left.iter().zip(right.iter()) {
            let l = if l_raw.is_finite() { l_raw } else { 0.0 };
            let r = if r_raw.is_finite() { r_raw } else { 0.0 };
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

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// High-precision f64 reference implementation for differential testing (Layer 3).
    fn reference_meter_f64(
        left: &[f32],
        right: &[f32],
        sample_rate: SampleRate,
    ) -> (f64, f64, f64) {
        let alpha = 1.0_f64 / (3.0_f64 * f64::from(sample_rate.hz()));
        let mut pl = 0.0_f64;
        let mut pr = 0.0_f64;
        let mut ema = 0.0_f64;
        for (&l_raw, &r_raw) in left.iter().zip(right.iter()) {
            let l = if l_raw.is_finite() {
                f64::from(l_raw)
            } else {
                0.0
            };
            let r = if r_raw.is_finite() {
                f64::from(r_raw)
            } else {
                0.0
            };
            pl = pl.max(l.abs());
            pr = pr.max(r.abs());
            let power = f64::midpoint(l * l, r * r);
            ema += alpha * (power - ema);
        }
        (pl, pr, ema)
    }

    #[test]
    fn latency_at_64_frames_48khz_meets_i4_budget() {
        let lb = LatencyBreakdown::new(
            SampleRate::HZ_48000,
            BufferFrames::F64,
            SafetyOffsetFrames::clamp(16),
            4_096,
        );
        assert_eq!(lb.total_frames(), 4_176);
        let expected_ms = 4_176.0 * 1_000.0 / 48_000.0;
        assert!((lb.total_ms() - expected_ms).abs() < 1e-9);

        let zero_plugin = LatencyBreakdown::new(
            SampleRate::HZ_48000,
            BufferFrames::F64,
            SafetyOffsetFrames::clamp(16),
            0,
        );
        // 80 frames @ 48 kHz = 1.666... ms <= 2.0 ms (Invariant I4)
        assert!((zero_plugin.total_ms() - (80_000.0 / 48_000.0)).abs() < 1e-9);
        assert!(zero_plugin.total_ms() <= 2.0);
    }

    #[test]
    fn ring_inspect_safety_tuner_and_meter_exact_boundaries() {
        let cap = RingCapacityFrames::DEFAULT;
        // Underrun: consumer ahead of producer (wraparound negative distance)
        assert_eq!(
            inspect_ring(100, 120, 64, cap),
            RingReadStatus::Underrun { missing: 20 }
        );
        // Underrun: producer ahead but fewer than needed frames
        assert_eq!(
            inspect_ring(130, 100, 64, cap),
            RingReadStatus::Underrun { missing: 34 }
        );
        // Ready: exact needed frames
        assert_eq!(
            inspect_ring(164, 100, 64, cap),
            RingReadStatus::Ready { available: 64 }
        );
        // Overrun: producer lapped ring capacity
        assert_eq!(
            inspect_ring(40_000, 0, 64, cap),
            RingReadStatus::Overrun {
                dropped: 40_000 - u64::from(cap.frames())
            }
        );

        // SafetyOffsetTuner: step up on underrun, tighten only after STABLE_CALLBACKS_BEFORE_TIGHTEN
        let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(80), 80);
        assert_eq!(tuner.on_underrun().frames(), 96);
        for _ in 0..(SafetyOffsetTuner::STABLE_CALLBACKS_BEFORE_TIGHTEN - 1) {
            assert_eq!(tuner.on_clean_callback().frames(), 96);
        }
        assert_eq!(tuner.on_clean_callback().frames(), 92);
        // Never drops below min_frames
        let mut at_min = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(82), 80);
        for _ in 0..SafetyOffsetTuner::STABLE_CALLBACKS_BEFORE_TIGHTEN {
            let _ = at_min.on_clean_callback();
        }
        assert_eq!(at_min.current().frames(), 80);

        // StereoMeterState: reset_peaks clears peaks and silence decays EMA downward
        let mut meter = StereoMeterState::new(SampleRate::HZ_48000);
        meter.process_block(&[0.5; 64], &[0.25; 64]);
        assert!((meter.peak_left() - 0.5).abs() < 1e-6);
        assert!((meter.peak_right() - 0.25).abs() < 1e-6);
        let ema_hot = meter.mean_square();
        meter.reset_peaks();
        assert_eq!(meter.peak_left(), 0.0);
        assert_eq!(meter.peak_right(), 0.0);
        meter.process_block(&[0.0; 256], &[0.0; 256]);
        assert!(meter.mean_square() < ema_hot);
    }

    proptest! {
        #[test]
        fn ring_slot_always_within_capacity(pos in any::<u64>()) {
            let cap = RingCapacityFrames::DEFAULT;
            prop_assert!(ring_slot(pos, cap) < cap.frames() as usize);
        }

        #[test]
        fn ring_inspect_handles_u64_wraparound(
            read_pos in any::<u64>(),
            delta in 64u64..=32_768u64,
        ) {
            let cap = RingCapacityFrames::DEFAULT;
            let write_pos = read_pos.wrapping_add(delta);
            let status = inspect_ring(write_pos, read_pos, 64, cap);
            let ok = matches!(
                status,
                RingReadStatus::Ready { available } if u64::from(available) == delta
            );
            prop_assert!(ok);
        }

        #[test]
        fn safety_tuner_never_violates_bounds(
            events in proptest::collection::vec(any::<bool>(), 0..500),
            min_f in 0u32..128,
        ) {
            let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(min_f), min_f);
            for underrun in events {
                let val = if underrun {
                    tuner.on_underrun()
                } else {
                    tuner.on_clean_callback()
                };
                prop_assert!(val.frames() >= min_f);
                prop_assert!(val.frames() <= sz_protocol::MAX_SAFETY_OFFSET_FRAMES);
            }
        }

        /// Differential test: f32 RT meter matches f64 reference within tolerance.
        #[test]
        fn rt_meter_matches_f64_reference(
            samples in proptest::collection::vec((-1.0_f32..=1.0_f32, -1.0_f32..=1.0_f32), 1..512),
        ) {
            let mut left = [0.0_f32; 512];
            let mut right = [0.0_f32; 512];
            let n = samples.len();
            for (i, &(l, r)) in samples.iter().enumerate() {
                if let Some(slot) = left.get_mut(i) {
                    *slot = l;
                }
                if let Some(slot) = right.get_mut(i) {
                    *slot = r;
                }
            }
            let (Some(l_slice), Some(r_slice)) = (left.get(..n), right.get(..n)) else {
                return Ok(());
            };
            let mut rt = StereoMeterState::new(SampleRate::HZ_48000);
            rt.process_block(l_slice, r_slice);
            let (ref_l, ref_r, ref_ema) = reference_meter_f64(l_slice, r_slice, SampleRate::HZ_48000);

            prop_assert!((f64::from(rt.peak_left()) - ref_l).abs() < 1e-6);
            prop_assert!((f64::from(rt.peak_right()) - ref_r).abs() < 1e-6);
            prop_assert!((f64::from(rt.mean_square()) - ref_ema).abs() < 1e-5);
        }
    }
}
