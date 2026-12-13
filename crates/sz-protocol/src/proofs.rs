//! Kani proofs (Layer 4): properties checked for every input, not sampled ones.
//! Run with `cargo kani -p sz-protocol` (part of `./tools/gate.sh`).

use crate::{
    AttachStatus, BufferFrames, ChannelPair, HEARTBEAT_TIMEOUT_MS, MAX_DEVICE_CHANNELS,
    MAX_SAFETY_OFFSET_FRAMES, MAX_SAMPLE_RATE_HZ, MIN_BUFFER_FRAMES, MIN_SAMPLE_RATE_HZ,
    PROTOCOL_VERSION, RawAppState, RawDriverState, RawSharedBlockHeader, RawSharedHeader,
    RingCapacityFrames, SHARED_MAGIC, SafetyOffsetFrames, SampleRate, SanitizedAppState,
};

const MAX_FUTURE_SKEW_MS: u64 = 1_000;

/// Invariant I3: decoding any app-written bit pattern never panics, rejects only a bad
/// magic/version, and every field it hands on is inside its safe range.
#[kani::proof]
fn decode_untrusted_is_total_and_clamped() {
    let mut raw = RawSharedBlockHeader {
        header: RawSharedHeader::new_default(),
        app: RawAppState::zeroed(),
        driver: RawDriverState::zeroed(),
    };
    raw.header.magic = kani::any();
    raw.header.version = kani::any();
    raw.header.ring_frames = kani::any();
    raw.app.requested_safety_frames = kani::any();
    raw.app.clean_detach = kani::any();
    raw.app.anchor_sample_bits = kani::any();
    raw.app.ticks_per_frame_bits = kani::any();
    // The caller's nominal ticks/frame (timebase / rate): every real timebase-rate pair plus each
    // hostile class. A fully symbolic f64 here costs hours of SAT on the band multiplications;
    // the app-written fields above stay fully symbolic.
    const NOMINALS: [f64; 14] = [
        500.0,           // 24 MHz Apple silicon timebase at 48 kHz
        125.0,           // 24 MHz at 192 kHz
        3_000.0,         // 24 MHz at 8 kHz
        1e9 / 44_100.0,  // 1 GHz timebase at 44.1 kHz
        1e9 / 192_000.0, // 1 GHz at 192 kHz
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        0.0,
        -0.0,
        -500.0,
        f64::MIN_POSITIVE / 2.0, // subnormal
        f64::MAX,
        f64::EPSILON,
    ];
    let pick: usize = kani::any();
    kani::assume(pick < NOMINALS.len());
    let nominal_tpf = NOMINALS[pick];

    match SanitizedAppState::decode_untrusted(&raw, nominal_tpf) {
        Err(_) => {
            assert!(raw.header.magic != SHARED_MAGIC || raw.header.version != PROTOCOL_VERSION)
        }
        Ok(s) => {
            assert!(raw.header.magic == SHARED_MAGIC && raw.header.version == PROTOCOL_VERSION);
            assert!(s.requested_safety.frames() <= MAX_SAFETY_OFFSET_FRAMES);
            let cap = s.ring_capacity.frames();
            assert!(cap.is_power_of_two() && (256..=65_536).contains(&cap));
            assert!(s.clean_detach == (raw.app.clean_detach != 0));
            assert!(s.anchor_sample.is_some() == s.ticks_per_frame.is_some());
            if let (Some(a), Some(t)) = (s.anchor_sample, s.ticks_per_frame) {
                assert!(a.is_finite() && (-4.5e15..=4.5e15).contains(&a));
                assert!(t.is_finite() && t > 0.0);
                assert!(t > nominal_tpf * 0.995 && t < nominal_tpf * 1.005);
            }
        }
    }
}

