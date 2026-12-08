//! Layer 5 runtime verification: proves `CompiledGraph::process_block_rt`, `AtomicOutputMeter`,
//! and `DiagRing::push_rt` perform ZERO heap allocations on the real-time audio path (Invariant I2).

use core::alloc::{GlobalAlloc, Layout};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::alloc::System;
use std::sync::Arc;
use sz_dsp::StereoMeterState;
use sz_engine::diag::{DiagEvent, DiagKind, DiagRing};
use sz_engine::meters::AtomicOutputMeter;
use sz_engine::{CompiledGraph, CompiledOutput, LinearGainProcessor};
use sz_protocol::{ChannelPair, SampleRate};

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

    let mut graph = CompiledGraph::new(
        SampleRate::HZ_48000,
        64,
        false,
        vec![
            // Primary monitors 1/2: System Audio + Hardware Input 0 through -6 dB gain (~0.5)
            CompiledOutput {
                channels: ChannelPair::PAIR_1_2,
                bypassed: false,
                reads_system: true,
                hardware_input_indices: vec![0],
                chain: vec![Box::new(LinearGainProcessor { gain: 0.5 })],
                meter: StereoMeterState::new(SampleRate::HZ_48000),
                atomic_meter: Some(Arc::clone(&primary_meter)),
            },
            // Secondary analyzer 5/6: unprocessed System Audio copy (Babyface outs 5/6 use case)
            CompiledOutput {
                channels: ChannelPair::PAIR_5_6,
                bypassed: false,
                reads_system: true,
                hardware_input_indices: Vec::new(),
                chain: Vec::new(),
                meter: StereoMeterState::new(SampleRate::HZ_48000),
                atomic_meter: Some(Arc::clone(&secondary_meter)),
            },
        ],
    );

    let diag: DiagRing<64> = DiagRing::new();
    let sys_l = [0.4_f32; 64];
    let sys_r = [0.4_f32; 64];
    let hw_l = [0.2_f32; 64];
    let hw_r = [0.2_f32; 64];
    let mut ch0 = [0.0_f32; 64];
    let mut ch1 = [0.0_f32; 64];
    let mut ch2 = [0.0_f32; 64];
    let mut ch3 = [0.0_f32; 64];
    let mut ch4 = [0.0_f32; 64];
    let mut ch5 = [0.0_f32; 64];

    ALLOC_COUNT.store(0, Ordering::SeqCst);
    TRAP_ACTIVE.store(true, Ordering::SeqCst);

    for tick in 0..256_u64 {
        let mut outs: [&mut [f32]; 6] =
            [&mut ch0, &mut ch1, &mut ch2, &mut ch3, &mut ch4, &mut ch5];
        graph.process_block_rt(&sys_l, &sys_r, &[(&hw_l, &hw_r)], &mut outs);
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

    // Primary 1/2 got (0.4 + 0.2) * 0.5 = 0.3
    assert!((ch0[0] - 0.3).abs() < 1e-6);
    // Secondary analyzer 5/6 got raw system 0.4
    assert!((ch4[0] - 0.4).abs() < 1e-6);

    // Atomic meters captured peaks and finite LUFS-S without allocating on audio thread.
    let pm = primary_meter.take_snapshot();
    let sm = secondary_meter.take_snapshot();
    assert!((pm.peak_left - 0.3).abs() < 1e-6);
    assert!((sm.peak_left - 0.4).abs() < 1e-6);
    assert!(pm.lufs_short.is_finite() && pm.lufs_short > -30.0);
    assert!(diag.pop().is_some());
}
