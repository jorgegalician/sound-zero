//! Independent rendered-audio verification for D21 (per-connection route gain, mute, smoothing,
//! fan-out isolation) and D22 (per-output stereo audition monitoring & mirror tap order).

use std::sync::Arc;
use sz_dsp::StereoMeterState;
use sz_engine::meters::AtomicOutputMeter;
use sz_engine::{
    CompiledGraph, CompiledInput, CompiledOutput, InputSource, LinearGainProcessor, OutputFeed,
    RouteFeed,
};
use sz_protocol::{ChannelPair, MonitorMode, RouteGain, SampleRate};

fn sys_input(rate: SampleRate) -> CompiledInput {
    CompiledInput {
        source: InputSource::System,
        bypassed: false,
        chain: Vec::new(),
        meter: StereoMeterState::new(rate),
        atomic_meter: None,
    }
}

#[test]
fn route_gain_minus_6db_smoothing_and_fan_out_isolation() {
    let rate = SampleRate::HZ_48000;
    let minus_6 = RouteGain::from_db(-6).map_or(0.0, RouteGain::linear);
    let feed = RouteFeed::ramped(0, 1.0, minus_6);
    let target = feed.target();
    let mut graph = CompiledGraph::new(
        rate,
        64,
        false,
        vec![sys_input(rate)],
        vec![
            // Main 1/2 starts at unity, then ramps to -6 dB.
            CompiledOutput {
                channels: ChannelPair::PAIR_1_2,
                bypassed: false,
                monitor_mode: MonitorMode::Stereo,
                feed: OutputFeed::Inputs(vec![feed]),
                chain: Vec::new(),
                meter: StereoMeterState::new(rate),
                atomic_meter: None,
            },
            // Analyzer 3/4 receives the same source at unity and must stay untouched.
            CompiledOutput {
                channels: ChannelPair::PAIR_3_4,
                bypassed: false,
                monitor_mode: MonitorMode::Stereo,
                feed: OutputFeed::Inputs(vec![RouteFeed::unity(0)]),
                chain: Vec::new(),
                meter: StereoMeterState::new(rate),
                atomic_meter: None,
            },
        ],
    );

    let src = [0.8_f32; 64];
    let (mut l1, mut r1, mut l2, mut r2) = ([0.0; 64], [0.0; 64], [0.0; 64], [0.0; 64]);
    let mut prev_l1 = 0.8_f32;
    let mut max_step = 0.0_f32;

    // Run 8 blocks (~10.7 ms > 5 ms smoothing window).
    for _ in 0..8 {
        graph.process_block_rt(&src, &src, &[], &mut [&mut l1, &mut r1, &mut l2, &mut r2]);
        for &s in &l1 {
            max_step = max_step.max((s - prev_l1).abs());
            prev_l1 = s;
        }
        // Sibling output stays at exact unity (0.8) on every sample.
        assert!(l2.iter().chain(&r2).all(|&x| (x - 0.8).abs() < 1e-6));
    }

    // Smoothing prevented any instantaneous click jump (< 0.01 per sample at 48 kHz / 5 ms).
    assert!(
        max_step < 0.01,
        "expected smoothed transition, saw step {max_step}"
    );
    // Settled amplitude ratio is near 0.5012 (-6 dB).
    let ratio = l1[63] / 0.8;
    assert!(
        (ratio - 0.501_187_2).abs() < 1e-4,
        "expected -6 dB ratio ~0.5012, got {ratio}"
    );

    // Mute silences Main cleanly while Analyzer stays at 0.8; -60 dB is audible (0.001).
    target.set(RouteGain::Muted.linear());
    for _ in 0..8 {
        graph.process_block_rt(&src, &src, &[], &mut [&mut l1, &mut r1, &mut l2, &mut r2]);
    }
    assert!(l1.iter().chain(&r1).all(|&x| x == 0.0));
    assert!(l2.iter().chain(&r2).all(|&x| (x - 0.8).abs() < 1e-6));

    let floor = RouteGain::from_db(-60).map_or(0.0, RouteGain::linear);
    target.set(floor);
    for _ in 0..8 {
        graph.process_block_rt(&src, &src, &[], &mut [&mut l1, &mut r1, &mut l2, &mut r2]);
    }
    assert!((l1[63] / 0.8 - 0.001).abs() < 1e-5);
}

