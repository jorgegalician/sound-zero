//! Plug-in discovery, tone-through-plug-in probing, and out-of-process crash-isolated scanning
//! (Invariant I7).
//! Thread: Worker / Main thread only (never called from Audio thread).

use crate::{
    HostError, HostedPlugin, PluginDescriptor, RawPluginDesc, raw_desc_to_owned,
    sz_au_count_plugins, sz_au_list_plugins, sz_vst3_scan_bundle,
};
use serde::{Deserialize, Serialize};
use std::env;
use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use sz_engine::AudioProcessor;
use sz_protocol::SampleRate;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeReport {
    pub descriptor: PluginDescriptor,
    pub latency_frames: u32,
    pub state_bytes_len: usize,
    pub state_roundtrip_ok: bool,
    pub output_peak: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutOfProcessOutcome {
    Passed(String),
    CrashedOrFailed {
        exit_code: Option<i32>,
        stderr: String,
    },
    TimedOut,
}

/// Lists all registered macOS Audio Unit effects (`aufx` / `aumf`).
pub fn list_au_plugins() -> Vec<PluginDescriptor> {
    let total = (unsafe { sz_au_count_plugins() } as usize).saturating_add(16);
    let mut raw: Vec<RawPluginDesc> = (0..total).map(|_| zero_raw_desc()).collect();
    #[allow(clippy::cast_possible_truncation)]
    let count = unsafe { sz_au_list_plugins(raw.as_mut_ptr(), total as u32) } as usize;
    raw.into_iter()
        .take(count)
        .map(|r| raw_desc_to_owned(&r))
        .collect()
}

/// Discovers `.vst3` bundle paths in standard macOS directories.
pub fn list_vst3_bundle_paths() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/Library/Audio/Plug-Ins/VST3")];
    if let Ok(home) = env::var("HOME") {
        dirs.push(PathBuf::from(home).join("Library/Audio/Plug-Ins/VST3"));
    }
    let mut bundles = Vec::new();
    for dir in dirs {
        collect_vst3_bundles(&dir, &mut bundles);
    }
    bundles.sort();
    bundles
}

fn collect_vst3_bundles(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("vst3") {
            out.push(path);
        } else if path.is_dir() {
            collect_vst3_bundles(&path, out);
        }
    }
}

/// Scans one `.vst3` bundle in-process (intended to run inside an isolated child process).
pub fn scan_vst3_bundle_in_process(bundle_path: &Path) -> Vec<PluginDescriptor> {
    const MAX: usize = 64;
    let Some(path_str) = bundle_path.to_str() else {
        return Vec::new();
    };
    let Ok(c_path) = CString::new(path_str) else {
        return Vec::new();
    };
    let mut raw: Vec<RawPluginDesc> = (0..MAX).map(|_| zero_raw_desc()).collect();
    #[allow(clippy::cast_possible_truncation)]
    let count =
        unsafe { sz_vst3_scan_bundle(c_path.as_ptr(), raw.as_mut_ptr(), MAX as u32) } as usize;
    raw.into_iter()
        .take(count)
        .map(|r| raw_desc_to_owned(&r))
        .collect()
}

/// Opens a plugin, feeds a real 440 Hz `-40 dBFS` stereo sine tone through it across multiple
/// blocks (to flush plugin latency), and tests state save/restore round-trip.
pub fn probe_plugin_with_tone(
    desc: &PluginDescriptor,
    sample_rate: SampleRate,
    block_frames: usize,
) -> Result<ProbeReport, HostError> {
    #[allow(clippy::cast_possible_truncation)]
    let mut plugin = HostedPlugin::open(desc, sample_rate, block_frames as u32)?;
    let latency_frames = plugin.latency_frames();

    // Feed enough blocks to exceed plugin latency + 8 blocks of steady-state 440 Hz @ -40 dBFS (0.01).
    let latency_blocks = (latency_frames as usize).div_ceil(block_frames);
    let total_blocks = (latency_blocks + 8).min(256);
    let mut left = vec![0.0_f32; block_frames];
    let mut right = vec![0.0_f32; block_frames];
    let mut phase = 0.0_f64;
    let phase_inc = 2.0 * core::f64::consts::PI * 440.0 / f64::from(sample_rate.hz());
    let mut peak = 0.0_f32;

    for _ in 0..total_blocks {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            #[allow(clippy::cast_possible_truncation)]
            let s = (0.01 * phase.sin()) as f32;
            *l = s;
            *r = s;
            phase += phase_inc;
        }
        plugin.process_rt(&mut left, &mut right);
        for (&l, &r) in left.iter().zip(right.iter()) {
            if l.is_finite() {
                peak = peak.max(l.abs());
            }
            if r.is_finite() {
                peak = peak.max(r.abs());
            }
        }
    }

    let state = plugin.get_state_bytes();
    let (state_bytes_len, state_roundtrip_ok) = match state {
        Some(bytes) => {
            let len = bytes.len();
            let ok = plugin.set_state_bytes(&bytes);
            (len, ok)
        }
        None => (0, false),
    };

    Ok(ProbeReport {
        descriptor: desc.clone(),
        latency_frames,
        state_bytes_len,
        state_roundtrip_ok,
        output_peak: peak,
    })
}

/// Runs an arbitrary probe command in an isolated child process with timeout & crash detection
/// (Invariant I7: a crashing plug-in never takes down Sound Zero).
pub fn run_isolated_child(exe: &Path, args: &[&str], timeout: Duration) -> OutOfProcessOutcome {
    let Ok(mut child) = Command::new(exe)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    else {
        return OutOfProcessOutcome::CrashedOrFailed {
            exit_code: None,
            stderr: "failed to spawn scanner child process".to_owned(),
        };
    };

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let Ok(out) = child.wait_with_output() else {
                    return OutOfProcessOutcome::CrashedOrFailed {
                        exit_code: None,
                        stderr: "failed to collect child output".to_owned(),
                    };
                };
                if out.status.success() {
                    return OutOfProcessOutcome::Passed(
                        String::from_utf8_lossy(&out.stdout).into_owned(),
                    );
                }
                return OutOfProcessOutcome::CrashedOrFailed {
                    exit_code: out.status.code(),
                    stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
                };
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return OutOfProcessOutcome::TimedOut;
                }
                thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return OutOfProcessOutcome::CrashedOrFailed {
                    exit_code: None,
                    stderr: "wait failed".to_owned(),
                };
            }
        }
    }
}

fn zero_raw_desc() -> RawPluginDesc {
    RawPluginDesc {
        format: 0,
        au_type: 0,
        au_subtype: 0,
        au_manufacturer: 0,
        id: [0; 256],
        name: [0; 256],
        vendor: [0; 256],
        bundle_path: [0; 512],
    }
}
