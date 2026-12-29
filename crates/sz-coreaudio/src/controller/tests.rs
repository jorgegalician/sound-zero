use crate::controller::LiveController;
use crate::plugin_pool::PluginPool;
use std::sync::Arc;
use sz_engine::AudioProcessor;
use sz_host::scanner::list_au_plugins;
use sz_model::reducer::{Effect, Event, reduce};
use sz_model::{AppState, ChainOwner, OutputId, PluginFormat, PluginSlot, PluginSlotStatus};
use sz_protocol::SampleRate;

type TestResult = Result<(), &'static str>;

/// Every macOS installation has this Audio Unit.
fn apple_lowpass_slot() -> Result<PluginSlot, &'static str> {
    let desc = list_au_plugins()
        .into_iter()
        .find(|p| p.vendor == "Apple" && p.name.to_lowercase().contains("lowpass"))
        .ok_or("Apple's AULowpass is missing")?;
    Ok(PluginSlot {
        plugin_id: desc.id,
        display_name: desc.name,
        nickname: None,
        format: PluginFormat::AudioUnit,
        status: PluginSlotStatus::Healthy,
        bundle_path: None,
        state_b64: None,
    })
}

fn measure_chain_peak(chain: &mut [Box<dyn AudioProcessor>], freq_hz: f64, blocks: usize) -> f32 {
    let mut left = [0.0_f32; 256];
    let mut right = [0.0_f32; 256];
    let mut phase = 0.0_f64;
    let inc = 2.0 * core::f64::consts::PI * freq_hz / 48_000.0;
    let mut peak = 0.0_f32;
    for blk in 0..blocks {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            #[allow(clippy::cast_possible_truncation)]
            let s = (0.1 * phase.sin()) as f32;
            *l = s;
            *r = s;
            phase += inc;
        }
        for proc in chain.iter_mut() {
            proc.process_rt(&mut left, &mut right);
        }
        if blk + 8 >= blocks {
            for (&l, &r) in left.iter().zip(right.iter()) {
                peak = peak.max(l.abs()).max(r.abs());
            }
        }
    }
    peak
}

fn temp_data_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("sound-zero-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn preset_recall_swaps_in_fresh_configured_instance_and_applies_state() -> TestResult {
    let initial_slot = apple_lowpass_slot()?;
    let primary = ChainOwner::Output(OutputId::primary());
    let data_dir = temp_data_dir("preset-recall");
    let mut pool = PluginPool::with_data_dir(data_dir.clone());

    let mut chain = pool.build_chain(
        &primary,
        std::slice::from_ref(&initial_slot),
        &[],
        SampleRate::HZ_48000,
    );
    assert_eq!(chain.len(), 1);
    let live_arc = pool.get_live(&primary, 0).ok_or("no live plug-in")?;

    // Capture two distinct preset states: 20 kHz (open) vs 200 Hz (attenuates 4 kHz).
    assert!(live_arc.set_au_param(0, 20_000.0));
    let open_hex = pool
        .capture_and_sync_state_hex(&primary, 0, &initial_slot)
        .ok_or("no plug-in state")?;
    let open_peak = measure_chain_peak(&mut chain, 4_000.0, 32);
    assert!(
        open_peak > 0.08,
        "expected open peak > 0.08, got {open_peak}"
    );

    assert!(live_arc.set_au_param(0, 200.0));
    let filtered_hex = pool
        .capture_and_sync_state_hex(&primary, 0, &initial_slot)
        .ok_or("no plug-in state")?;
    assert_ne!(open_hex, filtered_hex);

    // Recall 20 kHz preset on the already-loaded slot: must swap in a fresh configured instance
    // (never mutating a live RT-active instance via `set_state_bytes`) AND apply 20 kHz.
    let mut open_slot = initial_slot.clone();
    open_slot.state_b64 = Some(open_hex);
    let mut chain_open = pool.build_chain(
        &primary,
        std::slice::from_ref(&open_slot),
        &[],
        SampleRate::HZ_48000,
    );
    let recalled_arc = pool.get_live(&primary, 0).ok_or("no live plug-in")?;
    assert!(
        !Arc::ptr_eq(&live_arc, &recalled_arc),
        "preset recall must swap in a fresh configured instance so RT process_rt never races setState"
    );
    let recalled_open = measure_chain_peak(&mut chain_open, 4_000.0, 48);
    assert!(
        recalled_open > 0.08,
        "recalled 20 kHz preset must pass 4 kHz tone, got {recalled_open}"
    );

    // Rebuilding with unchanged state reuses the live instance so open editors stay alive.
    let _chain_same = pool.build_chain(&primary, &[open_slot], &[], SampleRate::HZ_48000);
    let reused_same_arc = pool.get_live(&primary, 0).ok_or("no live plug-in")?;
    assert!(
        Arc::ptr_eq(&recalled_arc, &reused_same_arc),
        "unchanged slot must reuse live plugin instance so open editors stay alive"
    );

    // Now recall 200 Hz preset: swaps in a fresh instance and 4 kHz tone must drop sharply.
    let mut filtered_slot = initial_slot;
    filtered_slot.state_b64 = Some(filtered_hex);
    let mut chain_cut = pool.build_chain(&primary, &[filtered_slot], &[], SampleRate::HZ_48000);
    let recalled_arc_2 = pool.get_live(&primary, 0).ok_or("no live plug-in")?;
    assert!(!Arc::ptr_eq(&recalled_arc, &recalled_arc_2));
    let recalled_cut = measure_chain_peak(&mut chain_cut, 4_000.0, 64);
    assert!(
        recalled_cut < recalled_open * 0.05,
        "recalled 200 Hz preset must attenuate 4 kHz (open={recalled_open}, cut={recalled_cut})"
    );
    drop(pool);
    let _ = std::fs::remove_dir_all(&data_dir);
    Ok(())
}

