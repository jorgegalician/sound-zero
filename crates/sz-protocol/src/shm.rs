//! C-ABI shared memory layout and untrusted input sanitization (Invariant I3).
//! Mirrors `driver/include/sz_shared_layout.h` byte-for-byte.
//! Thread: Safe on all threads (`#![no_std]`).

use crate::{
    DEFAULT_RING_CAPACITY_FRAMES, HEARTBEAT_TIMEOUT_MS, PROTOCOL_VERSION, ProtocolError,
    RING_CHANNELS, RingCapacityFrames, SHARED_MAGIC, SafetyOffsetFrames,
};
use core::mem::{align_of, offset_of, size_of};

/// Minimum/maximum allowed Q32.32 clock rate scalar (0.95x .. 1.05x).
pub const RATE_SCALAR_NOMINAL_Q32: u64 = 1_u64 << 32;
pub const RATE_SCALAR_MIN_Q32: u64 = 4_080_218_931; // floor(0.95 * 2^32)
pub const RATE_SCALAR_MAX_Q32: u64 = 4_509_715_660; // floor(1.05 * 2^32)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum AttachStatus {
    Ok = 0,
    Refused = 1,
    Busy = 2,
    BadVersion = 3,
    BadMessage = 4,
}

impl AttachStatus {
    pub const fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::Ok,
            1 => Self::Refused,
            2 => Self::Busy,
            3 => Self::BadVersion,
            _ => Self::BadMessage,
        }
    }
}

/// Cacheline-aligned header (128 bytes) written once by the app before Mach attach.
/// Mirrors `struct sz_shared_header` in `driver/include/sz_shared_layout.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawSharedHeader {
    pub magic: u32,
    pub version: u32,
    pub ring_frames: u32,
    pub channels: u32,
    pub pad: [u8; 112],
}

impl RawSharedHeader {
    pub const fn new_default() -> Self {
        Self {
            magic: SHARED_MAGIC,
            version: PROTOCOL_VERSION,
            ring_frames: DEFAULT_RING_CAPACITY_FRAMES,
            channels: RING_CHANNELS,
            pad: [0; 112],
        }
    }
}

/// Cacheline-aligned app-written state (128 bytes): seqlock clock model + heartbeat.
/// Mirrors `struct sz_app_state` in `driver/include/sz_shared_layout.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawAppState {
    pub anchor_seq: u32,
    pub epoch: u32,
    pub anchor_sample_bits: u64,
    pub anchor_host_ticks: u64,
    pub ticks_per_frame_bits: u64,
    pub clock_heartbeat_ticks: u64,
    pub app_pulse_ticks: u64,
    pub requested_safety_frames: u32,
    pub clean_detach: u32,
    pub pad: [u8; 72],
}

impl RawAppState {
    pub const fn zeroed() -> Self {
        Self {
            anchor_seq: 0,
            epoch: 0,
            anchor_sample_bits: 0,
            anchor_host_ticks: 0,
            ticks_per_frame_bits: 0,
            clock_heartbeat_ticks: 0,
            app_pulse_ticks: 0,
            requested_safety_frames: 0,
            clean_detach: 0,
            pad: [0; 72],
        }
    }
}

/// Cacheline-aligned driver-written state (128 bytes).
/// Mirrors `struct sz_driver_state` in `driver/include/sz_shared_layout.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawDriverState {
    pub write_end: i64,
    pub sample_rate_bits: u64,
    pub cycles_written: u64,
    pub driver_pulse_ticks: u64,
    pub io_running: u32,
    pub driver_attached: u32,
    pub last_cycle_frames: u32,
    pub applied_safety_frames: u32,
    pub pad: [u8; 80],
}

impl RawDriverState {
    pub const fn zeroed() -> Self {
        Self {
            write_end: 0,
            sample_rate_bits: 0,
            cycles_written: 0,
            driver_pulse_ticks: 0,
            io_running: 0,
            driver_attached: 0,
            last_cycle_frames: 0,
            applied_safety_frames: 0,
            pad: [0; 80],
        }
    }
}

/// Prefix of `sz_shared_block_t` immediately preceding `float ring[32768 * 2]`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawSharedBlockHeader {
    pub header: RawSharedHeader,
    pub app: RawAppState,
    pub driver: RawDriverState,
}

// Compile-time ABI assertions matching `driver/include/sz_shared_layout.h`.
const _: () = {
    assert!(size_of::<RawSharedHeader>() == 128);
    assert!(size_of::<RawAppState>() == 128);
    assert!(size_of::<RawDriverState>() == 128);
    assert!(size_of::<RawSharedBlockHeader>() == 384);
    assert!(align_of::<RawSharedBlockHeader>() == 8);
    assert!(offset_of!(RawSharedBlockHeader, app) == 128);
    assert!(offset_of!(RawSharedBlockHeader, driver) == 256);
};

