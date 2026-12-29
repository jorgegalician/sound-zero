//! Layer 3 end-to-end integration tests across the real `sz-ffi` -> `sz-model` ->
//! `LiveController::compile_graph` -> `PluginPool` -> `CompiledGraph::process_block_rt` stack.

use std::ffi::{CStr, CString};
use sz_coreaudio::controller::LiveController;
use sz_coreaudio::plugin_pool::PluginPool;
use sz_engine::CompiledGraph;
use sz_model::reducer::{Event, reduce};
use sz_model::{
    AppState, ChainOwner, InputId, OutputId, PluginFormat, PluginSlot, PluginSlotStatus,
};
use sz_protocol::{ChannelPair, SampleRate};

#[derive(serde::Deserialize)]
struct CatalogItem {
    id: String,
    name: String,
    vendor: String,
    format: String,
    bundle_path: String,
}

fn run_graph_sine(graph: &mut CompiledGraph, freq_hz: f64, blocks: usize) -> (f32, f32, f32) {
    const N: usize = 64;
    let mut sys_l = [0.0_f32; N];
    let mut sys_r = [0.0_f32; N];
    let mut ch = [[0.0_f32; N]; 6];
    let mut phase = 0.0_f64;
    let inc = 2.0 * core::f64::consts::PI * freq_hz / 48_000.0;
    let mut p_peak = 0.0_f32;
    let mut mid_peak = 0.0_f32;
    let mut s_peak = 0.0_f32;

    for blk in 0..blocks {
        for (l, r) in sys_l.iter_mut().zip(sys_r.iter_mut()) {
            #[allow(clippy::cast_possible_truncation)]
            let s = (0.1 * phase.sin()) as f32;
            *l = s;
            *r = s;
            phase += inc;
        }
        for c in &mut ch {
            c.fill(0.0);
        }
        let [c0, c1, c2, c3, c4, c5] = &mut ch;
        let mut outs: [&mut [f32]; 6] = [c0, c1, c2, c3, c4, c5];
        graph.process_block_rt(&sys_l, &sys_r, &[], &mut outs);

        if blk + 8 >= blocks {
            for ((&a, &b), ((&c, &d), (&e, &f))) in c0
                .iter()
                .zip(c1.iter())
                .zip(c2.iter().zip(c3.iter()).zip(c4.iter().zip(c5.iter())))
            {
                p_peak = p_peak.max(a.abs()).max(b.abs());
                mid_peak = mid_peak.max(c.abs()).max(d.abs());
                s_peak = s_peak.max(e.abs()).max(f.abs());
            }
        }
    }
    (p_peak, mid_peak, s_peak)
}

