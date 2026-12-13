//! Refined mixing types: per-connection attenuation/mute (`RouteGain`, D21) and per-output
//! stereo audition monitoring (`MonitorMode`, D22).
//! Thread: Safe on all threads (`#![no_std]`).

use crate::ProtocolError;
use serde::{Deserialize, Serialize};

pub const MIN_ROUTE_GAIN_DB: i8 = -60;
pub const MAX_ROUTE_GAIN_DB: i8 = 0;

/// Precomputed exact linear amplitudes `10^(db / 20)` for integer `db` in `-60..=0`.
const DB_TO_LINEAR_LUT: [f32; 61] = [
    0.001_f32,
    0.001_122_018_5_f32,
    0.001_258_925_4_f32,
    0.001_412_537_5_f32,
    0.001_584_893_2_f32,
    0.001_778_279_4_f32,
    0.001_995_262_3_f32,
    0.002_238_721_1_f32,
    0.002_511_886_4_f32,
    0.002_818_383_f32,
    0.003_162_277_6_f32,
    0.003_548_134_f32,
    0.003_981_071_7_f32,
    0.004_466_836_f32,
    0.005_011_872_4_f32,
    0.005_623_413_3_f32,
    0.006_309_573_5_f32,
    0.007_079_458_f32,
    0.007_943_282_f32,
    0.008_912_509_f32,
    0.01_f32,
    0.011_220_185_f32,
    0.012_589_254_f32,
    0.014_125_375_f32,
    0.015_848_932_f32,
    0.017_782_794_f32,
    0.019_952_623_f32,
    0.022_387_212_f32,
    0.025_118_864_f32,
    0.028_183_83_f32,
    0.031_622_776_f32,
    0.035_481_337_f32,
    0.039_810_717_f32,
    0.044_668_36_f32,
    0.050_118_722_f32,
    0.056_234_132_f32,
    0.063_095_73_f32,
    0.070_794_58_f32,
    0.079_432_82_f32,
    0.089_125_09_f32,
    0.1_f32,
    0.112_201_85_f32,
    0.125_892_54_f32,
    0.141_253_75_f32,
    0.158_489_32_f32,
    0.177_827_94_f32,
    0.199_526_24_f32,
    0.223_872_11_f32,
    0.251_188_64_f32,
    0.281_838_3_f32,
    0.316_227_76_f32,
    0.354_813_4_f32,
    0.398_107_17_f32,
    0.446_683_6_f32,
    0.501_187_2_f32,
    0.562_341_33_f32,
    0.630_957_37_f32,
    0.707_945_76_f32,
    0.794_328_2_f32,
    0.891_250_9_f32,
    1.0_f32,
];

/// Validated integer attenuation in dB within `[-60, 0]` (never amplifies).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "i8", into = "i8")]
pub struct RouteGainDb(i8);

impl RouteGainDb {
    pub const ZERO: Self = Self(0);
    pub const MIN: Self = Self(MIN_ROUTE_GAIN_DB);

    pub const fn new(db: i8) -> Result<Self, ProtocolError> {
        if db >= MIN_ROUTE_GAIN_DB && db <= MAX_ROUTE_GAIN_DB {
            Ok(Self(db))
        } else {
            Err(ProtocolError::RouteGainOutOfRange(db))
        }
    }

    pub const fn clamp(db: i8) -> Self {
        if db < MIN_ROUTE_GAIN_DB {
            Self(MIN_ROUTE_GAIN_DB)
        } else if db > MAX_ROUTE_GAIN_DB {
            Self(MAX_ROUTE_GAIN_DB)
        } else {
            Self(db)
        }
    }

    pub const fn db(self) -> i8 {
        self.0
    }

    /// Exact linear gain in `(0.0, 1.0]`.
    pub fn linear(self) -> f32 {
        let offset = i16::from(self.0) - i16::from(MIN_ROUTE_GAIN_DB);
        usize::try_from(offset)
            .ok()
            .and_then(|idx| DB_TO_LINEAR_LUT.get(idx).copied())
            .unwrap_or(0.0)
    }
}

impl TryFrom<i8> for RouteGainDb {
    type Error = &'static str;

    fn try_from(value: i8) -> Result<Self, Self::Error> {
        Self::new(value).map_err(|_| "route gain must be in [-60, 0] dB")
    }
}

