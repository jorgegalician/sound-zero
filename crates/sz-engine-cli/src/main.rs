//! Stage 3 command-line runner, plug-in scanner & probe for Sound Zero.
//! Thread: Main thread.

#![forbid(unsafe_code)]

mod plugins_cmd;
mod run_cmd;

use crate::plugins_cmd::{cmd_internal_scan_vst3, cmd_probe_plugin, cmd_scan_plugins};
use crate::run_cmd::cmd_run;
use std::env;
use std::process::ExitCode;
use sz_coreaudio::{list_devices, probe_driver_attach};

fn print_usage() {
    println!("sz-engine-cli — Headless CoreAudio & AU/VST3 engine/probe harness");
    println!();
    println!("Commands:");
    println!("  devices                                         List real macOS audio devices");
    println!(
        "  probe-attach                                    Test Mach attach to com.soundzero.driver"
    );
    println!("  scan-plugins [--filter <q>] [--format au|vst3]  Discover AU & VST3 effects");
    println!(
        "  probe-plugin --name <q> [--format au|vst3]      Run 440 Hz tone + state round-trip test"
    );
    println!(
        "  run --device <name|uid> [options]               Stream Sound Zero -> hardware device"
    );
    println!();
    println!("Run options:");
    println!("  --buffer <frames>          Requested buffer (16..4096 pow2, default 64)");
    println!(
        "  --primary-left <ch>        Zero-based left channel for primary pair (default 0 => 1/2)"
    );
    println!("  --secondary-left <ch>      Optional secondary pair (e.g. 4 => 5/6 analyzer)");
    println!("  --hw-input-left <ch>       Optional hardware input pair (e.g. 0 => In 1/2)");
    println!("  --plugin <[au:|vst3:]name> Add AU/VST3 effect to primary chain (repeatable)");
    println!("  --bypass                   Start with global bypass enabled");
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

pub(crate) fn print_attach_error(err: &sz_coreaudio::CoreAudioError) {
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
            "Run the staged copy instead: /Users/Shared/SoundZero/sz-engine-cli (built by ./tools/sign-dev.sh)."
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

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        print_usage();
        return ExitCode::SUCCESS;
    };
    let rest = args.get(1..).unwrap_or(&[]);
    match cmd {
        "devices" => cmd_devices(),
        "probe-attach" => cmd_probe_attach(),
        "scan-plugins" => cmd_scan_plugins(rest),
        "probe-plugin" => cmd_probe_plugin(rest),
        "_scan-vst3-bundle" => cmd_internal_scan_vst3(rest),
        "run" => cmd_run(rest),
        _ => {
            print_usage();
            ExitCode::from(2)
        }
    }
}