#[test]
fn sleep_preserves_unsaved_live_plugin_edits_across_pool_reload() -> TestResult {
    let slot = apple_lowpass_slot()?;
    let mut state = AppState::initial();
    if let Some(primary_out) = state.outputs.first_mut() {
        primary_out.chain.push(slot);
    }
    let data_dir = temp_data_dir("sleep-reload");
    let mut ctrl = LiveController::new_with_data_dir(state, false, data_dir.clone());
    let primary = ChainOwner::Output(OutputId::primary());

    // Load the plugin into the controller's live pool, then simulate an unsaved live edit (200 Hz).
    let _ = LiveController::compile_graph(&ctrl.state, &mut ctrl.plugins, SampleRate::HZ_48000);
    let live = ctrl
        .plugins
        .get_live(&primary, 0)
        .ok_or("no live plug-in")?;
    assert!(live.set_au_param(0, 200.0));

    // Sleep must sync live edits into `ctrl.state` before any subsequent wake/reconcile clears `plugins`.
    ctrl.handle_sleep();
    let saved_hex = ctrl
        .state()
        .outputs
        .first()
        .and_then(|o| o.chain.first())
        .and_then(|s| s.state_b64.as_ref());
    assert!(
        saved_hex.is_some(),
        "handle_sleep must persist live plugin state into controller state"
    );

    // Simulate wake/reconcile clearing the pool and rebuilding from `ctrl.state`.
    ctrl.plugins.clear();
    let slots = ctrl
        .state
        .outputs
        .first()
        .map_or(&[][..], |o| o.chain.as_slice());
    let mut rebuilt_chain = ctrl
        .plugins
        .build_chain(&primary, slots, &[], SampleRate::HZ_48000);
    assert_eq!(rebuilt_chain.len(), 1);
    let peak = measure_chain_peak(&mut rebuilt_chain, 4_000.0, 64);
    assert!(
        peak < 0.005,
        "rebuilt plugin after sleep/wake must retain 200 Hz live edit, got peak={peak}"
    );
    drop(ctrl);
    let _ = std::fs::remove_dir_all(&data_dir);
    Ok(())
}

