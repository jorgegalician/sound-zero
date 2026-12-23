//! Pure `#![no_std]` real-time audio math: lock-free ring indexing, latency/safety-offset
//! budgeting, and peak metering.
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

/// Computes `(initial_safety, min_safety_frames, max_safety_frames)` from the hardware's *actual*
/// buffer size and whether the output transport is wireless (Bluetooth / `AirPlay`).
///
/// - Wired interfaces (USB/Thunderbolt/Built-in): tight low-latency floor (`buf + 16`, initial `buf + 32`)
///   preserving Invariant I4 (`<= 2.0 ms` at 64 frames / 48 kHz).
/// - Wireless reserves 21.33 ms beyond the native block, scaled with sample rate.
/// - Shortfalls may widen the reserve by four blocks, or by 5 ms (wired) / 50 ms (wireless) if that
///   is more, and no further: a longer gap is a paused producer, not late timing (D38).
pub const fn compute_safety_floor(
    actual_buffer_frames: u32,
    is_wireless: bool,
) -> (SafetyOffsetFrames, u32, u32) {
    safety_for_rate(actual_buffer_frames, is_wireless, SampleRate::HZ_48000)
}

pub const fn safety_for_rate(
    actual_buffer_frames: u32,
    is_wireless: bool,
    rate: SampleRate,
) -> (SafetyOffsetFrames, u32, u32) {
    let reserve = (rate.hz() * 1024).div_ceil(48000);
    let min_raw = actual_buffer_frames.saturating_add(if is_wireless { reserve } else { 16 });
    let init_raw = actual_buffer_frames.saturating_add(if is_wireless { reserve } else { 32 });
    let min_clamped = SafetyOffsetFrames::clamp(min_raw).frames();
    let initial = SafetyOffsetFrames::clamp(init_raw);
    let blocks = actual_buffer_frames.saturating_mul(4);
    let time = rate.hz() / if is_wireless { 20 } else { 200 };
    let headroom = if blocks > time { blocks } else { time };
    let max = SafetyOffsetFrames::clamp(init_raw.saturating_add(headroom)).frames();
    (initial, min_clamped, max)
}

/// Adaptive safety-offset tuner: widens quickly on underrun, tightens slowly after stable epochs,
/// and never leaves `min_frames..=max_frames`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SafetyOffsetTuner {
    current: SafetyOffsetFrames,
    min_frames: u32,
    max_frames: u32,
    stable_callbacks: u32,
}

impl SafetyOffsetTuner {
    pub const STEP_UP_FRAMES: u32 = 16;
    pub const STEP_DOWN_FRAMES: u32 = 4;
    pub const STABLE_CALLBACKS_BEFORE_TIGHTEN: u32 = 2_000;

    pub const fn new(initial: SafetyOffsetFrames, min_frames: u32, max_frames: u32) -> Self {
        let min_frames = SafetyOffsetFrames::clamp(min_frames).frames();
        let max_frames = SafetyOffsetFrames::clamp(max_frames).frames();
        let mut tuner = Self {
            current: initial,
            min_frames,
            max_frames: if max_frames < min_frames {
                min_frames
            } else {
                max_frames
            },
            stable_callbacks: 0,
        };
        tuner.current = tuner.bounded(initial.frames());
        tuner
    }

    const fn bounded(&self, frames: u32) -> SafetyOffsetFrames {
        SafetyOffsetFrames::clamp(if frames < self.min_frames {
            self.min_frames
        } else if frames > self.max_frames {
            self.max_frames
        } else {
            frames
        })
    }

    /// Whether a bigger reserve could have absorbed `shortfall`. A longer one means the producer
    /// stopped for a while, which says nothing about this device's timing (D38).
    pub const fn can_cover(&self, shortfall: u32) -> bool {
        shortfall <= self.max_frames - self.min_frames
    }

    pub const fn current(&self) -> SafetyOffsetFrames {
        self.current
    }

    pub const fn on_underrun(&mut self) -> SafetyOffsetFrames {
        self.widen(Self::STEP_UP_FRAMES)
    }

    pub const fn widen(&mut self, frames: u32) -> SafetyOffsetFrames {
        self.stable_callbacks = 0;
        self.current = self.bounded(self.current.frames().saturating_add(frames));
        self.current
    }

    pub const fn on_clean_callback(&mut self) -> SafetyOffsetFrames {
        self.stable_callbacks = self.stable_callbacks.saturating_add(1);
        if self.stable_callbacks >= Self::STABLE_CALLBACKS_BEFORE_TIGHTEN {
            self.stable_callbacks = 0;
            let decreased = self.current.frames().saturating_sub(Self::STEP_DOWN_FRAMES);
            self.current = self.bounded(decreased);
        }
        self.current
    }
}

/// Loudest sample a meter accepts (+120 dBFS). Anything beyond is plug-in garbage.
pub const MAX_METER_SAMPLE: f32 = 1.0e6;

/// The largest absolute sample in `samples`, for real-time metering. Non-finite samples count as
/// silence and finite ones are clamped to `MAX_METER_SAMPLE`.
pub fn peak(samples: &[f32]) -> f32 {
    let level = |x: f32| {
        let a = x.abs();
        // False for NaN too.
        if a <= f32::MAX {
            a.min(MAX_METER_SAMPLE)
        } else {
            0.0
        }
    };
    // Eight running peaks, so the compiler can compare eight samples at once.
    let (chunks, rest) = samples.as_chunks::<8>();
    let mut peaks = [0.0_f32; 8];
    for chunk in chunks {
        for (p, &x) in peaks.iter_mut().zip(chunk) {
            *p = p.max(level(x));
        }
    }
    rest.iter()
        .map(|&x| level(x))
        .chain(peaks)
        .fold(0.0, f32::max)
}

#[cfg(kani)]
mod proofs;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