impl From<RouteGainDb> for i8 {
    fn from(value: RouteGainDb) -> Self {
        value.0
    }
}

/// Per-connection route attenuation or mute (D21). Never amplifies; distinct from disconnected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteGain {
    /// Connected route attenuated by integer dB in `[-60, 0]`.
    Db(RouteGainDb),
    /// Connected route silenced to exact linear `0.0` (connection remains intact).
    Muted,
}

impl RouteGain {
    pub const UNITY: Self = Self::Db(RouteGainDb::ZERO);

    pub const fn from_db(db: i8) -> Result<Self, ProtocolError> {
        match RouteGainDb::new(db) {
            Ok(v) => Ok(Self::Db(v)),
            Err(e) => Err(e),
        }
    }

    pub const fn is_unity(self) -> bool {
        matches!(self, Self::Db(d) if d.db() == 0)
    }

    pub const fn is_muted(self) -> bool {
        matches!(self, Self::Muted)
    }

    pub const fn db(self) -> Option<i8> {
        match self {
            Self::Db(d) => Some(d.db()),
            Self::Muted => None,
        }
    }

    /// Exact linear multiplier in `[0.0, 1.0]`.
    pub fn linear(self) -> f32 {
        match self {
            Self::Db(d) => d.linear(),
            Self::Muted => 0.0,
        }
    }
}

impl Default for RouteGain {
    fn default() -> Self {
        Self::UNITY
    }
}

/// Per-output stereo audition listening mode (D22).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorMode {
    #[default]
    Stereo,
    Mono,
    Left,
    Right,
    Side,
}

impl MonitorMode {
    #[allow(clippy::trivially_copy_pass_by_ref)]
    pub const fn is_default(&self) -> bool {
        matches!(self, Self::Stereo)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stereo => "stereo",
            Self::Mono => "mono",
            Self::Left => "left",
            Self::Right => "right",
            Self::Side => "side",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.eq_ignore_ascii_case("stereo") {
            Some(Self::Stereo)
        } else if s.eq_ignore_ascii_case("mono") {
            Some(Self::Mono)
        } else if s.eq_ignore_ascii_case("left") {
            Some(Self::Left)
        } else if s.eq_ignore_ascii_case("right") {
            Some(Self::Right)
        } else if s.eq_ignore_ascii_case("side") {
            Some(Self::Side)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_gain_bounds_and_lut_monotonicity() {
        assert!(RouteGainDb::new(-61).is_err());
        assert!(RouteGainDb::new(1).is_err());
        assert_eq!(RouteGain::UNITY.linear(), 1.0);
        assert_eq!(RouteGain::Muted.linear(), 0.0);
        assert!((RouteGainDb::MIN.linear() - 0.001).abs() < 1e-6);
        let minus_six = RouteGainDb::new(-6).map_or(0.0, RouteGainDb::linear);
        assert!((minus_six - 0.501_187_2).abs() < 1e-6);

        let mut prev = 0.0_f32;
        for db in MIN_ROUTE_GAIN_DB..=MAX_ROUTE_GAIN_DB {
            let lin = RouteGainDb::new(db).map_or(0.0, RouteGainDb::linear);
            assert!(lin > prev, "LUT must be strictly increasing at {db} dB");
            assert!(lin <= 1.0);
            prev = lin;
        }
    }

    #[test]
    fn route_gain_and_monitor_mode_json_roundtrip() {
        assert_eq!(
            serde_json::from_str::<RouteGain>(r#"{"db":-6}"#).ok(),
            RouteGain::from_db(-6).ok()
        );
        assert_eq!(
            serde_json::from_str::<RouteGain>(r#""muted""#).ok(),
            Some(RouteGain::Muted)
        );
        assert!(serde_json::from_str::<RouteGain>(r#"{"db":-61}"#).is_err());
        assert!(serde_json::from_str::<RouteGain>(r#"{"db":1}"#).is_err());

        for mode in [
            MonitorMode::Stereo,
            MonitorMode::Mono,
            MonitorMode::Left,
            MonitorMode::Right,
            MonitorMode::Side,
        ] {
            assert_eq!(MonitorMode::parse(mode.as_str()), Some(mode));
        }
    }
}
