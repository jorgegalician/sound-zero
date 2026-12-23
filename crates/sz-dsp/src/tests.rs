use super::*;
use proptest::prelude::*;
use sz_protocol::BufferFrames;

/// Plain f64 reference for the vectorised meter (Layer 3 differential test).
fn reference_peak_f64(samples: &[f32]) -> f64 {
    let max = f64::from(MAX_METER_SAMPLE);
    samples
        .iter()
        .filter(|x| x.is_finite())
        .fold(0.0, |p, &x| p.max(f64::from(x).abs().min(max)))
}

#[test]
fn latency_at_64_frames_48khz_meets_i4_budget() {
    // Real reachable values: wired 64-frame floor (buf+16) and initial (buf+32) safety offsets.
    let (initial, floor, _) = compute_safety_floor(BufferFrames::F64.frames(), false);
    assert_eq!((initial.frames(), floor), (96, 80));
    for safety in [floor, initial.frames()] {
        let lb = LatencyBreakdown::new(SampleRate::HZ_48000, SafetyOffsetFrames::clamp(safety), 0);
        // The safety offset already includes the 64-frame IO hop; it must not be added twice.
        assert_eq!(lb.total_frames(), u64::from(safety));
        assert!(
            lb.total_ms() <= 2.0,
            "{safety} frames = {} ms",
            lb.total_ms()
        );
    }
    assert!(
        (LatencyBreakdown::new(SampleRate::HZ_48000, initial, 0).total_ms() - 2.0).abs() < 1e-9
    );

    let with_plugin = LatencyBreakdown::new(SampleRate::HZ_48000, initial, 4_096);
    assert_eq!(with_plugin.total_frames(), 4_192);
    assert!((with_plugin.total_ms() - 4_192.0 * 1_000.0 / 48_000.0).abs() < 1e-9);
}

#[test]
fn ring_inspect_safety_tuner_and_meter_exact_boundaries() {
    let cap = RingCapacityFrames::DEFAULT;
    // Underrun: consumer ahead of producer (wraparound negative distance)
    assert_eq!(
        inspect_ring(100, 120, 64, cap),
        RingReadStatus::Underrun { missing: 20 }
    );
    // Underrun: producer ahead but fewer than needed frames
    assert_eq!(
        inspect_ring(130, 100, 64, cap),
        RingReadStatus::Underrun { missing: 34 }
    );
    // Ready: exact needed frames
    assert_eq!(
        inspect_ring(164, 100, 64, cap),
        RingReadStatus::Ready { available: 64 }
    );
    // Overrun: producer lapped ring capacity
    assert_eq!(
        inspect_ring(40_000, 0, 64, cap),
        RingReadStatus::Overrun {
            dropped: 40_000 - u64::from(cap.frames())
        }
    );

    // SafetyOffsetTuner: step up on underrun, tighten only after STABLE_CALLBACKS_BEFORE_TIGHTEN
    let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(80), 80, 352);
    assert_eq!(tuner.on_underrun().frames(), 96);
    for _ in 0..(SafetyOffsetTuner::STABLE_CALLBACKS_BEFORE_TIGHTEN - 1) {
        assert_eq!(tuner.on_clean_callback().frames(), 96);
    }
    assert_eq!(tuner.on_clean_callback().frames(), 92);
    // Never drops below min_frames
    let mut at_min = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(82), 80, 352);
    for _ in 0..SafetyOffsetTuner::STABLE_CALLBACKS_BEFORE_TIGHTEN {
        let _ = at_min.on_clean_callback();
    }
    assert_eq!(at_min.current().frames(), 80);

    // Bluetooth / AirPods Pro (512-frame native buffer) must never get Babyface's 80-frame floor
    let (wired_init, wired_min, wired_max) = compute_safety_floor(64, false);
    assert_eq!((wired_init.frames(), wired_min, wired_max), (96, 80, 352));
    let (bt_init, bt_min, bt_max) = compute_safety_floor(512, true);
    assert_eq!((bt_init.frames(), bt_min, bt_max), (1536, 1536, 3936));
    // Even a stale learned 80-frame offset is clamped up to 1536 on wireless
    let bt_tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(80), bt_min, bt_max);
    assert_eq!(bt_tuner.current().frames(), 1536);

    for (hz, frames, expected) in [
        (44_100, 512, 1453),
        (96_000, 1024, 3072),
        (192_000, 4096, 8192),
    ] {
        let (initial, floor, _) = crate::safety_for_rate(frames, true, SampleRate::clamp(hz));
        assert_eq!((initial.frames(), floor), (expected, expected));
    }

    // Broken plug-in output never reaches the meter as NaN, infinity or an absurd level.
    assert_eq!(peak(&[]), 0.0);
    assert_eq!(peak(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY]), 0.0);
    assert_eq!(peak(&[f32::NAN, -0.5, 0.25]), 0.5);
    assert_eq!(peak(&[3.3e35, 1.0]), MAX_METER_SAMPLE);
}

proptest! {
    #[test]
    fn ring_slot_always_within_capacity(pos in any::<u64>()) {
        let cap = RingCapacityFrames::DEFAULT;
        prop_assert!(ring_slot(pos, cap) < cap.frames() as usize);
    }

    #[test]
    fn ring_inspect_handles_u64_wraparound(
        read_pos in any::<u64>(),
        delta in 64u64..=32_768u64,
    ) {
        let cap = RingCapacityFrames::DEFAULT;
        let write_pos = read_pos.wrapping_add(delta);
        let status = inspect_ring(write_pos, read_pos, 64, cap);
        let ok = matches!(
            status,
            RingReadStatus::Ready { available } if u64::from(available) == delta
        );
        prop_assert!(ok);
    }

    #[test]
    fn safety_tuner_never_violates_bounds(
        events in proptest::collection::vec(any::<bool>(), 0..500),
        min_f in 0u32..128,
        range in 0u32..512,
    ) {
        let max_f = min_f + range;
        let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(min_f), min_f, max_f);
        for underrun in events {
            let val = if underrun {
                tuner.on_underrun()
            } else {
                tuner.on_clean_callback()
            };
            prop_assert!(val.frames() >= min_f);
            prop_assert!(val.frames() <= max_f);
        }
    }

    /// Every length, so both the eight-wide loop and its remainder are compared.
    #[test]
    fn peak_matches_the_f64_reference(
        samples in proptest::collection::vec(
            prop_oneof![4 => -1.0_f32..=1.0, 1 => any::<f32>()],
            0..80,
        ),
    ) {
        let difference = f64::from(peak(&samples)) - reference_peak_f64(&samples);
        prop_assert!(difference.abs() < 1e-12);
    }
}
