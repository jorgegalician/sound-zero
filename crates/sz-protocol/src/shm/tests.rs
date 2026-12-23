use super::*;
use crate::{
    BufferFrames, ChannelPair, MAX_SAFETY_OFFSET_FRAMES, RingCapacityFrames, SafetyOffsetFrames,
    SampleRate,
};

const NOMINAL_TPF: f64 = 500.0;

fn block() -> RawSharedBlockHeader {
    let mut raw = RawSharedBlockHeader {
        header: RawSharedHeader::new_default(),
        app: RawAppState::zeroed(),
        driver: RawDriverState::zeroed(),
    };
    raw.app.anchor_sample_bits = 128.0_f64.to_bits();
    raw.app.ticks_per_frame_bits = NOMINAL_TPF.to_bits();
    raw
}

#[test]
fn shared_magic_spells_szro_in_little_endian() {
    assert_eq!(SHARED_MAGIC, u32::from_le_bytes(*b"SZRO"));
}

#[test]
fn unknown_attach_status_codes_are_bad_messages() {
    use AttachStatus::{BadMessage, BadVersion, Busy, Ok, Refused};
    assert_eq!(
        [0, 1, 2, 3, 4, 99].map(AttachStatus::from_u32),
        [Ok, Refused, Busy, BadVersion, BadMessage, BadMessage]
    );
}

#[test]
fn untrusted_numbers_clamp_into_range() {
    assert_eq!(
        [1_000, 48_000, 500_000].map(|hz| SampleRate::clamp(hz).hz()),
        [8_000, 48_000, 192_000]
    );
    assert_eq!(
        [8, 64, 65, 9_000].map(|n| BufferFrames::clamp_pow2(n).frames()),
        [16, 64, 128, 4_096]
    );
    assert_eq!(
        [80, MAX_SAFETY_OFFSET_FRAMES + 1].map(|n| SafetyOffsetFrames::clamp(n).frames()),
        [80, MAX_SAFETY_OFFSET_FRAMES]
    );
    let ring = RingCapacityFrames::DEFAULT;
    assert_eq!((ring.frames(), ring.mask()), (32_768, 32_767));
}

#[test]
fn channel_pairs_overlap_when_they_share_a_channel() -> Result<(), ProtocolError> {
    let outs_5_6 = ChannelPair::PAIR_5_6;
    assert_eq!((outs_5_6.left(), outs_5_6.right()), (4, 5));
    let shifted = ChannelPair::new(1)?;
    assert!(ChannelPair::PAIR_1_2.overlaps(ChannelPair::PAIR_1_2));
    assert!(ChannelPair::PAIR_1_2.overlaps(shifted) && shifted.overlaps(ChannelPair::PAIR_1_2));
    assert!(!ChannelPair::PAIR_1_2.overlaps(ChannelPair::PAIR_3_4));
    Ok(())
}

#[test]
fn decoding_refuses_a_foreign_or_newer_block() {
    let mut foreign = block();
    foreign.header.magic = 7;
    assert_eq!(
        SanitizedAppState::decode_untrusted(&foreign, NOMINAL_TPF),
        Err(ProtocolError::BadMagic(7))
    );
    let mut newer = block();
    newer.header.version = PROTOCOL_VERSION + 1;
    assert_eq!(
        SanitizedAppState::decode_untrusted(&newer, NOMINAL_TPF),
        Err(ProtocolError::UnsupportedVersion(PROTOCOL_VERSION + 1))
    );
}

#[test]
fn a_clock_more_than_half_a_percent_off_nominal_is_ignored() -> Result<(), ProtocolError> {
    for (tpf, trusted) in [(500.0_f64, true), (503.0, false), (497.0, false)] {
        let mut raw = block();
        raw.app.ticks_per_frame_bits = tpf.to_bits();
        let state = SanitizedAppState::decode_untrusted(&raw, NOMINAL_TPF)?;
        assert_eq!(state.ticks_per_frame, trusted.then_some(tpf), "{tpf}");
        assert_eq!(state.anchor_sample, trusted.then_some(128.0), "{tpf}");
    }
    Ok(())
}

#[test]
fn the_device_hides_when_a_heartbeat_stops() -> Result<(), ProtocolError> {
    const LAST: u64 = 500;
    const ATTACH: u64 = 100;
    let s = SanitizedAppState::decode_untrusted(&block(), NOMINAL_TPF)?;
    let timeout = LAST + HEARTBEAT_TIMEOUT_MS;

    assert!(s.should_device_be_visible(timeout, LAST, LAST, ATTACH));
    assert!(!s.should_device_be_visible(timeout + 1, LAST, LAST, ATTACH));
    // The app still pulses but its audio thread hangs.
    assert!(!s.should_device_be_visible(timeout + 1, timeout + 1, LAST, ATTACH));
    // Pulsing, but audio has not started since the attach.
    assert!(s.should_device_be_visible(1_500, 1_500, 0, ATTACH));
    assert!(!s.should_device_be_visible(ATTACH + MAX_SILENCE_RECOVERY_MS, 2_100, 0, ATTACH));
    // Attached, first pulse still to come.
    assert!(s.should_device_be_visible(500, 0, 0, ATTACH));
    assert!(!s.should_device_be_visible(ATTACH + ATTACH_GRACE_MS, 0, 0, ATTACH));
    // Never attached.
    assert!(!s.should_device_be_visible(1_000, 0, 0, 0));
    Ok(())
}

#[test]
fn a_clean_detach_hides_the_device_at_once() -> Result<(), ProtocolError> {
    let mut raw = block();
    raw.app.clean_detach = 1;
    let state = SanitizedAppState::decode_untrusted(&raw, NOMINAL_TPF)?;
    assert!(!state.should_device_be_visible(1_000, 500, 500, 100));
    Ok(())
}
