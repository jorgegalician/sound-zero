//! C-ABI shared memory layout and untrusted input sanitization (Invariant I3).
//! Mirrors `driver/include/sz_shared_layout.h` byte-for-byte.
//! Thread: Safe on all threads (`#![no_std]`).

use crate::{
    ATTACH_GRACE_MS, DEFAULT_RING_CAPACITY_FRAMES, HEARTBEAT_TIMEOUT_MS, MAX_SILENCE_RECOVERY_MS,
    PROTOCOL_VERSION, ProtocolError, RING_CHANNELS, RingCapacityFrames, SHARED_MAGIC,
    SafetyOffsetFrames,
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
    pub volume_seq: u32,
    pub volume_scalar_bits: u32,
    pub volume_settable: u32,
    pub reported_latency_frames: u32,
    pub hardware_sample_rate_bits: u64,
    pub protect_clients: u32,
    pub pad: [u8; 44],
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
            volume_seq: 0,
            volume_scalar_bits: 0,
            volume_settable: 0,
            reported_latency_frames: 0,
            hardware_sample_rate_bits: 0,
            protect_clients: 0,
            pad: [0; 44],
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
    pub volume_seq: u32,
    pub volume_scalar_bits: u32,
    pub valid_start: i64,
    pub ring_epoch: u64,
    pub clock_retries: u64,
    pub clock_resets: u64,
    pub pad: [u8; 40],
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
            volume_seq: 0,
            volume_scalar_bits: 0,
            valid_start: 0,
            ring_epoch: 0,
            clock_retries: 0,
            clock_resets: 0,
            pad: [0; 40],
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
    pub clock_heartbeat_ticks: u64,
    pub anchor_sample: Option<f64>,
    pub ticks_per_frame: Option<f64>,
}

const MAX_FUTURE_SKEW_MS: u64 = 1_000;

