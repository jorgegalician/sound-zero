//! `run` subcommand: parses routing flags, builds `AppState`, and runs `LiveController`.
//! Thread: Main thread.

use crate::plugins_cmd::resolve_slot_by_query;
use crate::print_attach_error;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;
use sz_coreaudio::controller::LiveController;
use sz_coreaudio::{install_stop_signals, list_devices, stop_requested};
use sz_model::reducer::{Event, reduce};
use sz_model::{AppState, DeviceUid, InputId, OutputId};
use sz_protocol::{BufferFrames, ChannelPair};

fn resolve_device_uid(query: &str) -> Option<(String, String, Option<String>)> {
    let devices = list_devices();
    let fallback = devices
        .iter()
        .find(|d| d.output_channels >= 2 && d.is_built_in)
        .map(|d| d.uid.clone());

    for d in &devices {
        if d.output_channels >= 2 && (d.uid == query || d.name == query) {
            return Some((d.uid.clone(), d.name.clone(), fallback));
        }
    }
    let needle = query.to_lowercase();
    for d in &devices {
        if d.output_channels >= 2 && d.name.to_lowercase().contains(&needle) {
            return Some((d.uid.clone(), d.name.clone(), fallback));
        }
    }
    None
}

struct RunConfig {
    device_query: String,
    buffer: BufferFrames,
    primary: ChannelPair,
    secondary: Option<ChannelPair>,
    hw_input: Option<ChannelPair>,
    plugins: Vec<String>,
    bypass: bool,
    claim_output: bool,
    seconds: Option<u64>,
}

fn parse_run_args(args: &[String]) -> Result<RunConfig, String> {
    let mut device_query: Option<String> = None;
    let mut buffer = BufferFrames::F64;
    let mut primary = ChannelPair::PAIR_1_2;
    let mut secondary: Option<ChannelPair> = None;
    let mut hw_input: Option<ChannelPair> = None;
    let mut plugins = Vec::new();
    let mut bypass = false;
    let mut claim_output = false;
    let mut seconds: Option<u64> = None;

    let mut i = 0;
    while i < args.len() {
        let flag = args.get(i).map_or("", String::as_str);
        match flag {
            "--device" => {
                device_query = args.get(i + 1).cloned();
                i += 2;
            }
            "--buffer" => {
                let raw = args.get(i + 1).and_then(|s| s.parse::<u32>().ok());
                buffer = raw.and_then(|v| BufferFrames::new(v).ok()).ok_or_else(|| {
                    "Invalid --buffer (must be power of two in 16..=4096)".to_owned()
                })?;
                i += 2;
            }
            "--primary-left" => {
                let raw = args.get(i + 1).and_then(|s| s.parse::<u16>().ok());
                primary = raw
                    .and_then(|v| ChannelPair::new(v).ok())
                    .ok_or_else(|| "Invalid --primary-left channel index".to_owned())?;
                i += 2;
            }
            "--secondary-left" => {
                let raw = args.get(i + 1).and_then(|s| s.parse::<u16>().ok());
                secondary = Some(
                    raw.and_then(|v| ChannelPair::new(v).ok())
                        .ok_or_else(|| "Invalid --secondary-left channel index".to_owned())?,
                );
                i += 2;
            }
            "--hw-input-left" => {
                let raw = args.get(i + 1).and_then(|s| s.parse::<u16>().ok());
                hw_input = Some(
                    raw.and_then(|v| ChannelPair::new(v).ok())
                        .ok_or_else(|| "Invalid --hw-input-left channel index".to_owned())?,
                );
                i += 2;
            }
            "--plugin" => {
                if let Some(p) = args.get(i + 1) {
                    plugins.push(p.clone());
                }
                i += 2;
            }
            "--bypass" => {
                bypass = true;
                i += 1;
            }
            "--claim-system-output" => {
                claim_output = true;
                i += 1;
            }
            "--seconds" => {
                seconds = args.get(i + 1).and_then(|s| s.parse::<u64>().ok());
                i += 2;
            }
            other => return Err(format!("Unknown option: {other}")),
        }
    }

    if let Some(sec) = secondary
        && sec.overlaps(primary)
    {
        return Err("Secondary channel pair overlaps primary channel pair".to_owned());
    }
    let query = device_query.ok_or_else(|| {
        "Missing --device <name|uid>. Run `sz-engine-cli devices` first.".to_owned()
    })?;
    Ok(RunConfig {
        device_query: query,
        buffer,
        primary,
        secondary,
        hw_input,
        plugins,
        bypass,
        claim_output,
        seconds,
    })
}

