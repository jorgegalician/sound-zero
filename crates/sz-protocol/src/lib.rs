//! Shared protocol types, refined newtypes, and C-ABI shared memory layout.
//! Thread: Safe on all threads (pure `#![no_std]` data & validation).

#![no_std]
#![forbid(unsafe_code)]

mod mix;
#[cfg(kani)]
mod proofs;
mod shm;
mod types;

pub use mix::{MAX_ROUTE_GAIN_DB, MIN_ROUTE_GAIN_DB, MonitorMode, RouteGain, RouteGainDb};
pub use shm::{
    AttachStatus, RawAppState, RawDriverState, RawSharedBlockHeader, RawSharedHeader,
    SanitizedAppState,
};
pub use types::{
    BufferFrames, ChannelPair, ProtocolError, RingCapacityFrames, SafetyOffsetFrames, SampleRate,
};

/// Shared memory magic bytes: `"SZRO"` in little-endian.
pub const SHARED_MAGIC: u32 = 0x4F52_5A53;
/// Shared memory ABI version. Bump on any layout change.
pub const PROTOCOL_VERSION: u32 = 4;

pub const SERVICE_NAME: &str = "com.soundzero.driver";
pub const DEVICE_UID: &str = "com.soundzero.device";
/// The device other apps record from (D56).
pub const INPUT_DEVICE_UID: &str = "com.soundzero.input";

pub const MIN_SAMPLE_RATE_HZ: u32 = 8_000;
pub const MAX_SAMPLE_RATE_HZ: u32 = 192_000;

pub const MIN_BUFFER_FRAMES: u32 = 16;
pub const MAX_BUFFER_FRAMES: u32 = 4_096;

pub const MAX_DEVICE_CHANNELS: u16 = 64;
pub const MAX_SAFETY_OFFSET_FRAMES: u32 = 8_192;
pub const DEFAULT_SAFETY_OFFSET_FRAMES: u32 = 96;

/// ~682 ms at 48 kHz.
pub const DEFAULT_RING_CAPACITY_FRAMES: u32 = 32_768;
pub const RING_CHANNELS: u32 = 2;
/// HAL client slots (per-app level and gain) after the ring (`SZ_MAX_CLIENTS`).
pub const MAX_CLIENTS: u32 = 128;
/// Byte offset of `clients` in `sz_shared_block_t`: the 384-byte prefix plus the ring.
pub const CLIENTS_OFFSET: u64 =
    384 + DEFAULT_RING_CAPACITY_FRAMES as u64 * RING_CHANNELS as u64 * 4;
/// Channels of the Sound Zero input device, and its ring after `clients` (D56).
pub const INPUT_DEVICE_CHANNELS: u16 = 16;
pub const INPUT_RING_FRAMES: u32 = 16_384;
pub const INPUT_RING_OFFSET: u64 = CLIENTS_OFFSET + MAX_CLIENTS as u64 * 32;

/// Heartbeat and startup-grace deadlines enforced by the HAL driver (Invariant I1: <= 2 seconds).
pub const ATTACH_GRACE_MS: u64 = 1_000;
pub const HEARTBEAT_TIMEOUT_MS: u64 = 1_200;
pub const MAX_SILENCE_RECOVERY_MS: u64 = 2_000;