const fn within_window_ms(ts: u64, now_ms: u64, max_age_ms: u64, inclusive_age: bool) -> bool {
    if ts == 0 {
        return false;
    }
    if ts > now_ms {
        return (ts - now_ms) <= MAX_FUTURE_SKEW_MS;
    }
    let age = now_ms - ts;
    if inclusive_age {
        age <= max_age_ms
    } else {
        age < max_age_ms
    }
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
            && (-4.5e15..=4.5e15).contains(&raw_anchor)
            && raw_tpf.is_finite()
            && nominal_tpf.is_finite()
            && nominal_tpf > 0.0
            && raw_tpf > nominal_tpf * 0.995
            && raw_tpf < nominal_tpf * 1.005;

        Ok(Self {
            ring_capacity,
            requested_safety,
            clean_detach: raw.app.clean_detach != 0,
            app_pulse_ticks: raw.app.app_pulse_ticks,
            clock_heartbeat_ticks: raw.app.clock_heartbeat_ticks,
            anchor_sample: if clock_valid { Some(raw_anchor) } else { None },
            ticks_per_frame: if clock_valid { Some(raw_tpf) } else { None },
        })
    }

    /// Returns whether the virtual device should remain visible given `now_ms`, `pulse_ms`,
    /// `clock_hb_ms`, and `attach_ms` (Invariant I1: mirrors `driver_clock.c::sz_app_is_alive`
    /// including dual-heartbeat RT-hang detection, pre-IO window, attach grace, and forward skew).
    pub const fn should_device_be_visible(
        &self,
        now_ms: u64,
        pulse_ms: u64,
        clock_hb_ms: u64,
        attach_ms: u64,
    ) -> bool {
        if self.clean_detach {
            return false;
        }
        if pulse_ms != 0 {
            if !within_window_ms(pulse_ms, now_ms, HEARTBEAT_TIMEOUT_MS, true) {
                return false;
            }
            if clock_hb_ms != 0 {
                return within_window_ms(clock_hb_ms, now_ms, HEARTBEAT_TIMEOUT_MS, true);
            }
            return within_window_ms(attach_ms, now_ms, MAX_SILENCE_RECOVERY_MS, false);
        }
        within_window_ms(attach_ms, now_ms, ATTACH_GRACE_MS, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BufferFrames, ChannelPair, MAX_SAFETY_OFFSET_FRAMES, RingCapacityFrames,
        SafetyOffsetFrames, SampleRate,
    };
    use proptest::prelude::*;

    #[test]
    fn protocol_types_attach_status_and_visibility_exact_contracts() {
        assert_eq!(SHARED_MAGIC, u32::from_le_bytes(*b"SZRO"));
        assert_eq!(RATE_SCALAR_NOMINAL_Q32, 4_294_967_296);
        assert_eq!(AttachStatus::from_u32(0), AttachStatus::Ok);
        assert_eq!(AttachStatus::from_u32(1), AttachStatus::Refused);
        assert_eq!(AttachStatus::from_u32(2), AttachStatus::Busy);
        assert_eq!(AttachStatus::from_u32(3), AttachStatus::BadVersion);
        assert_eq!(AttachStatus::from_u32(4), AttachStatus::BadMessage);
        assert_eq!(AttachStatus::from_u32(99), AttachStatus::BadMessage);

        assert_eq!(SampleRate::clamp(1_000).hz(), 8_000);
        assert_eq!(SampleRate::clamp(48_000).hz(), 48_000);
        assert_eq!(SampleRate::clamp(500_000).hz(), 192_000);

        assert_eq!(BufferFrames::clamp_pow2(8).frames(), 16);
        assert_eq!(BufferFrames::clamp_pow2(64).frames(), 64);
        assert_eq!(BufferFrames::clamp_pow2(9_000).frames(), 4_096);

        assert_eq!(ChannelPair::PAIR_5_6.left(), 4);
        assert_eq!(ChannelPair::PAIR_5_6.right(), 5);
        assert!(!ChannelPair::PAIR_1_2.overlaps(ChannelPair::PAIR_5_6));
        assert!(ChannelPair::PAIR_1_2.overlaps(ChannelPair::PAIR_1_2));

        assert_eq!(RingCapacityFrames::DEFAULT.frames(), 32_768);
        assert_eq!(RingCapacityFrames::DEFAULT.mask(), 32_767);
        assert_eq!(
            SafetyOffsetFrames::clamp(MAX_SAFETY_OFFSET_FRAMES + 1).frames(),
            MAX_SAFETY_OFFSET_FRAMES
        );
        assert_eq!(SafetyOffsetFrames::clamp(80).frames(), 80);

        let mut raw = RawSharedBlockHeader {
            header: RawSharedHeader::new_default(),
            app: RawAppState::zeroed(),
            driver: RawDriverState::zeroed(),
        };
        raw.app.clean_detach = 0;
        raw.app.anchor_sample_bits = 128.0_f64.to_bits();
        raw.app.ticks_per_frame_bits = 500.0_f64.to_bits();
        let san = SanitizedAppState::decode_untrusted(&raw, 500.0);
        assert!(san.is_ok());
        if let Ok(s) = san {
            assert!(!s.clean_detach);
            assert_eq!(s.ticks_per_frame, Some(500.0));
            // Dual-heartbeat alive & timeout boundaries:
            assert!(s.should_device_be_visible(1_000, 500, 500, 100));
            assert!(s.should_device_be_visible(500 + HEARTBEAT_TIMEOUT_MS, 500, 500, 100));
            assert!(!s.should_device_be_visible(501 + HEARTBEAT_TIMEOUT_MS, 500, 500, 100));
            // RT hang (pulse fresh, clock_hb stale) hides immediately past timeout:
            assert!(!s.should_device_be_visible(
                501 + HEARTBEAT_TIMEOUT_MS,
                501 + HEARTBEAT_TIMEOUT_MS,
                500,
                100
            ));
            // Pre-IO startup window (clock_hb == 0): alive < MAX_SILENCE_RECOVERY_MS, hidden at/after:
            assert!(s.should_device_be_visible(1_500, 1_500, 0, 100));
            assert!(!s.should_device_be_visible(100 + MAX_SILENCE_RECOVERY_MS, 2_100, 0, 100));
            // Attach grace before first pulse (pulse == 0):
            assert!(s.should_device_be_visible(500, 0, 0, 100));
            assert!(!s.should_device_be_visible(100 + ATTACH_GRACE_MS, 0, 0, 100));
            assert!(!s.should_device_be_visible(1_000, 0, 0, 0));
        }

        raw.app.clean_detach = 1;
        raw.app.ticks_per_frame_bits = 503.0_f64.to_bits(); // > 500 * 1.005 (502.5)
        if let Ok(s) = SanitizedAppState::decode_untrusted(&raw, 500.0) {
            assert!(s.clean_detach);
            assert_eq!(s.ticks_per_frame, None);
            assert!(!s.should_device_be_visible(1_000, 500, 500, 100));
        }

        raw.app.ticks_per_frame_bits = 497.0_f64.to_bits(); // < 500 * 0.995 (497.5)
        if let Ok(s) = SanitizedAppState::decode_untrusted(&raw, 500.0) {
            assert_eq!(s.ticks_per_frame, None);
        }
    }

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
                    prop_assert!(tpf.is_finite() && tpf > 497.5 && tpf < 502.5);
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
