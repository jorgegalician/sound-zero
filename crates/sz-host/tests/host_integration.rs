//! Real plug-ins through the real host, plus out-of-process crash isolation (Invariant I7).

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use sz_engine::AudioProcessor;
use sz_host::scanner::{
    OutOfProcessOutcome, list_au_plugins, list_vst3_plugins_safe, probe_plugin_with_tone,
    run_isolated_child, scan_vst3_bundle_in_process,
};
use sz_host::{HostedPlugin, PluginDescriptor};
use sz_protocol::SampleRate;

/// Held by every test that loads a real VST3. The app opens plug-ins from one thread, but the test
/// runner uses many, and `EQuilibrium` corrupts its heap when two threads open it at once.
fn one_vst3_at_a_time() -> MutexGuard<'static, ()> {
    static LOADING: Mutex<()> = Mutex::new(());
    LOADING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One of Apple's Audio Units; every macOS installation has them.
fn apple_au(name: &str) -> Result<PluginDescriptor, String> {
    list_au_plugins()
        .into_iter()
        .find(|p| p.vendor == "Apple" && p.name.to_lowercase().contains(name))
        .ok_or_else(|| format!("no Apple Audio Unit named {name}"))
}

/// The VST3 equalizers these tests know how to drive, if this machine has them. The fake plug-in
/// in `crates/sz-host/tests/fake_vst3` covers the same host code everywhere.
fn installed_vst3_equalizers() -> Result<Vec<PluginDescriptor>, String> {
    let mut found = Vec::new();
    for name in ["FabFilter Pro-Q 4", "FabFilter Pro-Q 3", "EQuilibrium"] {
        let path = format!("/Library/Audio/Plug-Ins/VST3/{name}.vst3");
        if !Path::new(&path).exists() {
            eprintln!("skipped: {name} is not installed");
            continue;
        }
        let desc = scan_vst3_bundle_in_process(Path::new(&path))
            .into_iter()
            .next();
        found.push(desc.ok_or_else(|| format!("{name}: no effect in the bundle"))?);
    }
    Ok(found)
}

fn open(desc: &PluginDescriptor) -> Result<HostedPlugin, String> {
    HostedPlugin::open(desc, SampleRate::HZ_48000, 4096)
        .map_err(|e| format!("{}: {e:?}", desc.name))
}

fn output_gain_param(plugin: &HostedPlugin) -> Result<u32, String> {
    let params = plugin.vst3_params();
    params
        .iter()
        .find(|(_, title)| {
            let title = title.to_lowercase();
            ["output level", "output gain", "output", "gain", "trim"].contains(&title.as_str())
        })
        .map(|(id, _)| *id)
        .ok_or_else(|| format!("no output gain in {params:?}"))
}

/// Peak of a 440 Hz tone at 0.1 once the plug-in's latency has passed.
fn settled_tone_peak(plugin: &mut HostedPlugin) -> f32 {
    let blocks = (plugin.latency_frames() as usize).div_ceil(64) + 200;
    measure_sine_peak(plugin, 440.0, blocks)
}

#[test]
fn native_au_host_processes_440hz_tone_and_roundtrips_state() -> Result<(), String> {
    let desc = apple_au("peaklimiter")?;
    let report =
        probe_plugin_with_tone(&desc, SampleRate::HZ_48000, 64).map_err(|e| format!("{e:?}"))?;
    assert!(report.output_peak > 0.0005 && report.output_peak.is_finite());
    assert!(report.state_bytes_len > 0);
    assert!(report.state_roundtrip_ok);
    Ok(())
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
fn every_listed_vst3_has_an_id_and_a_path() {
    for item in list_vst3_plugins_safe() {
        assert!(
            !item.id.is_empty() && !item.bundle_path.is_empty(),
            "{item:?}"
        );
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
fn an_au_parameter_change_is_audible() -> Result<(), String> {
    const CUTOFF_HZ: u32 = 0;
    let mut plugin = open(&apple_au("lowpass")?)?;

    assert!(plugin.set_au_param(CUTOFF_HZ, 20_000.0));
    let open_peak = measure_sine_peak(&mut plugin, 4_000.0, 32);
    assert!(
        open_peak > 0.08,
        "4 kHz passes a 20 kHz cutoff: {open_peak}"
    );

    assert!(plugin.set_au_param(CUTOFF_HZ, 200.0));
    let filtered = measure_sine_peak(&mut plugin, 4_000.0, 64);
    assert!(filtered < open_peak * 0.05, "{open_peak} -> {filtered}");
    Ok(())
}

#[test]
fn a_vst3_edit_is_audible_on_real_plugins() -> Result<(), String> {
    let _turn = one_vst3_at_a_time();
    for desc in installed_vst3_equalizers()? {
        let mut plugin = open(&desc)?;
        let before = settled_tone_peak(&mut plugin);
        assert!(before > 0.05, "{}: {before}", desc.name);

        let gain = output_gain_param(&plugin)?;
        assert!(plugin.vst3_perform_edit(gain, 0.0), "{}", desc.name);
        let after = settled_tone_peak(&mut plugin);
        assert!(after < before * 0.25, "{}: {before} -> {after}", desc.name);
    }
    Ok(())
}

#[test]
fn vst3_edit_made_while_bypassed_survives_a_reload_on_real_plugins() -> Result<(), String> {
    let _turn = one_vst3_at_a_time();
    for desc in installed_vst3_equalizers()? {
        let plugin = open(&desc)?;
        // No audio block runs after the edit, exactly like a bypassed slot.
        assert!(plugin.vst3_perform_edit(output_gain_param(&plugin)?, 0.0));
        let saved = plugin
            .get_state_bytes()
            .ok_or_else(|| format!("{}: no state", desc.name))?;
        drop(plugin);

        let mut plugin = open(&desc)?;
        assert!(plugin.set_state_bytes(&saved), "{}: load", desc.name);
        let peak = settled_tone_peak(&mut plugin);
        assert!(
            peak < 0.025,
            "{}: the edit was lost, peak {peak}",
            desc.name
        );
    }
    Ok(())
}
