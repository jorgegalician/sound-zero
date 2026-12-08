//! Stage 1 command-line runner & probe for Sound Zero.
//! Thread: Main thread (delegates RT audio to `sz-coreaudio`).

#![forbid(unsafe_code)]

use std::env;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;
use sz_coreaudio::{
    AudioSession, install_stop_signals, list_devices, probe_driver_attach, stop_requested,
};
use sz_protocol::{BufferFrames, ChannelPair};

fn print_usage() {
    println!("sound-zero-cli — Stage 1 CoreAudio runner & verification tool");
    println!();
    println!("Commands:");
    println!("  devices                                List real macOS audio devices");
    println!("  probe-attach                           Test Mach attach to com.soundzero.driver");
    println!("  run --device <name|uid> [options]      Stream Sound Zero -> hardware device");
    println!();
    println!("Run options:");
    println!("  --buffer <frames>          Requested buffer (16..4096 pow2, default 64)");
    println!(
        "  --primary-left <ch>        Zero-based left channel for primary pair (default 0 => 1/2)"
    );
    println!(
        "  --secondary-left <ch>      Optional zero-based left channel for secondary (e.g. 4 => 5/6)"
    );
    println!(
        "  --claim-system-output      Explicitly switch macOS system output to Sound Zero (I5)"
    );
    println!(
        "  --seconds <n>              Optional auto-stop duration (default: run until Ctrl-C)"
    );
}

fn cmd_devices() -> ExitCode {
    let devices = list_devices();
    if devices.is_empty() {
        println!("No audio devices found.");
        return ExitCode::SUCCESS;
    }
    println!(
        "{:<3} {:<32} {:<6} {:<6} {:<8} UID",
        "DEF", "NAME", "OUT", "IN", "RATE"
    );
    for d in devices {
        let def = if d.is_default_output { "*" } else { " " };
        println!(
            "{:<3} {:<32} {:<6} {:<6} {:<8.0} {}",
            def, d.name, d.output_channels, d.input_channels, d.nominal_sample_rate, d.uid
        );
    }
    ExitCode::SUCCESS
}

fn print_attach_error(err: &sz_coreaudio::CoreAudioError) {
    eprintln!("Attach result: {err:?}");
    if matches!(
        err,
        sz_coreaudio::CoreAudioError::DriverRejected(sz_protocol::AttachStatus::Refused, _)
    ) && let Ok(exe) = env::current_exe()
        && let Ok(home) = env::var("HOME")
        && exe.starts_with(&home)
    {
        eprintln!(
            "Hint: coreaudiod runs as `_coreaudiod` and cannot read binaries inside a 0750 $HOME."
        );
        eprintln!(
            "Run the staged copy instead: /Users/Shared/SoundZero/sound-zero-cli (built by ./tools/sign-dev.sh)."
        );
    }
}

fn cmd_probe_attach() -> ExitCode {
    match probe_driver_attach() {
        Ok(()) => {
            println!("Attach OK: com.soundzero.driver accepted this process and cleanly detached.");
            ExitCode::SUCCESS
        }
        Err(err) => {
            print_attach_error(&err);
            ExitCode::from(1)
        }
    }
}

fn resolve_device_uid(query: &str) -> Option<(String, String)> {
    let devices = list_devices();
    for d in &devices {
        if d.output_channels > 0 && (d.uid == query || d.name == query) {
            return Some((d.uid.clone(), d.name.clone()));
        }
    }
    let needle = query.to_lowercase();
    for d in &devices {
        if d.output_channels > 0 && d.name.to_lowercase().contains(&needle) {
            return Some((d.uid.clone(), d.name.clone()));
        }
    }
    None
}

struct RunConfig {
    device_query: String,
    buffer: BufferFrames,
    primary: ChannelPair,
    secondary: Option<ChannelPair>,
    claim_output: bool,
    seconds: Option<u64>,
}

fn parse_run_args(args: &[String]) -> Result<RunConfig, String> {
    let mut device_query: Option<String> = None;
    let mut buffer = BufferFrames::F64;
    let mut primary = ChannelPair::PAIR_1_2;
    let mut secondary: Option<ChannelPair> = None;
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
                let pair = raw
                    .and_then(|v| ChannelPair::new(v).ok())
                    .ok_or_else(|| "Invalid --secondary-left channel index".to_owned())?;
                secondary = Some(pair);
                i += 2;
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
        "Missing --device <name|uid>. Run `sound-zero-cli devices` first.".to_owned()
    })?;
    Ok(RunConfig {
        device_query: query,
        buffer,
        primary,
        secondary,
        claim_output,
        seconds,
    })
}

fn cmd_run(args: &[String]) -> ExitCode {
    let cfg = match parse_run_args(args) {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };
    let Some((uid, name)) = resolve_device_uid(&cfg.device_query) else {
        eprintln!("Output device not found: {}", cfg.device_query);
        return ExitCode::from(1);
    };

    let mut session = match AudioSession::start(&uid, cfg.buffer, cfg.primary, cfg.secondary) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("Failed to start session on '{name}':");
            print_attach_error(&err);
            return ExitCode::from(1);
        }
    };

    println!(
        "Streaming Sound Zero -> '{}' (primary {}/{}{})",
        name,
        cfg.primary.left() + 1,
        cfg.primary.right() + 1,
        cfg.secondary.map_or_else(String::new, |s| format!(
            ", secondary {}/{}",
            s.left() + 1,
            s.right() + 1
        ))
    );

    if cfg.claim_output {
        if session.claim_system_output() {
            println!("System default output claimed by Sound Zero (will restore on clean exit).");
        } else {
            eprintln!("Warning: could not claim system default output.");
        }
    } else {
        println!("System output NOT claimed (pass --claim-system-output to route all Mac audio).");
    }

    install_stop_signals();
    let mut elapsed: u64 = 0;
    while !stop_requested() {
        thread::sleep(Duration::from_secs(1));
        if stop_requested() {
            break;
        }
        elapsed += 1;
        let t = session.telemetry();
        let min_margin = if t.min_margin_frames == i64::MAX {
            0
        } else {
            t.min_margin_frames
        };
        println!(
            "[{elapsed:4}s] rate={:.0}Hz buf={} safety={} cb={} late={} silent={} margin={} hold={} io={} peak=({:.3},{:.3})",
            t.sample_rate,
            t.buffer_frames,
            t.applied_safety_frames,
            t.callbacks,
            t.late_callbacks,
            t.silent_frames,
            min_margin,
            t.driver_holding,
            t.driver_io_running,
            t.peak_left,
            t.peak_right
        );
        if cfg.seconds.is_some_and(|limit| elapsed >= limit) {
            break;
        }
    }
    println!("Stopping cleanly and restoring output...");
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        print_usage();
        return ExitCode::SUCCESS;
    };
    match cmd {
        "devices" => cmd_devices(),
        "probe-attach" => cmd_probe_attach(),
        "run" => cmd_run(args.get(1..).unwrap_or(&[])),
        _ => {
            print_usage();
            ExitCode::from(2)
        }
    }
}
