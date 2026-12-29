//! Layer 5 runtime verification: proves `CompiledGraph::process_block_rt`, `AtomicOutputMeter`,
//! and `DiagRing::push_rt` perform ZERO heap allocations on the real-time audio path (Invariant I2).

use core::alloc::{GlobalAlloc, Layout};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::alloc::System;
use std::sync::Arc;
use sz_engine::diag::{DiagEvent, DiagKind, DiagRing};
use sz_engine::meters::AtomicOutputMeter;
use sz_engine::{
    CompiledGraph, CompiledInput, CompiledOutput, CompiledSend, InputSource, LinearGainProcessor,
    OutputFeed, RouteFeed,
};
use sz_protocol::{ChannelPair, MonitorMode, SampleRate};

struct CountingAlloc;

static TRAP_ACTIVE: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRAP_ACTIVE.load(Ordering::SeqCst) {
            ALLOC_COUNT.fetch_add(1, Ordering::SeqCst);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if TRAP_ACTIVE.load(Ordering::SeqCst) {
            ALLOC_COUNT.fetch_add(1, Ordering::SeqCst);
        }
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[test]
fn audio_callback_meters_hw_inputs_and_diag_ring_perform_zero_heap_allocations() {
    let primary_meter = Arc::new(AtomicOutputMeter::new(ChannelPair::PAIR_1_2));
    let secondary_meter = Arc::new(AtomicOutputMeter::new(ChannelPair::PAIR_5_6));
    let mirror_meter = Arc::new(AtomicOutputMeter::new(ChannelPair::PAIR_3_4));
    let mic_meter = Arc::new(AtomicOutputMeter::new(ChannelPair::PAIR_1_2));
    let rate = SampleRate::HZ_48000;

    let mut graph = CompiledGraph::new(
        rate,
        64,
        false,
        vec![
            CompiledInput {
                source: InputSource::System,
                bypassed: false,
                chain: Vec::new(),
                monitor_mode: MonitorMode::Stereo,
                atomic_meter: None,
            },
            // Hardware input 0 runs its own -6 dB chain before any output hears it.
            CompiledInput {
                source: InputSource::Hardware(0),
                bypassed: false,
                chain: vec![Box::new(LinearGainProcessor { gain: 0.5 })],
                monitor_mode: MonitorMode::Stereo,
                atomic_meter: Some(Arc::clone(&mic_meter)),
            },
        ],
        vec![
            // Primary monitors 1/2: System Audio + processed Hardware Input through -6 dB.
            CompiledOutput {
                channels: ChannelPair::PAIR_1_2,
                bypassed: false,
                monitor_mode: MonitorMode::Stereo,
                feed: OutputFeed::Inputs(vec![RouteFeed::unity(0), RouteFeed::unity(1)]),
                chain: vec![Box::new(LinearGainProcessor { gain: 0.5 })],
                atomic_meter: Some(Arc::clone(&primary_meter)),
            },
            // Secondary analyzer 5/6: unprocessed System Audio copy.
            CompiledOutput {
                channels: ChannelPair::PAIR_5_6,
                bypassed: false,
                monitor_mode: MonitorMode::Stereo,
                feed: OutputFeed::Inputs(vec![RouteFeed::unity(0)]),
                chain: Vec::new(),
                atomic_meter: Some(Arc::clone(&secondary_meter)),
            },
            // Phones 3/4 mirror Main after Main's chain, then apply their own +6 dB.
            CompiledOutput {
                channels: ChannelPair::PAIR_3_4,
                bypassed: false,
                monitor_mode: MonitorMode::Stereo,
                feed: OutputFeed::MirrorFirst,
                chain: vec![Box::new(LinearGainProcessor { gain: 2.0 })],
                atomic_meter: Some(Arc::clone(&mirror_meter)),
            },
        ],
    );

    graph.sends = vec![CompiledSend {
        channels: ChannelPair::PAIR_3_4,
        feed: RouteFeed::unity(1),
    }];
    let mut sent = [[0.0_f32; 64]; 4];

    let diag: DiagRing<64> = DiagRing::new();
    let sys_l = [0.4_f32; 64];
    let sys_r = [0.4_f32; 64];
    let hw_l = [0.2_f32; 64];
    let hw_r = [0.2_f32; 64];
    let mut ch = [[0.0_f32; 64]; 6];

    primary_meter.want_loudness(true);
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    TRAP_ACTIVE.store(true, Ordering::SeqCst);

    // Three seconds, so LUFS-S completes a window on the measured path.
    for tick in 0..2_250_u64 {
        // Starting and stopping loudness must not allocate either.
        mic_meter.want_loudness(tick.is_multiple_of(100));
        let mut outs = ch.each_mut().map(|c| &mut c[..]);
        graph.process_block_rt(&sys_l, &sys_r, &[(&hw_l, &hw_r)], &mut outs);
        sent = [[0.0; 64]; 4];
        graph.render_sends_rt(&mut sent.each_mut().map(|c| &mut c[..]));
        if tick.is_multiple_of(64) {
            diag.push_rt(DiagEvent {
                kind: DiagKind::RingUnderrun,
                value: tick,
            });
        }
    }

    TRAP_ACTIVE.store(false, Ordering::SeqCst);
    let allocs = ALLOC_COUNT.load(Ordering::SeqCst);
    assert_eq!(
        allocs, 0,
        "Real-time audio path allocated {allocs} times (violates I2)"
    );

    // Mic input: 0.2 * 0.5 = 0.1. Primary 1/2: (0.4 + 0.1) * 0.5 = 0.25.
    assert!((ch[0][0] - 0.25).abs() < 1e-6);
    // The Sound Zero input device got the processed mic, on 3/4 only.
    assert!((sent[2][0] - 0.1).abs() < 1e-6 && sent[0][0].abs() < 1e-6);
    // Secondary analyzer 5/6 got raw system 0.4.
    assert!((ch[4][0] - 0.4).abs() < 1e-6);
    // Mirror 3/4 got Main's post-chain 0.25, then its own x2.
    assert!((ch[2][0] - 0.5).abs() < 1e-6 && (ch[3][0] - 0.5).abs() < 1e-6);
    assert!((mic_meter.take_snapshot().peak_left - 0.1).abs() < 1e-6);
    assert!((mirror_meter.take_snapshot().peak_right - 0.5).abs() < 1e-6);

    // Atomic meters captured peaks and finite LUFS-S without allocating on audio thread.
    let pm = primary_meter.take_snapshot();
    let sm = secondary_meter.take_snapshot();
    assert!((pm.peak_left - 0.25).abs() < 1e-6);
    assert!((sm.peak_left - 0.4).abs() < 1e-6);
    assert!(pm.lufs_short.is_some_and(|l| l.is_finite() && l > -120.0));
    assert_eq!(sm.lufs_short, None, "nobody asked for this one");
    assert!(diag.pop().is_some());
}
