use crate::controller::LiveController;
use crate::plugin_pool::PluginPool;
use std::sync::Arc;
use sz_engine::AudioProcessor;
use sz_host::scanner::list_au_plugins;
use sz_model::{AppState, OutputId, PluginFormat, PluginSlot, PluginSlotStatus};
use sz_protocol::SampleRate;

fn find_apple_lowpass_slot(state_b64: Option<String>) -> Option<PluginSlot> {
    let desc = list_au_plugins()
        .into_iter()
        .find(|p| p.vendor == "Apple" && p.name.to_lowercase().contains("lowpass"))?;
    Some(PluginSlot {
        plugin_id: desc.id,
        display_name: desc.name,
        format: PluginFormat::AudioUnit,
        status: PluginSlotStatus::Healthy,
        bundle_path: None,
        state_b64,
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

#[test]
fn preset_recall_applies_saved_state_to_reused_live_plugin() {
    let Some(initial_slot) = find_apple_lowpass_slot(None) else {
        return;
    };
    let primary = OutputId::primary();
    let mut pool = PluginPool::default();

    let mut chain = pool.build_chain(
        &primary,
        std::slice::from_ref(&initial_slot),
        &[],
        SampleRate::HZ_48000,
    );
    assert_eq!(chain.len(), 1);
    let Some(live_arc) = pool.get_live(&primary, 0) else {
        return;
    };

    // Capture two distinct preset states: 20 kHz (open) vs 200 Hz (attenuates 4 kHz).
    assert!(live_arc.set_au_param(0, 20_000.0));
    let Some(open_hex) = pool.capture_and_sync_state_hex(&primary, 0) else {
        return;
    };
    let open_peak = measure_chain_peak(&mut chain, 4_000.0, 32);
    assert!(
        open_peak > 0.08,
        "expected open peak > 0.08, got {open_peak}"
    );

    assert!(live_arc.set_au_param(0, 200.0));
    let Some(filtered_hex) = pool.capture_and_sync_state_hex(&primary, 0) else {
        return;
    };
    assert_ne!(open_hex, filtered_hex);

    // Recall 20 kHz preset on the already-loaded slot: must reuse the same live Arc AND apply 20 kHz.
    let mut open_slot = initial_slot.clone();
    open_slot.state_b64 = Some(open_hex);
    let mut chain_open = pool.build_chain(&primary, &[open_slot], &[], SampleRate::HZ_48000);
    let Some(reused_arc) = pool.get_live(&primary, 0) else {
        return;
    };
    assert!(
        Arc::ptr_eq(&live_arc, &reused_arc),
        "preset recall must reuse live plugin instance so open editors stay alive"
    );
    let recalled_open = measure_chain_peak(&mut chain_open, 4_000.0, 48);
    assert!(
        recalled_open > 0.08,
        "recalled 20 kHz preset must pass 4 kHz tone, got {recalled_open}"
    );

    // Now recall 200 Hz preset on the same reused slot: 4 kHz tone must drop sharply.
    let mut filtered_slot = initial_slot;
    filtered_slot.state_b64 = Some(filtered_hex);
    let mut chain_cut = pool.build_chain(&primary, &[filtered_slot], &[], SampleRate::HZ_48000);
    let Some(reused_arc_2) = pool.get_live(&primary, 0) else {
        return;
    };
    assert!(Arc::ptr_eq(&live_arc, &reused_arc_2));
    let recalled_cut = measure_chain_peak(&mut chain_cut, 4_000.0, 64);
    assert!(
        recalled_cut < recalled_open * 0.05,
        "recalled 200 Hz preset must attenuate 4 kHz (open={recalled_open}, cut={recalled_cut})"
    );
}

#[test]
fn sleep_preserves_unsaved_live_plugin_edits_across_pool_reload() {
    let Some(slot) = find_apple_lowpass_slot(None) else {
        return;
    };
    let mut state = AppState::initial();
    if let Some(primary_out) = state.outputs.first_mut() {
        primary_out.chain.push(slot);
    }
    let mut ctrl = LiveController::new(state, false);
    let primary = OutputId::primary();

    // Load the plugin into the controller's live pool, then simulate an unsaved live edit (200 Hz).
    let _ = LiveController::compile_graph(&ctrl.state, &mut ctrl.plugins, SampleRate::HZ_48000);
    let Some(live) = ctrl.plugins.get_live(&primary, 0) else {
        return;
    };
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
}
