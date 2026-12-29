//! Which preset loads by itself when audio moves to a device (D52).
//! Thread: Main thread (pure).

use serde::{Deserialize, Serialize};

/// The preset that keeps what an automatic change replaced. Only the app writes it.
pub const REPLACED_PRESET: &str = "Before device change";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DevicePreset {
    /// The built-in Default: an empty Main chain.
    Default,
    Saved(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceAssignment {
    pub preset: DevicePreset,
    /// Shown while the device is disconnected.
    pub device_name: String,
}