#[test]
#[allow(clippy::too_many_lines)]
fn ffi_plugin_discovery_compile_dsp_action_bypass_and_secondary_isolation_e2e() -> Result<(), String>
{
    // 1. Exercise the exact C FFI plugin listing endpoint used by SwiftUI's "Add Plug-in" popover.
    let filter = CString::new("lowpass").map_err(|e| e.to_string())?;
    let raw_ptr = unsafe { sz_ffi::sz_app_list_plugins_json(filter.as_ptr()) };
    assert!(!raw_ptr.is_null(), "sz_app_list_plugins_json returned null");
    let json = unsafe { CStr::from_ptr(raw_ptr) }
        .to_string_lossy()
        .into_owned();
    unsafe { sz_ffi::sz_string_free(raw_ptr) };

    let items: Vec<CatalogItem> = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let lpf = items
        .iter()
        .find(|i| i.format == "AudioUnit" && i.vendor == "Apple")
        .ok_or_else(|| "Apple AULowpass must appear in FFI catalog".to_owned())?;

    // 2. Build desired AppState with Primary (1/2) carrying AULowpass + Secondary (5/6) clean.
    let mut state = AppState::initial();
    let sec_id = OutputId::new("secondary").map_err(|e| format!("{e:?}"))?;
    (state, _) = reduce(
        &state,
        Event::AddSecondaryOutput {
            id: sec_id,
            name: "Secondary 5/6".to_owned(),
            channels: ChannelPair::PAIR_5_6,
            sources: vec![InputId::system()],
            mirror_primary: false,
        },
    )
    .map_err(|e| format!("{e:?}"))?;

    if let Some(primary) = state.outputs.first_mut() {
        primary.chain.push(PluginSlot {
            plugin_id: lpf.id.clone(),
            display_name: lpf.name.clone(),
            nickname: None,
            format: PluginFormat::AudioUnit,
            status: PluginSlotStatus::Healthy,
            bundle_path: if lpf.bundle_path.is_empty() {
                None
            } else {
                Some(lpf.bundle_path.clone())
            },
            state_b64: None,
        });
    }

    // 3. Compile through the real LiveController + PluginPool pipeline (isolated temp dir).
    let test_dir = std::env::temp_dir().join(format!("sound-zero-ffi-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&test_dir);
    let mut pool = PluginPool::with_data_dir(test_dir.clone());
    let (mut graph, _, _) = LiveController::compile_graph(&state, &mut pool, SampleRate::HZ_48000);
    assert_eq!(
        pool.last_load_error(),
        None,
        "plugin load must report no errors"
    );
    assert_eq!(
        graph.outputs.first().map(|o| o.chain.len()),
        Some(1),
        "Primary chain must contain the live plug-in"
    );
    assert_eq!(
        graph.outputs.get(1).map(|o| o.chain.len()),
        Some(0),
        "Secondary chain must stay clean pass-through"
    );

    // 4. Modify parameter on the live pooled instance (simulating editor interaction) ->
    //    Primary 1/2 must drop > 24 dB on 4 kHz tone while Secondary 5/6 stays at unity (0.10)
    //    and unused channels 3/4 stay bit-exact silence (0.0) — proving zero summing into 1/2!
    let live = pool
        .get_live(&ChainOwner::Output(OutputId::primary()), 0)
        .ok_or_else(|| "live pooled plugin instance missing".to_owned())?;
    assert!(live.set_au_param(0, 200.0), "set cutoff 200Hz");
    let (p_filtered, mid_ch, s_clean) = run_graph_sine(&mut graph, 4_000.0, 64);
    assert!(
        p_filtered < 0.006,
        "Primary 1/2 must attenuate 4 kHz by > 24 dB via live plugin, got {p_filtered}"
    );
    assert!(
        mid_ch < 1e-6,
        "Unused channels 3/4 must stay silent, got {mid_ch}"
    );
    assert!(
        (s_clean - 0.1).abs() < 0.01,
        "Secondary 5/6 must stay clean unity 0.10, got {s_clean}"
    );

    // 4b. "Mirror main" on 3/4 hears Main after Main's plug-in: the same live lowpass, no
    //     second instance, while 5/6 (fed from System Audio) stays clean.
    let (mirrored, _) = reduce(
        &state,
        Event::AddSecondaryOutput {
            id: OutputId::new("mirror").map_err(|e| format!("{e:?}"))?,
            name: "Mirror 3/4".to_owned(),
            channels: ChannelPair::PAIR_3_4,
            sources: vec![InputId::system()],
            mirror_primary: true,
        },
    )
    .map_err(|e| format!("{e:?}"))?;
    let (mut graph_mirror, _, _) =
        LiveController::compile_graph(&mirrored, &mut pool, SampleRate::HZ_48000);
    let (p_m, mirror_ch, s_m) = run_graph_sine(&mut graph_mirror, 4_000.0, 64);
    assert!(
        p_m < 0.006 && mirror_ch < 0.006,
        "Main and its mirror must both be lowpassed, got {p_m} / {mirror_ch}"
    );
    assert!(
        mirror_ch > 0.0,
        "Mirror must carry Main's signal, not silence"
    );
    assert!((s_m - 0.1).abs() < 0.01, "5/6 must stay clean, got {s_m}");
    drop(graph_mirror);

    // 5. Bypass slot -> recompile (pool keeps live instance!) -> Primary 1/2 returns to exact
    //    unity 0.10 (NOT 0.20, proving Secondary 5/6 NEVER sums into Primary 1/2!).
    if let Some(slot) = state.outputs.first_mut().and_then(|o| o.chain.first_mut()) {
        slot.status = PluginSlotStatus::Bypassed;
    }
    let (mut graph_bypassed, _, _) =
        LiveController::compile_graph(&state, &mut pool, SampleRate::HZ_48000);
    assert!(
        pool.get_live(&ChainOwner::Output(OutputId::primary()), 0)
            .is_some(),
        "live plugin instance must remain retained across bypass swap"
    );
    let (p_unity, _, s_unity) = run_graph_sine(&mut graph_bypassed, 4_000.0, 16);
    assert!(
        (p_unity - 0.1).abs() < 0.005,
        "Bypassed Primary 1/2 must be exact 0.10 (no summing from Secondary 5/6), got {p_unity}"
    );
    assert!(
        (s_unity - 0.1).abs() < 0.005,
        "Secondary 5/6 must remain 0.10, got {s_unity}"
    );

    // 6. Restart simulation: re-enable slot, capture live AU state hex, persist/reload JSON,
    //    drop the old PluginPool completely, and prove the 200 Hz lowpass curve survives restart!
    if let Some(slot) = state.outputs.first_mut().and_then(|o| o.chain.first_mut()) {
        slot.status = PluginSlotStatus::Healthy;
        slot.state_b64 = pool.capture_state_hex(&ChainOwner::Output(OutputId::primary()), 0, slot);
        assert!(
            slot.state_b64.as_ref().is_some_and(|h| !h.is_empty()),
            "must capture non-empty hex state from live plug-in"
        );
    }
    let saved_json = sz_model::storage::serialize_state(&state).map_err(|e| format!("{e:?}"))?;
    drop(pool);
    drop(graph);
    drop(graph_bypassed);

    let reloaded =
        sz_model::storage::deserialize_and_migrate(&saved_json).map_err(|e| format!("{e:?}"))?;
    let mut fresh_pool = PluginPool::with_data_dir(test_dir.clone());
    let (mut fresh_graph, _, _) =
        LiveController::compile_graph(&reloaded, &mut fresh_pool, SampleRate::HZ_48000);
    assert_eq!(fresh_pool.last_load_error(), None);
    let (p_restored, _, s_restored) = run_graph_sine(&mut fresh_graph, 4_000.0, 64);
    assert!(
        p_restored < 0.006,
        "Restored Primary 1/2 MUST keep 200 Hz lowpass state across restart, got {p_restored}"
    );
    assert!(
        (s_restored - 0.1).abs() < 0.01,
        "Restored Secondary 5/6 must stay unity 0.10, got {s_restored}"
    );
    drop(fresh_pool);
    let _ = std::fs::remove_dir_all(&test_dir);
    Ok(())
}
