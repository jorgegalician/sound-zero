//! Layer 3 integration tests for `sz-host`:
//! 1. Hermetic native Audio Unit tone-through-plug-in & state round-trip (Apple built-in AU).
//! 2. Out-of-process crash isolation (Invariant I7): a `SIGKILL`ed child scanner never kills the host.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use sz_engine::AudioProcessor;
use sz_host::HostedPlugin;
use sz_host::scanner::{
    OutOfProcessOutcome, list_au_plugins, list_vst3_plugins_safe, probe_plugin_with_tone,
    run_isolated_child, scan_vst3_bundle_in_process,
};
use sz_protocol::SampleRate;

/// Held by every test that loads a real VST3. The app opens plug-ins from one thread, but the test
/// runner uses many, and `EQuilibrium` corrupts its heap when two threads open it at once.
fn one_vst3_at_a_time() -> MutexGuard<'static, ()> {
    static LOADING: Mutex<()> = Mutex::new(());
    LOADING.lock().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn native_au_host_processes_440hz_tone_and_roundtrips_state() {
    let plugins = list_au_plugins();
    assert!(
        !plugins.is_empty(),
        "macOS must provide built-in Apple Audio Units"
    );

    // Pick Apple's built-in AUPeakLimiter or AUDynamicsProcessor or AUNBandEQ (always on macOS).
    let target = plugins
        .iter()
        .find(|p| {
            p.vendor == "Apple"
                && (p.name.contains("PeakLimiter")
                    || p.name.contains("Bandpass")
                    || p.name.contains("Delay"))
        })
        .or_else(|| plugins.iter().find(|p| p.vendor == "Apple"));
    assert!(
        target.is_some(),
        "expected at least one Apple built-in AU effect"
    );

    if let Some(desc) = target {
        let rep = probe_plugin_with_tone(desc, SampleRate::HZ_48000, 64);
        assert!(rep.is_ok(), "failed probing {}: {rep:?}", desc.name);
        if let Ok(r) = rep {
            assert!(
                r.output_peak > 0.0005 && r.output_peak.is_finite(),
                "expected non-zero finite tone output from {}, got {}",
                desc.name,
                r.output_peak
            );
            assert!(
                r.state_bytes_len > 0,
                "expected non-empty AU ClassInfo state"
            );
            assert!(
                r.state_roundtrip_ok,
                "expected AU state round-trip to succeed"
            );
        }
    }
}

#[test]
fn out_of_process_scanner_isolates_crashing_child_i7() {
    let outcome = run_isolated_child(
        Path::new("/bin/sh"),
        &["-c", "kill -9 $$"],
        Duration::from_secs(5),
    );
    assert!(
        matches!(
            outcome,
            OutOfProcessOutcome::CrashedOrFailed {
                exit_code: None,
                ..
            }
        ),
        "expected isolated crash outcome, got {outcome:?}"
    );
}

#[test]
fn safe_vst3_discovery_never_dlopens_or_crashes_i7() {
    // Must complete cleanly even when third-party VST3 bundles with throwing C++ initializers
    // are installed on the machine (zero dlopen during browse/list).
    let list = list_vst3_plugins_safe();
    for item in &list {
        assert_ne!(item.id, "");
        assert_ne!(item.bundle_path, "");
    }
}

fn measure_sine_peak(plugin: &mut HostedPlugin, freq_hz: f64, blocks: usize) -> f32 {
    const N: usize = 64;
    let mut left = [0.0_f32; N];
    let mut right = [0.0_f32; N];
    let mut phase = 0.0_f64;
    let inc = 2.0 * core::f64::consts::PI * freq_hz / 48_000.0;
    let mut steady_peak = 0.0_f32;
    for blk in 0..blocks {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            #[allow(clippy::cast_possible_truncation)]
            let s = (0.1 * phase.sin()) as f32;
            *l = s;
            *r = s;
            phase += inc;
        }
        plugin.process_rt(&mut left, &mut right);
        if blk + 8 >= blocks {
            for (&l, &r) in left.iter().zip(right.iter()) {
                steady_peak = steady_peak.max(l.abs()).max(r.abs());
            }
        }
    }
    steady_peak
}

#[test]
fn au_plugin_parameter_change_actually_modifies_audio_e2e() {
    // Hermetic macOS built-in Apple AULowpass (param 0 = Cutoff Frequency in Hz).
    let plugins = list_au_plugins();
    let lpf = plugins
        .iter()
        .find(|p| p.vendor == "Apple" && p.name.to_lowercase().contains("lowpass"));
    assert!(lpf.is_some(), "expected Apple AULowpass built-in AU");
    let Some(desc) = lpf else { return };

    let opened = HostedPlugin::open(desc, SampleRate::HZ_48000, 4096);
    assert!(opened.is_ok(), "failed to open AULowpass: {opened:?}");
    let Ok(mut plugin) = opened else { return };

    assert!(plugin.set_au_param(0, 20_000.0), "set cutoff 20kHz");
    let open_peak = measure_sine_peak(&mut plugin, 4_000.0, 32);
    assert!(
        open_peak > 0.08,
        "4 kHz tone should pass near unity at 20 kHz cutoff, got {open_peak}"
    );

    assert!(plugin.set_au_param(0, 200.0), "set cutoff 200Hz");
    let filtered_peak = measure_sine_peak(&mut plugin, 4_000.0, 64);
    assert!(
        filtered_peak < open_peak * 0.05,
        "4 kHz tone MUST drop > 26 dB when AULowpass cutoff=200Hz (open={open_peak}, filtered={filtered_peak})"
    );
}

