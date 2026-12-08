//! Shared protocol types, refined newtypes, and C-ABI shared memory layout.
//! Thread: Safe on all threads (pure `#![no_std]` data & validation).

#![no_std]
#![forbid(unsafe_code)]

mod shm;
mod types;

pub use shm::{
    FLAG_APP_ATTACHED, FLAG_CLEAN_DETACH, FLAG_DEVICE_VISIBLE, RATE_SCALAR_MAX_Q32,
    RATE_SCALAR_MIN_Q32, RATE_SCALAR_NOMINAL_Q32, RawClockModel, RawSharedControl,
    SanitizedControl,
};
pub use types::{
    BufferFrames, ChannelPair, ProtocolError, RingCapacityFrames, SafetyOffsetFrames, SampleRate,
};

/// Shared memory magic bytes: `"SZRO"` in little-endian.
pub const SHARED_MAGIC: u32 = 0x4F52_5A53;
/// Shared memory ABI version. Bump on any layout change.
pub const PROTOCOL_VERSION: u32 = 1;

pub const MIN_SAMPLE_RATE_HZ: u32 = 8_000;
pub const MAX_SAMPLE_RATE_HZ: u32 = 192_000;

pub const MIN_BUFFER_FRAMES: u32 = 16;
pub const MAX_BUFFER_FRAMES: u32 = 4_096;

pub const MAX_DEVICE_CHANNELS: u16 = 64;
pub const MAX_SAFETY_OFFSET_FRAMES: u32 = 2_048;

/// Default lock-free SPSC ring capacity (power of two, ~341 ms at 48 kHz).
pub const DEFAULT_RING_CAPACITY_FRAMES: u32 = 16_384;

/// Heartbeat deadline enforced by the HAL driver (Invariant I1: <= 2 seconds).
pub const HEARTBEAT_TIMEOUT_MS: u64 = 1_500;
pub const MAX_SILENCE_RECOVERY_MS: u64 = 2_000;
