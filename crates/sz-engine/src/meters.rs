//! Lock-free atomic meter publication from Audio thread to UI/CLI thread.
//! Thread: Writer = Audio thread (`update_rt`); Reader = Main/UI thread (`snapshot`).

#![forbid(unsafe_code)]

use core::sync::atomic::{AtomicU32, Ordering};
use sz_dsp::StereoMeterState;
use sz_protocol::ChannelPair;

/// Atomic snapshot slot for one output pair's real-time levels (no locks, no allocations).
#[derive(Debug)]
pub struct AtomicOutputMeter {
    pub channels: ChannelPair,
    peak_left_bits: AtomicU32,
    peak_right_bits: AtomicU32,
    mean_square_bits: AtomicU32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutputMeterReading {
    pub channels: ChannelPair,
    pub peak_left: f32,
    pub peak_right: f32,
    pub peak_dbfs: f32,
    pub lufs_short: f32,
}

impl AtomicOutputMeter {
    pub const fn new(channels: ChannelPair) -> Self {
        Self {
            channels,
            peak_left_bits: AtomicU32::new(0),
            peak_right_bits: AtomicU32::new(0),
            mean_square_bits: AtomicU32::new(0),
        }
    }

    /// Updates peak (max-hold until UI reads) and short-term energy on the audio thread.
    pub(crate) fn publish_rt(&self, state: &StereoMeterState, weighted_power: f32) {
        raise_atomic_f32(&self.peak_left_bits, state.peak_left());
        raise_atomic_f32(&self.peak_right_bits, state.peak_right());
        self.mean_square_bits
            .store(weighted_power.to_bits(), Ordering::Relaxed);
    }

    /// Reads current peak & LUFS-S and clears the peak hold for the next UI frame.
    pub fn take_snapshot(&self) -> OutputMeterReading {
        let peak_left = f32::from_bits(self.peak_left_bits.swap(0, Ordering::Relaxed));
        let peak_right = f32::from_bits(self.peak_right_bits.swap(0, Ordering::Relaxed));
        self.build_reading(peak_left, peak_right)
    }

    /// Reads current peak & LUFS-S without clearing the peak hold (for read-only IPC snapshots).
    pub fn peek_snapshot(&self) -> OutputMeterReading {
        let peak_left = f32::from_bits(self.peak_left_bits.load(Ordering::Relaxed));
        let peak_right = f32::from_bits(self.peak_right_bits.load(Ordering::Relaxed));
        self.build_reading(peak_left, peak_right)
    }

    fn build_reading(&self, peak_left: f32, peak_right: f32) -> OutputMeterReading {
        let mean_sq = f32::from_bits(self.mean_square_bits.load(Ordering::Relaxed));
        let max_peak = peak_left.max(peak_right);
        let peak_dbfs = linear_to_dbfs(max_peak);
        // ITU-R BS.1770 LUFS offset (-0.691 dB from mean square power).
        let lufs_short = if mean_sq > 1e-12 {
            -0.691 + 10.0 * mean_sq.log10()
        } else {
            -120.0
        };
        OutputMeterReading {
            channels: self.channels,
            peak_left,
            peak_right,
            peak_dbfs,
            lufs_short,
        }
    }
}

pub fn linear_to_dbfs(linear: f32) -> f32 {
    if linear > 1e-6 {
        20.0 * linear.log10()
    } else {
        -120.0
    }
}

fn raise_atomic_f32(slot: &AtomicU32, value: f32) {
    if !value.is_finite() || value <= 0.0 {
        return;
    }
    let mut cur_bits = slot.load(Ordering::Relaxed);
    loop {
        let cur = f32::from_bits(cur_bits);
        if value <= cur {
            return;
        }
        match slot.compare_exchange_weak(
            cur_bits,
            value.to_bits(),
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => return,
            Err(observed) => cur_bits = observed,
        }
    }
}
