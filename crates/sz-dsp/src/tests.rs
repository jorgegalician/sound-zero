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
fn ring_inspection_boundaries() {
    use RingReadStatus::{Overrun, Ready, Underrun};
    let cap = RingCapacityFrames::DEFAULT;
    let inspect = |write, read| inspect_ring(write, read, 64, cap);
    let behind_by = |frames: u64| inspect(u64::MAX.wrapping_add(frames), u64::MAX);

    // The reader is ahead of the writer.
    assert_eq!(inspect(100, 120), Underrun { missing: 20 });
    assert_eq!(inspect(130, 100), Underrun { missing: 34 });
    assert_eq!(inspect(164, 100), Ready { available: 64 });
    // Positions wrap around u64.
    assert_eq!(behind_by(64), Ready { available: 64 });
    assert_eq!(behind_by(32_768), Ready { available: 32_768 });
    assert_eq!(behind_by(40_000), Overrun { dropped: 7_232 });
    assert_eq!(ring_slot(32_768 + 5, cap), 5);
}

#[test]
fn safety_tuner_widens_at_once_and_tightens_after_a_stable_stretch() {
    let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(80), 80, 352);
    assert_eq!(tuner.on_underrun().frames(), 96);
    for _ in 0..(SafetyOffsetTuner::STABLE_CALLBACKS_BEFORE_TIGHTEN - 1) {
        assert_eq!(tuner.on_clean_callback().frames(), 96);
    }
    assert_eq!(tuner.on_clean_callback().frames(), 92);
}

#[test]
fn safety_tuner_stays_between_its_floor_and_ceiling() {
    let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(82), 80, 100);
    for _ in 0..SafetyOffsetTuner::STABLE_CALLBACKS_BEFORE_TIGHTEN {
        let _ = tuner.on_clean_callback();
    }
    assert_eq!(tuner.current().frames(), 80);
    for _ in 0..3 {
        let _ = tuner.on_underrun();
    }
    assert_eq!(tuner.current().frames(), 100);
}

#[test]
fn safety_floor_depends_on_buffer_transport_and_rate() {
    let floor = |frames, wireless| {
        let (initial, floor, max) = compute_safety_floor(frames, wireless);
        (initial.frames(), floor, max)
    };
    assert_eq!(floor(64, false), (96, 80, 352));
    assert_eq!(floor(512, true), (1_536, 1_536, 3_936));
    for (hz, frames, expected) in [
        (44_100, 512, 1_453),
        (96_000, 1_024, 3_072),
        (192_000, 4_096, 8_192),
    ] {
        let (initial, floor, _) = crate::safety_for_rate(frames, true, SampleRate::clamp(hz));
        assert_eq!((initial.frames(), floor), (expected, expected));
    }

    // An offset learned on a wired interface is raised to the wireless floor.
    let tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(80), 1_536, 3_936);
    assert_eq!(tuner.current().frames(), 1_536);
}

/// Broken plug-in output never reaches the meter as NaN, infinity or an absurd level.
#[test]
fn peak_ignores_non_finite_samples_and_caps_huge_ones() {
    assert_eq!(peak(&[]), 0.0);
    assert_eq!(peak(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY]), 0.0);
    assert_eq!(peak(&[f32::NAN, -0.5, 0.25]), 0.5);
    assert_eq!(peak(&[3.3e35, 1.0]), MAX_METER_SAMPLE);
}

proptest! {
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
