use super::*;
use proptest::prelude::*;
use sz_protocol::BufferFrames;

/// High-precision f64 reference implementation for differential testing (Layer 3).
fn reference_meter_f64(left: &[f32], right: &[f32], sample_rate: SampleRate) -> (f64, f64, f64) {
    let alpha = 1.0_f64 / (3.0_f64 * f64::from(sample_rate.hz()));
    let mut pl = 0.0_f64;
    let mut pr = 0.0_f64;
    let mut ema = 0.0_f64;
    for (&l_raw, &r_raw) in left.iter().zip(right.iter()) {
        let max = f64::from(StereoMeterState::MAX_SAMPLE);
        let l = if l_raw.is_finite() {
            f64::from(l_raw).clamp(-max, max)
        } else {
            0.0
        };
        let r = if r_raw.is_finite() {
            f64::from(r_raw).clamp(-max, max)
        } else {
            0.0
        };
        pl = pl.max(l.abs());
        pr = pr.max(r.abs());
        let power = f64::midpoint(l * l, r * r);
        ema += alpha * (power - ema);
    }
    (pl, pr, ema)
}

#[test]
fn latency_at_64_frames_48khz_meets_i4_budget() {
    // Real reachable values: wired 64-frame floor (buf+16) and initial (buf+32) safety offsets.
    let (initial, floor) = compute_safety_floor(BufferFrames::F64.frames(), false);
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
    let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(80), 80);
    assert_eq!(tuner.on_underrun().frames(), 96);
    for _ in 0..(SafetyOffsetTuner::STABLE_CALLBACKS_BEFORE_TIGHTEN - 1) {
        assert_eq!(tuner.on_clean_callback().frames(), 96);
    }
    assert_eq!(tuner.on_clean_callback().frames(), 92);
    // Never drops below min_frames
    let mut at_min = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(82), 80);
    for _ in 0..SafetyOffsetTuner::STABLE_CALLBACKS_BEFORE_TIGHTEN {
        let _ = at_min.on_clean_callback();
    }
    assert_eq!(at_min.current().frames(), 80);

    // Bluetooth / AirPods Pro (512-frame native buffer) must never get Babyface's 80-frame floor
    let (wired_init, wired_min) = compute_safety_floor(64, false);
    assert_eq!((wired_init.frames(), wired_min), (96, 80));
    let (bt_init, bt_min) = compute_safety_floor(512, true);
    assert_eq!((bt_init.frames(), bt_min), (1536, 1536));
    // Even a stale learned 80-frame offset is clamped up to 1536 on wireless
    let bt_tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(80), bt_min);
    assert_eq!(bt_tuner.current().frames(), 1536);

    for (hz, frames, expected) in [
        (44_100, 512, 1453),
        (96_000, 1024, 3072),
        (192_000, 4096, 8192),
    ] {
        let (initial, floor) = crate::safety_for_rate(frames, true, SampleRate::clamp(hz));
        assert_eq!((initial.frames(), floor), (expected, expected));
    }

    // StereoMeterState: reset_peaks clears peaks and silence decays EMA downward
    let mut meter = StereoMeterState::new(SampleRate::HZ_48000);
    meter.process_block(&[0.5; 64], &[0.25; 64]);
    assert!((meter.peak_left() - 0.5).abs() < 1e-6);
    assert!((meter.peak_right() - 0.25).abs() < 1e-6);
    let ema_hot = meter.mean_square();
    meter.reset_peaks();
    assert_eq!(meter.peak_left(), 0.0);
    assert_eq!(meter.peak_right(), 0.0);
    meter.process_block(&[0.0; 256], &[0.0; 256]);
    assert!(meter.mean_square() < ema_hot);

    // Finite but absurd samples (a broken plug-in) never poison the mean square (Kani find).
    let mut garbage = StereoMeterState::new(SampleRate::HZ_48000);
    garbage.process_block(&[3.3e35, -1.5e38], &[f32::MAX, 1.0]);
    garbage.process_block(&[1.0, 0.5], &[f32::MIN, 0.0]);
    assert!(garbage.mean_square().is_finite());
    assert_eq!(garbage.peak_left(), StereoMeterState::MAX_SAMPLE);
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
    ) {
        let mut tuner = SafetyOffsetTuner::new(SafetyOffsetFrames::clamp(min_f), min_f);
        for underrun in events {
            let val = if underrun {
                tuner.on_underrun()
            } else {
                tuner.on_clean_callback()
            };
            prop_assert!(val.frames() >= min_f);
            prop_assert!(val.frames() <= sz_protocol::MAX_SAFETY_OFFSET_FRAMES);
        }
    }

    /// Differential test: f32 RT meter matches f64 reference within tolerance.
    #[test]
    fn rt_meter_matches_f64_reference(
        samples in proptest::collection::vec((-1.0_f32..=1.0_f32, -1.0_f32..=1.0_f32), 1..512),
    ) {
        let mut left = [0.0_f32; 512];
        let mut right = [0.0_f32; 512];
        let n = samples.len();
        for (i, &(l, r)) in samples.iter().enumerate() {
            if let Some(slot) = left.get_mut(i) {
                *slot = l;
            }
            if let Some(slot) = right.get_mut(i) {
                *slot = r;
            }
        }
        let (Some(l_slice), Some(r_slice)) = (left.get(..n), right.get(..n)) else {
            return Ok(());
        };
        let mut rt = StereoMeterState::new(SampleRate::HZ_48000);
        rt.process_block(l_slice, r_slice);
        let (ref_l, ref_r, ref_ema) = reference_meter_f64(l_slice, r_slice, SampleRate::HZ_48000);

        prop_assert!((f64::from(rt.peak_left()) - ref_l).abs() < 1e-6);
        prop_assert!((f64::from(rt.peak_right()) - ref_r).abs() < 1e-6);
        prop_assert!((f64::from(rt.mean_square()) - ref_ema).abs() < 1e-5);
    }
}