#[test]
fn compile_graph_sweeps_removed_secondary_outputs_and_excludes_bypassed_latency() -> TestResult {
    let slot = apple_lowpass_slot()?;
    let mut state = AppState::initial();
    let sec_id = OutputId::new("secondary-test").map_err(|_| "bad id")?;
    let sec_owner = ChainOwner::Output(sec_id.clone());
    let primary_owner = ChainOwner::Output(OutputId::primary());
    if let Some(primary) = state.outputs.first_mut() {
        primary.chain.push(slot.clone());
    }
    state.outputs.push(sz_model::OutputNode {
        id: sec_id.clone(),
        name: "Secondary".to_owned(),
        channels: sz_protocol::ChannelPair::PAIR_5_6,
        sources: vec![sz_model::InputId::system()],
        source_gains: std::collections::BTreeMap::new(),
        chain: vec![slot],
        bypassed: false,
        is_primary: false,
        mirror_primary: false,
        monitor_mode: sz_protocol::MonitorMode::Stereo,
    });
    let data_dir = temp_data_dir("sweep-secondary");
    let mut pool = PluginPool::with_data_dir(data_dir.clone());

    let _ = LiveController::compile_graph(&state, &mut pool, SampleRate::HZ_48000);
    assert!(pool.get_live(&primary_owner, 0).is_some());
    assert!(pool.get_live(&sec_owner, 0).is_some());
    assert!(!data_dir.join("active_plugins.txt").exists());
    let mut delays = pool.slot_latencies();
    delays.sort_by_key(|d| d.owner != primary_owner);
    let owners: Vec<_> = delays.iter().map(|d| (&d.owner, d.slot_index)).collect();
    assert_eq!(owners, [(&primary_owner, 0), (&sec_owner, 0)]);

    // Global bypass reports 0 active latency.
    state.global_bypass = true;
    assert_eq!(pool.max_latency_frames(&state), 0);
    state.global_bypass = false;

    // Removing the secondary output sweeps its pooled live instance during compile_graph.
    state.outputs.retain(|o| o.id != sec_id);
    let _ = LiveController::compile_graph(&state, &mut pool, SampleRate::HZ_48000);
    assert!(pool.get_live(&primary_owner, 0).is_some());
    assert!(
        pool.get_live(&sec_owner, 0).is_none(),
        "removed secondary output must be swept from PluginPool::live"
    );

    drop(pool);
    let _ = std::fs::remove_dir_all(&data_dir);
    Ok(())
}

#[test]
fn fallback_waits_for_stereo_without_a_device_list_event() -> Result<(), sz_model::DomainError> {
    use std::time::{Duration, Instant};
    let mut state = AppState::initial();
    state.consent = sz_model::ConsentState::Granted;
    state.selected_device_uid = Some(sz_model::DeviceUid::new("Ace")?);
    state.fallback_device_uid = Some(sz_model::DeviceUid::new("Babyface")?);
    let mut ctrl = LiveController::new_with_data_dir(state, false, temp_data_dir("stereo"));
    ctrl.active_uid = ctrl.state.fallback_device_uid.clone();
    let now = Instant::now();
    assert!(!ctrl.retry_due(now, |uid| {
        assert_eq!(uid, "Ace");
        false
    }));
    assert!(!ctrl.retry_due(now + Duration::from_millis(999), |_| true));
    assert!(ctrl.retry_due(now + Duration::from_secs(1), |uid| uid == "Ace"));
    ctrl.active_uid = ctrl.state.selected_device_uid.clone();
    assert!(!ctrl.retry_due(now + Duration::from_secs(2), |_| true));
    ctrl.active_uid = ctrl.state.fallback_device_uid.clone();
    ctrl.sleeping = true;
    assert!(!ctrl.retry_due(now + Duration::from_secs(3), |_| true));
    Ok(())
}

