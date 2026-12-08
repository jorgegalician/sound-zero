//! C-ABI shared memory control layout and untrusted input sanitization (Invariant I3).
//! Thread: Safe on all threads (`#![no_std]`).

use crate::{
    BufferFrames, HEARTBEAT_TIMEOUT_MS, PROTOCOL_VERSION, ProtocolError, RingCapacityFrames,
    SHARED_MAGIC, SafetyOffsetFrames, SampleRate,
};
use core::mem::{align_of, size_of};

pub const FLAG_APP_ATTACHED: u32 = 1 << 0;
pub const FLAG_DEVICE_VISIBLE: u32 = 1 << 1;
pub const FLAG_CLEAN_DETACH: u32 = 1 << 2;

/// Minimum/maximum allowed Q32.32 clock rate scalar (0.95x .. 1.05x).
pub const RATE_SCALAR_NOMINAL_Q32: u64 = 1_u64 << 32;
pub const RATE_SCALAR_MIN_Q32: u64 = 4_080_218_931; // floor(0.95 * 2^32)
pub const RATE_SCALAR_MAX_Q32: u64 = 4_509_715_660; // floor(1.05 * 2^32)

/// C-ABI shared clock snapshot published by the app and read by the HAL driver.
/// Mirrors `struct sz_clock_model` in `driver/include/sz_shared_layout.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawClockModel {
    pub host_time_ns: u64,
    pub sample_time: u64,
    /// Fixed-point rate scalar in Q32.32 (`1 << 32` == 1.0 nominal).
    pub rate_scalar_q32: u64,
    pub generation: u64,
}

/// C-ABI shared control header mapped by both `SoundZero.driver` and `Sound Zero.app`.
/// Mirrors `struct sz_shared_control` in `driver/include/sz_shared_layout.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawSharedControl {
    pub magic: u32,
    pub version: u32,
    pub sample_rate_hz: u32,
    pub buffer_frames: u32,
    pub safety_offset_frames: u32,
    pub ring_capacity_frames: u32,
    pub flags: u32,
    pub reserved: u32,
    pub app_heartbeat_ms: u64,
    pub write_sample_pos: u64,
    pub read_sample_pos: u64,
    pub driver_xruns: u64,
    pub clock: RawClockModel,
}

// Compile-time ABI assertions matching `driver/include/sz_shared_layout.h`.
const _: () = {
    assert!(size_of::<RawClockModel>() == 32);
    assert!(align_of::<RawClockModel>() == 8);
    assert!(size_of::<RawSharedControl>() == 96);
    assert!(align_of::<RawSharedControl>() == 8);
};

/// Trusted, bounds-clamped view of `RawSharedControl` (Invariant I3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SanitizedControl {
    pub sample_rate: SampleRate,
    pub buffer_frames: BufferFrames,
    pub safety_offset: SafetyOffsetFrames,
    pub ring_capacity: RingCapacityFrames,
    pub app_attached: bool,
    pub clean_detach: bool,
    pub app_heartbeat_ms: u64,
    pub rate_scalar_q32: u64,
}

impl SanitizedControl {
    /// Decodes an untrusted shared-memory header, clamping every field into safe bounds.
    /// Never panics on any input bit pattern (Invariant I3).
    pub const fn decode_untrusted(raw: &RawSharedControl) -> Result<Self, ProtocolError> {
        if raw.magic != SHARED_MAGIC {
            return Err(ProtocolError::BadMagic(raw.magic));
        }
        if raw.version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(raw.version));
        }

        let ring_capacity = match RingCapacityFrames::new(raw.ring_capacity_frames) {
            Ok(cap) => cap,
            Err(_) => RingCapacityFrames::DEFAULT,
        };

        let clamped_rate = if raw.clock.rate_scalar_q32 < RATE_SCALAR_MIN_Q32 {
            RATE_SCALAR_MIN_Q32
        } else if raw.clock.rate_scalar_q32 > RATE_SCALAR_MAX_Q32 {
            RATE_SCALAR_MAX_Q32
        } else {
            raw.clock.rate_scalar_q32
        };

        Ok(Self {
            sample_rate: SampleRate::clamp(raw.sample_rate_hz),
            buffer_frames: BufferFrames::clamp_pow2(raw.buffer_frames),
            safety_offset: SafetyOffsetFrames::clamp(raw.safety_offset_frames),
            ring_capacity,
            app_attached: (raw.flags & FLAG_APP_ATTACHED) != 0,
            clean_detach: (raw.flags & FLAG_CLEAN_DETACH) != 0,
            app_heartbeat_ms: raw.app_heartbeat_ms,
            rate_scalar_q32: clamped_rate,
        })
    }

    /// Returns whether the virtual device should remain visible at `now_ms` (Invariant I1).
    pub const fn should_device_be_visible(&self, now_ms: u64) -> bool {
        if !self.app_attached || self.clean_detach {
            return false;
        }
        now_ms.saturating_sub(self.app_heartbeat_ms) <= HEARTBEAT_TIMEOUT_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ChannelPair, MAX_BUFFER_FRAMES, MAX_SAFETY_OFFSET_FRAMES, MAX_SAMPLE_RATE_HZ,
        MIN_BUFFER_FRAMES, MIN_SAMPLE_RATE_HZ,
    };
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn untrusted_control_decoding_never_panics_and_always_clamps(
            sample_rate_hz in any::<u32>(),
            buffer_frames in any::<u32>(),
            safety_offset_frames in any::<u32>(),
            ring_capacity_frames in any::<u32>(),
            flags in any::<u32>(),
            heartbeat_ms in any::<u64>(),
            rate_scalar_q32 in any::<u64>(),
        ) {
            let raw = RawSharedControl {
                magic: SHARED_MAGIC,
                version: PROTOCOL_VERSION,
                sample_rate_hz,
                buffer_frames,
                safety_offset_frames,
                ring_capacity_frames,
                flags,
                reserved: 0,
                app_heartbeat_ms: heartbeat_ms,
                write_sample_pos: 0,
                read_sample_pos: 0,
                driver_xruns: 0,
                clock: RawClockModel {
                    host_time_ns: 0,
                    sample_time: 0,
                    rate_scalar_q32,
                    generation: 1,
                },
            };

            let decoded = SanitizedControl::decode_untrusted(&raw);
            prop_assert!(decoded.is_ok());
            if let Ok(san) = decoded {
                prop_assert!(san.sample_rate.hz() >= MIN_SAMPLE_RATE_HZ);
                prop_assert!(san.sample_rate.hz() <= MAX_SAMPLE_RATE_HZ);
                prop_assert!(san.buffer_frames.frames().is_power_of_two());
                prop_assert!(san.buffer_frames.frames() >= MIN_BUFFER_FRAMES);
                prop_assert!(san.buffer_frames.frames() <= MAX_BUFFER_FRAMES);
                prop_assert!(san.safety_offset.frames() <= MAX_SAFETY_OFFSET_FRAMES);
                prop_assert!(san.ring_capacity.frames().is_power_of_two());
                prop_assert!(san.rate_scalar_q32 >= RATE_SCALAR_MIN_Q32);
                prop_assert!(san.rate_scalar_q32 <= RATE_SCALAR_MAX_Q32);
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
