use super::*;
use crate::{
    BufferFrames, ChannelPair, MAX_SAFETY_OFFSET_FRAMES, RingCapacityFrames, SafetyOffsetFrames,
    SampleRate,
};
use proptest::prelude::*;

#[test]
fn protocol_types_attach_status_and_visibility_exact_contracts() {
    assert_eq!(SHARED_MAGIC, u32::from_le_bytes(*b"SZRO"));
    assert_eq!(RATE_SCALAR_NOMINAL_Q32, 4_294_967_296);
    assert_eq!(
        (
            AttachStatus::from_u32(0),
            AttachStatus::from_u32(1),
            AttachStatus::from_u32(2),
            AttachStatus::from_u32(3),
            AttachStatus::from_u32(4),
            AttachStatus::from_u32(99),
        ),
        (
            AttachStatus::Ok,
            AttachStatus::Refused,
            AttachStatus::Busy,
            AttachStatus::BadVersion,
            AttachStatus::BadMessage,
            AttachStatus::BadMessage,
        )
    );
    assert_eq!(
        (
            SampleRate::clamp(1_000).hz(),
            SampleRate::clamp(48_000).hz(),
            SampleRate::clamp(500_000).hz(),
            BufferFrames::clamp_pow2(8).frames(),
            BufferFrames::clamp_pow2(64).frames(),
            BufferFrames::clamp_pow2(9_000).frames(),
        ),
        (8_000, 48_000, 192_000, 16, 64, 4_096)
    );
    assert_eq!(
        (ChannelPair::PAIR_5_6.left(), ChannelPair::PAIR_5_6.right()),
        (4, 5)
    );
    assert!(!ChannelPair::PAIR_1_2.overlaps(ChannelPair::PAIR_5_6));
    assert!(ChannelPair::PAIR_1_2.overlaps(ChannelPair::PAIR_1_2));
    assert_eq!(
        (
            RingCapacityFrames::DEFAULT.frames(),
            RingCapacityFrames::DEFAULT.mask(),
            SafetyOffsetFrames::clamp(MAX_SAFETY_OFFSET_FRAMES + 1).frames(),
            SafetyOffsetFrames::clamp(80).frames(),
        ),
        (32_768, 32_767, MAX_SAFETY_OFFSET_FRAMES, 80)
    );

    let mut raw = RawSharedBlockHeader {
        header: RawSharedHeader::new_default(),
        app: RawAppState::zeroed(),
        driver: RawDriverState::zeroed(),
    };
    raw.app.clean_detach = 0;
    raw.app.anchor_sample_bits = 128.0_f64.to_bits();
    raw.app.ticks_per_frame_bits = 500.0_f64.to_bits();
    let san = SanitizedAppState::decode_untrusted(&raw, 500.0);
    assert!(san.is_ok());
    if let Ok(s) = san {
        assert!(!s.clean_detach);
        assert_eq!(s.ticks_per_frame, Some(500.0));
        // Dual-heartbeat alive & timeout boundaries:
        assert!(s.should_device_be_visible(1_000, 500, 500, 100));
        assert!(s.should_device_be_visible(500 + HEARTBEAT_TIMEOUT_MS, 500, 500, 100));
        assert!(!s.should_device_be_visible(501 + HEARTBEAT_TIMEOUT_MS, 500, 500, 100));
        // RT hang (pulse fresh, clock_hb stale) hides immediately past timeout:
        assert!(!s.should_device_be_visible(
            501 + HEARTBEAT_TIMEOUT_MS,
            501 + HEARTBEAT_TIMEOUT_MS,
            500,
            100
        ));
        // Pre-IO startup window (clock_hb == 0): alive < MAX_SILENCE_RECOVERY_MS, hidden at/after:
        assert!(s.should_device_be_visible(1_500, 1_500, 0, 100));
        assert!(!s.should_device_be_visible(100 + MAX_SILENCE_RECOVERY_MS, 2_100, 0, 100));
        // Attach grace before first pulse (pulse == 0):
        assert!(s.should_device_be_visible(500, 0, 0, 100));
        assert!(!s.should_device_be_visible(100 + ATTACH_GRACE_MS, 0, 0, 100));
        assert!(!s.should_device_be_visible(1_000, 0, 0, 0));
    }

    raw.app.clean_detach = 1;
    raw.app.ticks_per_frame_bits = 503.0_f64.to_bits(); // > 500 * 1.005 (502.5)
    if let Ok(s) = SanitizedAppState::decode_untrusted(&raw, 500.0) {
        assert!(s.clean_detach);
        assert_eq!(s.ticks_per_frame, None);
        assert!(!s.should_device_be_visible(1_000, 500, 500, 100));
    }

    raw.app.ticks_per_frame_bits = 497.0_f64.to_bits(); // < 500 * 0.995 (497.5)
    if let Ok(s) = SanitizedAppState::decode_untrusted(&raw, 500.0) {
        assert_eq!(s.ticks_per_frame, None);
    }
}

proptest! {
    #[test]
    fn untrusted_block_decoding_never_panics_and_always_clamps(
        ring_frames in any::<u32>(),
        requested_safety in any::<u32>(),
        clean_detach in any::<u32>(),
        anchor_sample_bits in any::<u64>(),
        ticks_per_frame_bits in any::<u64>(),
        app_pulse_ticks in any::<u64>(),
    ) {
        let mut raw = RawSharedBlockHeader {
            header: RawSharedHeader::new_default(),
            app: RawAppState::zeroed(),
            driver: RawDriverState::zeroed(),
        };
        raw.header.ring_frames = ring_frames;
        raw.app.requested_safety_frames = requested_safety;
        raw.app.clean_detach = clean_detach;
        raw.app.anchor_sample_bits = anchor_sample_bits;
        raw.app.ticks_per_frame_bits = ticks_per_frame_bits;
        raw.app.app_pulse_ticks = app_pulse_ticks;

        let decoded = SanitizedAppState::decode_untrusted(&raw, 500.0);
        prop_assert!(decoded.is_ok());
        if let Ok(san) = decoded {
            prop_assert!(san.ring_capacity.frames().is_power_of_two());
            prop_assert!(san.requested_safety.frames() <= MAX_SAFETY_OFFSET_FRAMES);
            if let Some(tpf) = san.ticks_per_frame {
                prop_assert!(tpf.is_finite() && tpf > 497.5 && tpf < 502.5);
            }
        }
    }

    #[test]
    fn channel_pair_overlap_is_symmetric(a in 0u16..63, b in 0u16..63) {
        if let (Ok(pa), Ok(pb)) = (ChannelPair::new(a), ChannelPair::new(b)) {
            prop_assert_eq!(pa.overlaps(pb), pb.overlaps(pa));
            prop_assert!(pa.overlaps(pa));
        }
    }
}