fn build_desired_state(
    cfg: &RunConfig,
    uid: &str,
    fallback_uid: Option<&str>,
) -> Result<AppState, String> {
    let mut state = AppState::initial();
    if let Some(primary_out) = state.outputs.first_mut() {
        primary_out.channels = cfg.primary;
        for p in &cfg.plugins {
            primary_out.chain.push(resolve_slot_by_query(p)?);
        }
    }
    let first_uid = DeviceUid::new(fallback_uid.unwrap_or(uid)).map_err(|e| format!("{e:?}"))?;
    (state, _) = reduce(
        &state,
        Event::GrantSystemAudioConsent {
            device_uid: first_uid,
        },
    )
    .map_err(|e| format!("{e:?}"))?;
    let target_uid = DeviceUid::new(uid).map_err(|e| format!("{e:?}"))?;
    (state, _) = reduce(
        &state,
        Event::SelectDevice {
            device_uid: target_uid,
        },
    )
    .map_err(|e| format!("{e:?}"))?;
    (state, _) =
        reduce(&state, Event::SetBufferFrames(cfg.buffer)).map_err(|e| format!("{e:?}"))?;
    (state, _) =
        reduce(&state, Event::SetGlobalBypass(cfg.bypass)).map_err(|e| format!("{e:?}"))?;

    if let Some(hw_pair) = cfg.hw_input {
        let hw_id = InputId::new("hw-in-1").map_err(|e| format!("{e:?}"))?;
        (state, _) = reduce(
            &state,
            Event::AddHardwareInput {
                id: hw_id.clone(),
                name: "Hardware Input".to_owned(),
                device: None,
                channels: hw_pair,
            },
        )
        .map_err(|e| format!("{e:?}"))?;
        if let Some(primary_out) = state.outputs.first_mut() {
            primary_out.sources.push(hw_id);
        }
    }
    if let Some(sec_pair) = cfg.secondary {
        let sec_id = OutputId::new("secondary").map_err(|e| format!("{e:?}"))?;
        (state, _) = reduce(
            &state,
            Event::AddSecondaryOutput {
                id: sec_id,
                name: "Secondary".to_owned(),
                channels: sec_pair,
                sources: vec![InputId::system()],
                mirror_primary: false,
            },
        )
        .map_err(|e| format!("{e:?}"))?;
    }
    Ok(state)
}

pub(crate) fn cmd_run(args: &[String]) -> ExitCode {
    let cfg = match parse_run_args(args) {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };
    let Some((uid, name, fallback_uid)) = resolve_device_uid(&cfg.device_query) else {
        eprintln!("Output device not found: {}", cfg.device_query);
        return ExitCode::from(1);
    };
    let state = match build_desired_state(&cfg, &uid, fallback_uid.as_deref()) {
        Ok(s) => s,
        Err(msg) => {
            eprintln!("Invalid routing configuration: {msg}");
            return ExitCode::from(2);
        }
    };

    let chain_names: Vec<String> = state
        .outputs
        .first()
        .map(|o| {
            o.chain
                .iter()
                .map(|s| format!("{}({:?})", s.display_name, s.format))
                .collect()
        })
        .unwrap_or_default();

    let mut ctrl = LiveController::new(state, cfg.claim_output);
    if let Err(err) = ctrl.reconcile_now() {
        eprintln!("Failed to start session on '{name}':");
        print_attach_error(&err);
        return ExitCode::from(1);
    }

    println!(
        "Streaming Sound Zero -> '{}' (primary {}/{}, chain=[{}])",
        name,
        cfg.primary.left() + 1,
        cfg.primary.right() + 1,
        chain_names.join(" -> "),
    );

    install_stop_signals();
    let mut ticks: u64 = 0;
    while !stop_requested() {
        thread::sleep(Duration::from_millis(250));
        if stop_requested() {
            break;
        }
        ticks += 1;
        ctrl.request_loudness();
        let snap = ctrl.tick();
        for ev in &snap.recovery_events {
            println!("  [event] {ev}");
        }
        if ticks.is_multiple_of(4) {
            let secs = ticks / 4;
            let t = snap.telemetry;
            let margin = if t.min_margin_frames == i64::MAX {
                0
            } else {
                t.min_margin_frames
            };
            let meter_str: String = snap
                .meters
                .iter()
                .map(|m| {
                    let lufs = m
                        .reading
                        .lufs_short
                        .map_or_else(|| "-".to_owned(), |l| format!("{l:.1}"));
                    format!("{}={:.1}dB({lufs}LUFS)", m.node_id, m.reading.peak_dbfs)
                })
                .collect::<Vec<_>>()
                .join(" ");
            println!(
                "[{secs:4}s] rate={:.0}Hz buf={} safety={} cb={} late={} margin={} hold={} {meter_str}",
                t.sample_rate,
                t.buffer_frames,
                t.applied_safety_frames,
                t.callbacks,
                t.late_callbacks,
                margin,
                t.driver_holding
            );
            if cfg.seconds.is_some_and(|limit| secs >= limit) {
                break;
            }
        }
    }
    println!("Stopping cleanly and restoring output...");
    ExitCode::SUCCESS
}