#[test]
fn vst3_perform_edit_actually_modifies_audio_e2e() {
    let _turn = one_vst3_at_a_time();
    // Verifies IEditController + IComponentHandler::performEdit -> IParameterChanges ->
    // IAudioProcessor::process actually modifies audio on real installed VST3 plugins.
    let candidates = [
        "/Library/Audio/Plug-Ins/VST3/FabFilter Pro-Q 4.vst3",
        "/Library/Audio/Plug-Ins/VST3/FabFilter Pro-Q 3.vst3",
        "/Library/Audio/Plug-Ins/VST3/EQuilibrium.vst3",
    ];
    for path_str in candidates {
        let path = Path::new(path_str);
        if !path.exists() {
            continue;
        }
        let descs = scan_vst3_bundle_in_process(path);
        let Some(desc) = descs.first() else {
            continue;
        };
        let opened = HostedPlugin::open(desc, SampleRate::HZ_48000, 4096);
        assert!(opened.is_ok(), "failed opening {}: {opened:?}", desc.name);
        let Ok(mut plugin) = opened else { continue };

        let params = plugin.vst3_params();
        assert!(
            !params.is_empty(),
            "{}: VST3 IEditController must expose parameters",
            desc.name
        );

        let blocks = (plugin.latency_frames() as usize).div_ceil(64) + 200;
        let baseline = measure_sine_peak(&mut plugin, 440.0, blocks);
        assert!(
            baseline > 0.05,
            "{}: expected baseline tone near 0.1, got {baseline}",
            desc.name
        );

        // Find an output gain / level parameter and attenuate it via the exact UI performEdit path.
        let gain_param = params.iter().find(|(_, title)| {
            let t = title.to_lowercase();
            t == "output level" || t == "output gain" || t == "output" || t == "gain" || t == "trim"
        });
        assert!(
            gain_param.is_some(),
            "{}: could not find output gain param in {:?}",
            desc.name,
            params.iter().take(20).collect::<Vec<_>>()
        );
        if let Some((pid, title)) = gain_param {
            assert!(
                plugin.vst3_perform_edit(*pid, 0.0),
                "{}: performEdit({title}) failed",
                desc.name
            );
            let attenuated = measure_sine_peak(&mut plugin, 440.0, blocks);
            assert!(
                attenuated < baseline * 0.25,
                "{}: VST3 performEdit({title}=0.0) did NOT affect audio! (baseline={baseline}, after={attenuated})",
                desc.name
            );
        }
    }
}

#[test]
fn vst3_edit_made_while_bypassed_survives_a_reload_on_real_plugins() {
    let _turn = one_vst3_at_a_time();
    for path_str in [
        "/Library/Audio/Plug-Ins/VST3/FabFilter Pro-Q 4.vst3",
        "/Library/Audio/Plug-Ins/VST3/FabFilter Pro-Q 3.vst3",
        "/Library/Audio/Plug-Ins/VST3/EQuilibrium.vst3",
    ] {
        let path = Path::new(path_str);
        if !path.exists() {
            continue;
        }
        let descs = scan_vst3_bundle_in_process(path);
        let Some(desc) = descs.first() else { continue };
        let Ok(plugin) = HostedPlugin::open(desc, SampleRate::HZ_48000, 4096) else {
            continue;
        };
        let gain = plugin.vst3_params().into_iter().find(|(_, title)| {
            let t = title.to_lowercase();
            t == "output level" || t == "output gain" || t == "output" || t == "gain" || t == "trim"
        });
        let Some((id, title)) = gain else { continue };
        // No audio block runs after the edit, exactly like a bypassed slot.
        assert!(plugin.vst3_perform_edit(id, 0.0));
        let saved = plugin.get_state_bytes();
        drop(plugin);
        let Some(saved) = saved else { continue };

        let reopened = HostedPlugin::open(desc, SampleRate::HZ_48000, 4096);
        let Ok(mut plugin) = reopened else { continue };
        assert!(plugin.set_state_bytes(&saved), "{}: load", desc.name);
        let blocks = (plugin.latency_frames() as usize).div_ceil(64) + 200;
        let peak = measure_sine_peak(&mut plugin, 440.0, blocks);
        assert!(
            peak < 0.025,
            "{}: {title}=0 was lost, peak {peak}",
            desc.name
        );
    }
}