/// Invariant I1: visibility never panics on any clock values, a clean detach always hides, and a
/// visible device always has a live heartbeat: the app pulse at most 1.2 s old, or (before the
/// first pulse) an attach at most 1 s old. So a dead app hides within the deadlines.
#[kani::proof]
fn visibility_respects_heartbeat_deadlines() {
    let mut raw = RawSharedBlockHeader {
        header: RawSharedHeader::new_default(),
        app: RawAppState::zeroed(),
        driver: RawDriverState::zeroed(),
    };
    raw.app.clean_detach = kani::any();
    let Ok(s) = SanitizedAppState::decode_untrusted(&raw, 500.0) else {
        unreachable!("a default header always decodes")
    };
    let (now, pulse, hb, attach): (u64, u64, u64, u64) =
        (kani::any(), kani::any(), kani::any(), kani::any());

    let visible = s.should_device_be_visible(now, pulse, hb, attach);
    if s.clean_detach {
        assert!(!visible);
    }
    if visible {
        let fresh = |ts: u64, max_age: u64| {
            ts != 0
                && if ts > now {
                    ts - now <= MAX_FUTURE_SKEW_MS
                } else {
                    now - ts <= max_age
                }
        };
        if pulse == 0 {
            assert!(fresh(attach, 1_000));
        } else {
            assert!(fresh(pulse, HEARTBEAT_TIMEOUT_MS));
            if hb != 0 {
                assert!(fresh(hb, HEARTBEAT_TIMEOUT_MS));
            }
        }
    }
}

/// Every refined type's clamp lands inside what its checked constructor accepts.
#[kani::proof]
fn refined_type_clamps_are_valid() {
    let x: u32 = kani::any();

    let rate = SampleRate::clamp(x);
    assert!(SampleRate::new(rate.hz()).is_ok());
    assert!((MIN_SAMPLE_RATE_HZ..=MAX_SAMPLE_RATE_HZ).contains(&x) == (rate.hz() == x));

    let buf = BufferFrames::clamp_pow2(x);
    assert!(BufferFrames::new(buf.frames()).is_ok());
    if x >= MIN_BUFFER_FRAMES && buf.frames() < 4_096 {
        assert!(buf.frames() >= x); // rounds up, never shrinks a request
    }

    let safety = SafetyOffsetFrames::clamp(x);
    assert!(SafetyOffsetFrames::new(safety.frames()).is_ok());
    assert!(safety.frames() == x.min(MAX_SAFETY_OFFSET_FRAMES));
}

/// A ring capacity is a power of two whose mask is `frames - 1` (ring index math relies on it).
#[kani::proof]
fn ring_capacity_mask_matches_frames() {
    if let Ok(cap) = RingCapacityFrames::new(kani::any()) {
        assert!(cap.frames().is_power_of_two());
        assert!(cap.mask() + 1 == u64::from(cap.frames()));
    }
}

/// Channel pairs stay on the device and overlap is symmetric and reflexive (the type-level
/// "no two outputs claim the same channels" rule depends on it).
#[kani::proof]
fn channel_pairs_are_bounded_and_overlap_is_symmetric() {
    let (Ok(a), Ok(b)) = (ChannelPair::new(kani::any()), ChannelPair::new(kani::any())) else {
        return;
    };
    assert!(a.right() == a.left() + 1 && a.right() < MAX_DEVICE_CHANNELS);
    assert!(a.overlaps(a));
    assert!(a.overlaps(b) == b.overlaps(a));
    assert!(a.overlaps(b) == (a.left().abs_diff(b.left()) <= 1));
}

/// Attach status codes round-trip, and anything unknown is treated as a bad message.
#[kani::proof]
fn attach_status_decoding_is_total() {
    let v: u32 = kani::any();
    let st = AttachStatus::from_u32(v);
    if v <= 4 {
        assert!(st as u32 == v);
    } else {
        assert!(st == AttachStatus::BadMessage);
    }
}

/// Every valid route gain stays in `[0.0, 1.0]`, never amplifies, and strictly increases with dB.
#[kani::proof]
fn route_gain_is_bounded_and_monotonic() {
    let raw: i8 = kani::any();
    let clamped = crate::RouteGainDb::clamp(raw);
    assert!(crate::RouteGainDb::new(clamped.db()).is_ok());
    let lin = clamped.linear();
    assert!(lin.is_finite() && lin > 0.0 && lin <= 1.0);
    if clamped.db() == 0 {
        assert!(lin == 1.0);
    } else if let Ok(next) = crate::RouteGainDb::new(clamped.db() + 1) {
        assert!(next.linear() > lin);
    }
    assert!(crate::RouteGain::Muted.linear() == 0.0);
}