/// Loading a preset that also changes the device or buffer replaces the desired chain while the old
/// plug-ins are still open, then captures live settings before reopening (D35).
#[test]
fn live_settings_are_never_captured_into_a_slot_they_do_not_belong_to() -> TestResult {
    let slot = apple_lowpass_slot()?;
    let mut state = AppState::initial();
    if let Some(out) = state.outputs.first_mut() {
        out.chain.push(slot);
    }
    let data_dir = temp_data_dir("foreign-capture");
    let mut ctrl = LiveController::new_with_data_dir(state, false, data_dir.clone());
    let primary = ChainOwner::Output(OutputId::primary());
    let _ = LiveController::compile_graph(&ctrl.state, &mut ctrl.plugins, SampleRate::HZ_48000);
    let live = ctrl
        .plugins
        .get_live(&primary, 0)
        .ok_or("no live plug-in")?;
    let first = |ctrl: &LiveController| {
        ctrl.state
            .outputs
            .first()
            .and_then(|o| o.chain.first())
            .cloned()
    };
    assert!(live.set_au_param(0, 20_000.0));
    ctrl.sync_live_plugin_states();
    let preset = first(&ctrl);
    assert!(live.set_au_param(0, 200.0));
    ctrl.sync_live_plugin_states();
    assert_ne!(
        first(&ctrl),
        preset,
        "edits to the slot's own plug-in are captured"
    );

    let mut other = preset.clone();
    if let Some(slot) = other.as_mut() {
        slot.plugin_id = "au:other:plug:in".to_owned();
        slot.state_b64 = None;
    }
    for wanted in [preset, other] {
        if let Some(out) = ctrl.state.outputs.first_mut() {
            out.chain = wanted.iter().cloned().collect();
        }
        ctrl.sync_live_plugin_states();
        assert_eq!(first(&ctrl), wanted);
        let saved = ctrl.snapshot_state_with_live_plugins();
        assert_eq!(
            saved.outputs.first().and_then(|o| o.chain.first()),
            wanted.as_ref()
        );
    }
    drop(ctrl);
    let _ = std::fs::remove_dir_all(&data_dir);
    Ok(())
}

/// Main's level with a steady 0.5 on hardware input 1/2: the first sample, and one 100 ms later.
/// The Sound Zero input device must carry the same level at the end, on the same channels.
fn main_level(graph: &mut sz_engine::CompiledGraph) -> (f32, f32) {
    let mic = [0.5_f32; 64];
    let mut first = None;
    let mut last = 0.0;
    let mut send = [0.0_f32; 4];
    for _ in 0..75 {
        let (mut left, mut right) = ([0.0_f32; 64], [0.0_f32; 64]);
        let mut outs: [&mut [f32]; 2] = [&mut left, &mut right];
        graph.process_block_rt(&[0.0; 64], &[0.0; 64], &[(&mic, &mic)], &mut outs);
        first = first.or(left.first().copied());
        last = left.last().copied().unwrap_or(f32::NAN);
        let mut device = [[0.0_f32; 64]; 4];
        let mut channels: Vec<&mut [f32]> = device.iter_mut().map(|c| &mut c[..]).collect();
        graph.render_sends_rt(&mut channels);
        send = device.map(|c| c.last().copied().unwrap_or(f32::NAN));
    }
    assert!((send[0] - last).abs() < 1e-3 && (send[1] - last).abs() < 1e-3);
    assert_eq!(send[2..], [0.0; 2]);
    (first.unwrap_or(f32::NAN), last)
}

#[test]
fn a_disarmed_input_fades_out_and_stays_silent_across_a_rebuild()
-> Result<(), sz_model::DomainError> {
    let mic = sz_model::InputId::new("in-mic")?;
    let mut open = AppState::initial();
    for event in [
        Event::AddHardwareInput {
            id: mic.clone(),
            device: None,
            channels: sz_protocol::ChannelPair::PAIR_1_2,
            name: "Mic".to_owned(),
        },
        Event::SetOutputSource {
            output_id: OutputId::primary(),
            input_id: mic.clone(),
            enabled: true,
        },
    ] {
        open = reduce(&open, event)?.0;
    }
    let (disarmed, effects) = reduce(
        &open,
        Event::SetInputArmed {
            input_id: mic,
            armed: false,
        },
    )?;
    assert!(
        !effects.contains(&Effect::RebuildAudioGraph),
        "disarming must not interrupt the audio"
    );

    let mut pool = PluginPool::with_data_dir(temp_data_dir("input-arm"));
    let rate = SampleRate::HZ_48000;
    let (mut graph, _, routes) = LiveController::compile_graph(&open, &mut pool, rate);
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    assert!(near(main_level(&mut graph).1, 0.5));
    for route in &routes {
        route.apply(&disarmed);
    }
    let (first, last) = main_level(&mut graph);
    assert!(
        first > 0.4 && near(last, 0.0),
        "ramps from {first} to {last}"
    );

    // A preset or device change rebuilds the graph; the disarmed input must not leak a single block.
    let (mut graph, _, _) = LiveController::compile_graph(&disarmed, &mut pool, rate);
    let (first, last) = main_level(&mut graph);
    assert!(near(first, 0.0) && near(last, 0.0));
    Ok(())
}