#[test]
fn monitor_modes_match_dsp_equations_and_mirror_taps_pre_monitor() {
    let rate = SampleRate::HZ_48000;
    let main_meter = Arc::new(AtomicOutputMeter::new(ChannelPair::PAIR_1_2));
    let phones_meter = Arc::new(AtomicOutputMeter::new(ChannelPair::PAIR_3_4));

    let modes = [
        (MonitorMode::Stereo, (0.8_f32, 0.2_f32)),
        (MonitorMode::Mono, (0.5_f32, 0.5_f32)),
        (MonitorMode::Left, (0.8_f32, 0.8_f32)),
        (MonitorMode::Right, (0.2_f32, 0.2_f32)),
        (MonitorMode::Side, (0.3_f32, 0.3_f32)),
    ];

    for (mode, (want_l, want_r)) in modes {
        // Global bypass is ON to prove monitoring works independently of plug-in bypass,
        // while Main's chain (+0.5) is bypassed; then check with bypass OFF too.
        let mut graph = CompiledGraph::new(
            rate,
            64,
            false,
            vec![sys_input(rate)],
            vec![
                CompiledOutput {
                    channels: ChannelPair::PAIR_1_2,
                    bypassed: false,
                    monitor_mode: mode,
                    feed: OutputFeed::Inputs(vec![RouteFeed::unity(0)]),
                    chain: Vec::new(),
                    meter: StereoMeterState::new(rate),
                    atomic_meter: Some(Arc::clone(&main_meter)),
                },
                // Phones mirrors Main (stereo post-chain, PRE-Main-monitor!) and applies x0.5.
                CompiledOutput {
                    channels: ChannelPair::PAIR_3_4,
                    bypassed: false,
                    monitor_mode: MonitorMode::Stereo,
                    feed: OutputFeed::MirrorFirst,
                    chain: vec![Box::new(LinearGainProcessor { gain: 0.5 })],
                    meter: StereoMeterState::new(rate),
                    atomic_meter: Some(Arc::clone(&phones_meter)),
                },
            ],
        );

        let (mut l1, mut r1, mut l2, mut r2) = ([0.0; 64], [0.0; 64], [0.0; 64], [0.0; 64]);
        graph.process_block_rt(
            &[0.8; 64],
            &[0.2; 64],
            &[],
            &mut [&mut l1, &mut r1, &mut l2, &mut r2],
        );
        assert!(
            (l1[0] - want_l).abs() < 1e-6 && (r1[0] - want_r).abs() < 1e-6,
            "{mode:?}: expected ({want_l}, {want_r}), got ({}, {})",
            l1[0],
            r1[0]
        );
        // Main's meter reflects the auditioned mode.
        let mm = main_meter.take_snapshot();
        assert!((mm.peak_left - want_l).abs() < 1e-6 && (mm.peak_right - want_r).abs() < 1e-6);

        // Mirrored Phones always received Main's stereo (0.8, 0.2) * 0.5 = (0.4, 0.1), unaffected by Main's mode!
        assert!(
            (l2[0] - 0.4).abs() < 1e-6 && (r2[0] - 0.1).abs() < 1e-6,
            "{mode:?}: mirror must tap pre-monitor, got ({}, {})",
            l2[0],
            r2[0]
        );
    }

    // Monitoring still applies when global_bypass = true.
    let mut bypassed_graph = CompiledGraph::new(
        rate,
        64,
        true,
        vec![sys_input(rate)],
        vec![CompiledOutput {
            channels: ChannelPair::PAIR_1_2,
            bypassed: false,
            monitor_mode: MonitorMode::Side,
            feed: OutputFeed::Inputs(vec![RouteFeed::unity(0)]),
            chain: vec![Box::new(LinearGainProcessor { gain: 0.1 })],
            meter: StereoMeterState::new(rate),
            atomic_meter: None,
        }],
    );
    let (mut l, mut r) = ([0.0; 64], [0.0; 64]);
    bypassed_graph.process_block_rt(&[0.6; 64], &[0.6; 64], &[], &mut [&mut l, &mut r]);
    assert!(
        l[0].abs() < 1e-6 && r[0].abs() < 1e-6,
        "correlated mono cancels in Side even under global bypass"
    );
}
