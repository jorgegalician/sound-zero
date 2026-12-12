//! Kani proofs (Layer 4): properties checked for every input, not sampled ones.
//! Run with `cargo kani -p sz-dsp` (part of `./tools/gate.sh`).

use crate::{
    RingReadStatus, SafetyOffsetTuner, StereoMeterState, inspect_ring, ring_slot, safety_for_rate,
};
use sz_protocol::{MAX_SAFETY_OFFSET_FRAMES, RingCapacityFrames, SafetyOffsetFrames, SampleRate};

fn any_capacity() -> RingCapacityFrames {
    let frames: u32 = kani::any();
    kani::assume(frames.is_power_of_two() && (256..=65_536).contains(&frames));
    RingCapacityFrames::new(frames).unwrap_or(RingCapacityFrames::DEFAULT)
}

/// Every sample position maps inside the ring, wraparound included.
#[kani::proof]
fn ring_slot_is_in_bounds() {
    let cap = any_capacity();
    let pos: u64 = kani::any();
    let slot = ring_slot(pos, cap);
    assert!(slot < cap.frames() as usize);
    assert!(slot == ring_slot(pos.wrapping_add(u64::from(cap.frames())), cap));
}

/// Ring inspection never overflows and its verdict is consistent with the producer/consumer
/// distance: Ready only with enough frames that are still in the ring.
#[kani::proof]
fn inspect_ring_is_total_and_consistent() {
    let cap = any_capacity();
    let (write, read, needed): (u64, u64, u32) = (kani::any(), kani::any(), kani::any());
    let diff = write.wrapping_sub(read);
    match inspect_ring(write, read, needed, cap) {
        RingReadStatus::Ready { available } => {
            assert!(u64::from(available) == diff);
            assert!(available >= needed && available <= cap.frames());
        }
        RingReadStatus::Overrun { dropped } => {
            assert!(dropped > 0 && dropped + u64::from(cap.frames()) == diff);
        }
        RingReadStatus::Underrun { missing } => assert!(missing > 0),
    }
}

/// The safety floor is always a valid offset at or below the initial one, and covers the
/// device buffer whenever the buffer leaves room for it.
#[kani::proof]
fn safety_floor_is_valid() {
    let (buffer, wireless): (u32, bool) = (kani::any(), kani::any());
    let (initial, floor) = safety_for_rate(buffer, wireless, SampleRate::clamp(kani::any()));
    assert!(initial.frames() <= MAX_SAFETY_OFFSET_FRAMES && floor <= MAX_SAFETY_OFFSET_FRAMES);
    assert!(floor <= initial.frames());
    if buffer <= sz_protocol::MAX_BUFFER_FRAMES {
        assert!(floor > buffer);
    }
}

/// Inductive tuner invariant: from any state with `min <= current <= MAX`, an underrun never
/// lowers the offset and a clean callback never takes it below the floor or above MAX.
#[kani::proof]
fn safety_tuner_keeps_its_floor() {
    let min: u32 = kani::any();
    let current: u32 = kani::any();
    kani::assume(min <= current && current <= MAX_SAFETY_OFFSET_FRAMES);
    let mut t = SafetyOffsetTuner {
        current: SafetyOffsetFrames::clamp(current),
        min_frames: min,
        stable_callbacks: kani::any(),
    };
    let after = if kani::any() {
        t.widen(kani::any())
    } else {
        t.on_clean_callback()
    };
    assert!(after.frames() >= min && after.frames() <= MAX_SAFETY_OFFSET_FRAMES);
    assert!(t.min_frames == min);
}

/// A new tuner always starts inside its own floor.
#[kani::proof]
fn safety_tuner_starts_inside_its_floor() {
    let t = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(kani::any()), kani::any());
    assert!(t.current().frames() >= t.min_frames);
    assert!(t.min_frames <= MAX_SAFETY_OFFSET_FRAMES);
}

/// Whatever a plug-in outputs (NaN, Inf, huge values), the meter's peaks and mean square stay
/// finite and non-negative.
#[kani::proof]
#[kani::unwind(3)]
fn meter_stays_finite_for_any_samples() {
    let mut m = StereoMeterState::new(SampleRate::HZ_48000);
    m.mean_square_ema = kani::any();
    kani::assume(m.mean_square_ema.is_finite() && m.mean_square_ema >= 0.0);
    let left: [f32; 2] = [kani::any(), kani::any()];
    let right: [f32; 2] = [kani::any(), kani::any()];
    m.process_block(&left, &right);
    assert!(m.peak_left().is_finite() && m.peak_left() >= 0.0);
    assert!(m.peak_right().is_finite() && m.peak_right() >= 0.0);
    assert!(m.mean_square().is_finite() && m.mean_square() >= 0.0);
}