/// Trusted, bounds-clamped view of the app-written shared state (Invariant I3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SanitizedAppState {
    pub ring_capacity: RingCapacityFrames,
    pub requested_safety: SafetyOffsetFrames,
    pub clean_detach: bool,
    pub app_pulse_ticks: u64,
    pub anchor_sample: Option<f64>,
    pub ticks_per_frame: Option<f64>,
}

impl SanitizedAppState {
    /// Decodes an untrusted shared block prefix, clamping every field into safe bounds.
    /// Never panics on any bit pattern (Invariant I3).
    pub fn decode_untrusted(
        raw: &RawSharedBlockHeader,
        nominal_tpf: f64,
    ) -> Result<Self, ProtocolError> {
        if raw.header.magic != SHARED_MAGIC {
            return Err(ProtocolError::BadMagic(raw.header.magic));
        }
        if raw.header.version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(raw.header.version));
        }

        let ring_capacity =
            RingCapacityFrames::new(raw.header.ring_frames).unwrap_or(RingCapacityFrames::DEFAULT);
        let requested_safety = SafetyOffsetFrames::clamp(raw.app.requested_safety_frames);

        let raw_anchor = f64::from_bits(raw.app.anchor_sample_bits);
        let raw_tpf = f64::from_bits(raw.app.ticks_per_frame_bits);

        let clock_valid = raw_anchor.is_finite()
            && raw_tpf.is_finite()
            && nominal_tpf.is_finite()
            && nominal_tpf > 0.0
            && raw_tpf > nominal_tpf * 0.9
            && raw_tpf < nominal_tpf * 1.1;

        Ok(Self {
            ring_capacity,
            requested_safety,
            clean_detach: raw.app.clean_detach != 0,
            app_pulse_ticks: raw.app.app_pulse_ticks,
            anchor_sample: if clock_valid { Some(raw_anchor) } else { None },
            ticks_per_frame: if clock_valid { Some(raw_tpf) } else { None },
        })
    }

    /// Returns whether the virtual device should remain visible given `now_ms` and `pulse_ms`
    /// (Invariant I1: hides immediately on clean detach or once heartbeat times out).
    pub const fn should_device_be_visible(&self, now_ms: u64, pulse_ms: u64) -> bool {
        if self.clean_detach || pulse_ms == 0 {
            return false;
        }
        now_ms.saturating_sub(pulse_ms) <= HEARTBEAT_TIMEOUT_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChannelPair, MAX_SAFETY_OFFSET_FRAMES};
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn untrusted_block_decoding_never_panics_and_always_clamps(
            ring_frames in any::<u32>(),
            requested_safety in any::<u32>(),
            clean_detach in any::<u32>(),
            anchor_sample_bits in any::<u64>(),
            ticks_per_frame_bits in any::<u64>(),
            app_pulse_ticks in any::<u64>(),
        ) {
            let mut raw = RawSharedBlockHeader {
                header: RawSharedHeader::new_default(),
                app: RawAppState::zeroed(),
                driver: RawDriverState::zeroed(),
            };
            raw.header.ring_frames = ring_frames;
            raw.app.requested_safety_frames = requested_safety;
            raw.app.clean_detach = clean_detach;
            raw.app.anchor_sample_bits = anchor_sample_bits;
            raw.app.ticks_per_frame_bits = ticks_per_frame_bits;
            raw.app.app_pulse_ticks = app_pulse_ticks;

            let decoded = SanitizedAppState::decode_untrusted(&raw, 500.0);
            prop_assert!(decoded.is_ok());
            if let Ok(san) = decoded {
                prop_assert!(san.ring_capacity.frames().is_power_of_two());
                prop_assert!(san.requested_safety.frames() <= MAX_SAFETY_OFFSET_FRAMES);
                if let Some(tpf) = san.ticks_per_frame {
                    prop_assert!(tpf.is_finite() && tpf > 450.0 && tpf < 550.0);
                }
            }
        }

        #[test]
        fn channel_pair_overlap_is_symmetric(a in 0u16..63, b in 0u16..63) {
            if let (Ok(pa), Ok(pb)) = (ChannelPair::new(a), ChannelPair::new(b)) {
                prop_assert_eq!(pa.overlaps(pb), pb.overlaps(pa));
                prop_assert!(pa.overlaps(pa));
            }
        }
    }
}
