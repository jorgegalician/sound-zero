//! Effective routing is chosen against the callback's actual output count.
use sz_dsp::StereoMeterState;
use sz_engine::{
    CompiledGraph, CompiledInput, CompiledOutput, InputSource, LinearGainProcessor, OutputFeed,
    RouteFeed,
};
use sz_protocol::{ChannelPair, MonitorMode, SampleRate};

#[test]
fn stereo_fallback_preserves_main_and_restores_saved_routes() {
    let rate = SampleRate::HZ_48000;
    let input = CompiledInput {
        source: InputSource::System,
        bypassed: false,
        chain: vec![],
        meter: StereoMeterState::new(rate),
        atomic_meter: None,
    };
    let output = |channels, gain| CompiledOutput {
        channels,
        bypassed: false,
        monitor_mode: MonitorMode::Stereo,
        feed: OutputFeed::Inputs(vec![RouteFeed::unity(0)]),
        chain: vec![Box::new(LinearGainProcessor { gain })],
        meter: StereoMeterState::new(rate),
        atomic_meter: None,
    };
    let mut graph = CompiledGraph::new(
        rate,
        64,
        false,
        vec![input],
        vec![
            output(ChannelPair::PAIR_3_4, 0.5),
            output(ChannelPair::PAIR_1_2, 0.25),
        ],
    );
    let (mut a, mut b, mut c, mut d) = ([0.0; 64], [0.0; 64], [0.0; 64], [0.0; 64]);
    graph.process_block_rt(&[1.0; 64], &[1.0; 64], &[], &mut [&mut a, &mut b]);
    assert!(a.iter().chain(&b).all(|x| (*x - 0.5).abs() < f32::EPSILON));
    graph.process_block_rt(
        &[1.0; 64],
        &[1.0; 64],
        &[],
        &mut [&mut a, &mut b, &mut c, &mut d],
    );
    assert!(a.iter().chain(&b).all(|x| (*x - 0.25).abs() < f32::EPSILON));
    assert!(c.iter().chain(&d).all(|x| (*x - 0.5).abs() < f32::EPSILON));
    graph.process_block_rt(
        &[f32::NAN; 64],
        &[f32::INFINITY; 64],
        &[],
        &mut [&mut a, &mut b],
    );
    assert!(a.iter().chain(&b).all(|x| x.is_finite()));
}
