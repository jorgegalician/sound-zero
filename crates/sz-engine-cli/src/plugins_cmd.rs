//! Plug-in scanning, out-of-process VST3 inspection, and tone-through-plug-in probing commands.
//! Thread: Main thread.

use std::process::ExitCode;
use sz_engine::meters::linear_to_dbfs;
use sz_host::scanner::{
    find_vst3_scanner_helper, list_au_plugins, list_vst3_bundle_paths, list_vst3_plugins_safe,
    probe_plugin_with_tone, probe_vst3_bundle_out_of_process, validate_vst3_bundle_path,
};
use sz_host::{HostFormat, PluginDescriptor};
use sz_model::{PluginFormat, PluginSlot, PluginSlotStatus};
use sz_protocol::SampleRate;

/// Time each bundle gets to answer when every installed one is listed.
const SCAN_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Discovers AU + VST3 effects matching optional case-insensitive `filter`.
/// VST3 bundles are validated and scanned out-of-process via the unprivileged `sz-vst3-scanner`
/// helper binary (never in-process under HAL-authorized `com.soundzero.cli`, Invariant I7 & I8).
pub(crate) fn discover_plugins(
    filter: Option<&str>,
    format: Option<HostFormat>,
) -> Vec<PluginDescriptor> {
    let needle = filter.map(str::to_lowercase);
    let matches_name = |name: &str, vendor: &str, path: &str| -> bool {
        let Some(ref q) = needle else {
            return true;
        };
        name.to_lowercase().contains(q)
            || vendor.to_lowercase().contains(q)
            || path.to_lowercase().contains(q)
    };

    let mut found = Vec::new();
    if format.is_none() || format == Some(HostFormat::AudioUnit) {
        for d in list_au_plugins() {
            if matches_name(&d.name, &d.vendor, &d.bundle_path) {
                found.push(d);
            }
        }
    }

    if format.is_none() || format == Some(HostFormat::Vst3) {
        if let Some(helper) = find_vst3_scanner_helper() {
            for bundle in list_vst3_bundle_paths() {
                let path_str = bundle.to_string_lossy();
                if let Some(ref q) = needle
                    && !path_str.to_lowercase().contains(q)
                {
                    continue;
                }
                let Ok(canonical) = validate_vst3_bundle_path(&bundle) else {
                    continue;
                };
                match probe_vst3_bundle_out_of_process(&helper, &canonical, SCAN_LIMIT) {
                    Ok(descs) => {
                        for d in descs {
                            if matches_name(&d.name, &d.vendor, &d.bundle_path) {
                                found.push(d);
                            }
                        }
                    }
                    Err(err) => {
                        eprintln!("  [safe-mode] {err}");
                    }
                }
            }
        } else {
            eprintln!(
                "  [safe-mode] sz-vst3-scanner helper not found; using metadata-only VST3 listing"
            );
            for d in list_vst3_plugins_safe() {
                if matches_name(&d.name, &d.vendor, &d.bundle_path) {
                    found.push(d);
                }
            }
        }
    }
    found
}

pub(crate) fn cmd_scan_plugins(args: &[String]) -> ExitCode {
    let mut filter: Option<String> = None;
    let mut format: Option<HostFormat> = None;
    let mut i = 0;
    while i < args.len() {
        match args.get(i).map(String::as_str) {
            Some("--filter") => {
                filter = args.get(i + 1).cloned();
                i += 2;
            }
            Some("--format") => {
                format = match args.get(i + 1).map(String::as_str) {
                    Some("au") => Some(HostFormat::AudioUnit),
                    Some("vst3") => Some(HostFormat::Vst3),
                    _ => {
                        eprintln!("Invalid --format (use 'au' or 'vst3')");
                        return ExitCode::from(2);
                    }
                };
                i += 2;
            }
            _ => i += 1,
        }
    }

    let plugins = discover_plugins(filter.as_deref(), format);
    println!("{:<6} {:<24} {:<28} ID", "FMT", "VENDOR", "NAME");
    for p in &plugins {
        let fmt = match p.format {
            HostFormat::AudioUnit => "AU",
            HostFormat::Vst3 => "VST3",
        };
        println!("{:<6} {:<24} {:<28} {}", fmt, p.vendor, p.name, p.id);
    }
    println!("Total: {} plug-in(s)", plugins.len());
    ExitCode::SUCCESS
}

pub(crate) fn cmd_probe_plugin(args: &[String]) -> ExitCode {
    let mut query: Option<String> = None;
    let mut format: Option<HostFormat> = None;
    let mut i = 0;
    while i < args.len() {
        match args.get(i).map(String::as_str) {
            Some("--name") => {
                query = args.get(i + 1).cloned();
                i += 2;
            }
            Some("--format") => {
                format = match args.get(i + 1).map(String::as_str) {
                    Some("au") => Some(HostFormat::AudioUnit),
                    Some("vst3") => Some(HostFormat::Vst3),
                    _ => {
                        eprintln!("Invalid --format (use 'au' or 'vst3')");
                        return ExitCode::from(2);
                    }
                };
                i += 2;
            }
            _ => i += 1,
        }
    }
    let Some(q) = query else {
        eprintln!("Usage: sz-engine-cli probe-plugin --name <query> [--format au|vst3]");
        return ExitCode::from(2);
    };

    let matches = discover_plugins(Some(&q), format);
    if matches.is_empty() {
        eprintln!("No plug-in found matching '{q}'");
        return ExitCode::from(1);
    }

    let mut all_ok = true;
    for desc in &matches {
        let fmt = match desc.format {
            HostFormat::AudioUnit => "AU",
            HostFormat::Vst3 => "VST3",
        };
        match probe_plugin_with_tone(desc, SampleRate::HZ_48000, 64) {
            Ok(rep) => {
                let lat_ms = f64::from(rep.latency_frames) * 1000.0 / 48_000.0;
                println!(
                    "[OK] {:<4} {} ({}) | latency={} smp ({:.2} ms) | out_peak={:.1} dBFS | state={} B (roundtrip={})",
                    fmt,
                    rep.descriptor.name,
                    rep.descriptor.vendor,
                    rep.latency_frames,
                    lat_ms,
                    linear_to_dbfs(rep.output_peak),
                    rep.state_bytes_len,
                    rep.state_roundtrip_ok
                );
            }
            Err(err) => {
                eprintln!("[FAIL] {:<4} {}: {err:?}", fmt, desc.name);
                all_ok = false;
            }
        }
    }
    if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

pub(crate) fn resolve_slot_by_query(spec: &str) -> Result<PluginSlot, String> {
    let (format, query) = if let Some(q) = spec.strip_prefix("au:") {
        (Some(HostFormat::AudioUnit), q)
    } else if let Some(q) = spec.strip_prefix("vst3:") {
        (Some(HostFormat::Vst3), q)
    } else {
        (None, spec)
    };
    let matches = discover_plugins(Some(query), format);
    let chosen = matches
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case(query))
        .or_else(|| matches.first())
        .ok_or_else(|| format!("Plug-in not found: '{spec}'"))?;

    Ok(PluginSlot {
        plugin_id: chosen.id.clone(),
        display_name: chosen.name.clone(),
        format: match chosen.format {
            HostFormat::AudioUnit => PluginFormat::AudioUnit,
            HostFormat::Vst3 => PluginFormat::Vst3,
        },
        status: PluginSlotStatus::Healthy,
        bundle_path: if chosen.bundle_path.is_empty() {
            None
        } else {
            Some(chosen.bundle_path.clone())
        },
        state_b64: None,
    })
}
