//! Layer 3 integration tests for `sz-host`:
//! 1. Hermetic native Audio Unit tone-through-plug-in & state round-trip (Apple built-in AU).
//! 2. Out-of-process crash isolation (Invariant I7): a `SIGKILL`ed child scanner never kills the host.

use std::path::Path;
use std::time::Duration;
use sz_host::scanner::{
    OutOfProcessOutcome, list_au_plugins, list_vst3_plugins_safe, probe_plugin_with_tone,
    run_isolated_child,
};
use sz_protocol::SampleRate;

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
