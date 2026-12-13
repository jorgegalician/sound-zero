//! Refined protocol newtypes making illegal audio states unrepresentable.
//! Thread: Safe on all threads (`#![no_std]`).

use crate::{
    DEFAULT_RING_CAPACITY_FRAMES, MAX_BUFFER_FRAMES, MAX_DEVICE_CHANNELS, MAX_SAFETY_OFFSET_FRAMES,
    MAX_SAMPLE_RATE_HZ, MIN_BUFFER_FRAMES, MIN_SAMPLE_RATE_HZ,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolError {
    SampleRateOutOfRange(u32),
    BufferFramesInvalid(u32),
    ChannelPairInvalid { left: u16 },
    SafetyOffsetOutOfRange(u32),
    RingCapacityInvalid(u32),
    BadMagic(u32),
    UnsupportedVersion(u32),
    RouteGainOutOfRange(i8),
}

/// Validated sample rate in Hz (`8_000..=192_000`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct SampleRate(u32);

impl SampleRate {
    pub const HZ_44100: Self = Self(44_100);
    pub const HZ_48000: Self = Self(48_000);
    pub const HZ_96000: Self = Self(96_000);

    pub const fn new(hz: u32) -> Result<Self, ProtocolError> {
        if hz >= MIN_SAMPLE_RATE_HZ && hz <= MAX_SAMPLE_RATE_HZ {
            Ok(Self(hz))
        } else {
            Err(ProtocolError::SampleRateOutOfRange(hz))
        }
    }

    pub const fn clamp(hz: u32) -> Self {
        if hz < MIN_SAMPLE_RATE_HZ {
            Self(MIN_SAMPLE_RATE_HZ)
        } else if hz > MAX_SAMPLE_RATE_HZ {
            Self(MAX_SAMPLE_RATE_HZ)
        } else {
            Self(hz)
        }
    }

    pub const fn hz(self) -> u32 {
        self.0
    }
}

impl TryFrom<u32> for SampleRate {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        Self::new(value).map_err(|_| "sample rate out of range [8000, 192000]")
    }
}

impl From<SampleRate> for u32 {
    fn from(value: SampleRate) -> Self {
        value.0
    }
}

/// Validated power-of-two audio buffer size in frames (`16..=4096`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct BufferFrames(u32);

impl BufferFrames {
    pub const F64: Self = Self(64);
    pub const F128: Self = Self(128);
    pub const F256: Self = Self(256);

    pub const fn new(frames: u32) -> Result<Self, ProtocolError> {
        if frames >= MIN_BUFFER_FRAMES && frames <= MAX_BUFFER_FRAMES && frames.is_power_of_two() {
            Ok(Self(frames))
        } else {
            Err(ProtocolError::BufferFramesInvalid(frames))
        }
    }

    /// Clamps any untrusted frame count into a valid power of two in `[16, 4096]`.
    pub const fn clamp_pow2(frames: u32) -> Self {
        if frames <= MIN_BUFFER_FRAMES {
            Self(MIN_BUFFER_FRAMES)
        } else if frames >= MAX_BUFFER_FRAMES {
            Self(MAX_BUFFER_FRAMES)
        } else {
            Self(frames.next_power_of_two())
        }
    }

    pub const fn frames(self) -> u32 {
        self.0
    }
}

impl TryFrom<u32> for BufferFrames {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        Self::new(value).map_err(|_| "buffer frames must be power of two in [16, 4096]")
    }
}

impl From<BufferFrames> for u32 {
    fn from(value: BufferFrames) -> Self {
        value.0
    }
}

/// Zero-based contiguous stereo channel pair `(left, left + 1)` on an interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub struct ChannelPair {
    left: u16,
}

impl ChannelPair {
    pub const PAIR_1_2: Self = Self { left: 0 };
    pub const PAIR_3_4: Self = Self { left: 2 };
    pub const PAIR_5_6: Self = Self { left: 4 };

    pub const fn new(left_zero_based: u16) -> Result<Self, ProtocolError> {
        match left_zero_based.checked_add(1) {
            Some(r) if r < MAX_DEVICE_CHANNELS => Ok(Self {
                left: left_zero_based,
            }),
            _ => Err(ProtocolError::ChannelPairInvalid {
                left: left_zero_based,
            }),
        }
    }

    pub const fn left(self) -> u16 {
        self.left
    }

    pub const fn right(self) -> u16 {
        self.left + 1
    }

    pub const fn overlaps(self, other: Self) -> bool {
        self.left <= other.right() && other.left <= self.right()
    }
}

impl TryFrom<u16> for ChannelPair {
    type Error = &'static str;

    fn try_from(value: u16) -> Result<Self, Self::Error> {
        Self::new(value).map_err(|_| "channel pair out of device channel bounds")
    }
}

impl From<ChannelPair> for u16 {
    fn from(value: ChannelPair) -> Self {
        value.left
    }
}

/// Validated ring capacity (power of two in `[256, 65536]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RingCapacityFrames(u32);

impl RingCapacityFrames {
    pub const DEFAULT: Self = Self(DEFAULT_RING_CAPACITY_FRAMES);

    pub const fn new(frames: u32) -> Result<Self, ProtocolError> {
        if frames >= 256 && frames <= 65_536 && frames.is_power_of_two() {
            Ok(Self(frames))
        } else {
            Err(ProtocolError::RingCapacityInvalid(frames))
        }
    }

    pub const fn frames(self) -> u32 {
        self.0
    }

    pub const fn mask(self) -> u64 {
        (self.0 as u64) - 1
    }
}

/// Validated safety offset in frames (`0..=8192`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct SafetyOffsetFrames(u32);

impl SafetyOffsetFrames {
    pub const ZERO: Self = Self(0);

    pub const fn new(frames: u32) -> Result<Self, ProtocolError> {
        if frames <= MAX_SAFETY_OFFSET_FRAMES {
            Ok(Self(frames))
        } else {
            Err(ProtocolError::SafetyOffsetOutOfRange(frames))
        }
    }

    pub const fn clamp(frames: u32) -> Self {
        if frames > MAX_SAFETY_OFFSET_FRAMES {
            Self(MAX_SAFETY_OFFSET_FRAMES)
        } else {
            Self(frames)
        }
    }

    pub const fn frames(self) -> u32 {
        self.0
    }
}

impl TryFrom<u32> for SafetyOffsetFrames {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        Self::new(value).map_err(|_| "safety offset exceeds maximum")
    }
}

impl From<SafetyOffsetFrames> for u32 {
    fn from(value: SafetyOffsetFrames) -> Self {
        value.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_pair_rejects_u16_max_without_overflow() {
        assert_eq!(
            ChannelPair::new(u16::MAX),
            Err(ProtocolError::ChannelPairInvalid { left: u16::MAX })
        );
        assert!(serde_json::from_str::<ChannelPair>("65535").is_err());
        assert!(ChannelPair::new(62).is_ok());
        assert!(ChannelPair::new(63).is_err());
    }
}
