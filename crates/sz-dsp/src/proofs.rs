//! Kani proofs (Layer 4): properties checked for every input, not sampled ones.
//! Run with `cargo kani -p sz-dsp` (part of `./tools/gate.sh`).

use crate::{
    MAX_METER_SAMPLE, RingReadStatus, SafetyOffsetTuner, inspect_ring, peak, ring_slot,
    safety_for_rate,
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

/// The safety floor, start and ceiling are valid offsets in that order, and the floor covers the
/// device buffer whenever the buffer leaves room for it.
#[kani::proof]
fn safety_floor_is_valid() {
    let (buffer, wireless): (u32, bool) = (kani::any(), kani::any());
    let (initial, floor, max) = safety_for_rate(buffer, wireless, SampleRate::clamp(kani::any()));
    assert!(floor <= initial.frames() && initial.frames() <= max);
    assert!(max <= MAX_SAFETY_OFFSET_FRAMES);
    if buffer <= sz_protocol::MAX_BUFFER_FRAMES {
        assert!(floor > buffer);
    }
}

/// Inductive tuner invariant: from any state with `min <= current <= max`, neither an underrun nor
/// a clean callback takes the offset out of that range (D38).
#[kani::proof]
fn safety_tuner_keeps_its_floor() {
    let min: u32 = kani::any();
    let max: u32 = kani::any();
    let current: u32 = kani::any();
    kani::assume(min <= current && current <= max && max <= MAX_SAFETY_OFFSET_FRAMES);
    let mut t = SafetyOffsetTuner {
        current: SafetyOffsetFrames::clamp(current),
        min_frames: min,
        max_frames: max,
        stable_callbacks: kani::any(),
    };
    let after = if kani::any() {
        t.widen(kani::any())
    } else {
        t.on_clean_callback()
    };
    assert!(after.frames() >= min && after.frames() <= max);
    assert!(t.min_frames == min && t.max_frames == max);
}

/// A new tuner always starts inside its own range, whatever was saved.
#[kani::proof]
fn safety_tuner_starts_inside_its_range() {
    let saved = SafetyOffsetFrames::clamp(kani::any());
    let t = SafetyOffsetTuner::new(saved, kani::any(), kani::any());
    assert!(t.min_frames <= t.current().frames() && t.current().frames() <= t.max_frames);
    assert!(t.max_frames <= MAX_SAFETY_OFFSET_FRAMES);
}

/// Whatever a plug-in outputs (NaN, Inf, huge values), the metered peak is finite, non-negative and
/// at least as large as every ordinary sample, in the eight-wide part of the loop and after it.
#[kani::proof]
#[kani::unwind(11)]
fn peak_is_finite_and_covers_every_sample() {
    let samples: [f32; 9] = kani::any();
    let p = peak(&samples);
    assert!(p >= 0.0 && p <= MAX_METER_SAMPLE);
    let i: usize = kani::any();
    kani::assume(i < 9 && samples[i].abs() <= MAX_METER_SAMPLE);
    assert!(p >= samples[i].abs());
}

/// Monitoring modes never amplify above the input stereo peak and never produce non-finite output
/// on bounded finite audio samples (D22).
#[kani::proof]
fn monitor_mode_never_clips_or_amplifies() {
    let l: f32 = kani::any();
    let r: f32 = kani::any();
    kani::assume(l.is_finite() && r.is_finite() && l.abs() <= 64.0 && r.abs() <= 64.0);
    let peak = l.abs().max(r.abs());
    let idx: u8 = kani::any();
    kani::assume(idx < 5);
    let mode = match idx {
        0 => sz_protocol::MonitorMode::Stereo,
        1 => sz_protocol::MonitorMode::Mono,
        2 => sz_protocol::MonitorMode::Left,
        3 => sz_protocol::MonitorMode::Right,
        _ => sz_protocol::MonitorMode::Side,
    };
    let (ol, or) = crate::monitor_sample(mode, l, r);
    assert!(ol.is_finite() && or.is_finite());
    assert!(ol.abs() <= peak + 1e-5 && or.abs() <= peak + 1e-5);
}
