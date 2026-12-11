//! Plug-in discovery, tone-through-plug-in probing, and out-of-process crash-isolated scanning
//! (Invariant I7).
//! Thread: Worker / Main thread only (never called from Audio thread).

use crate::{
    HostError, HostFormat, HostedPlugin, PluginDescriptor, RawPluginDesc, raw_desc_to_owned,
    sz_au_count_plugins, sz_au_list_plugins, sz_vst3_scan_bundle,
};
use serde::{Deserialize, Serialize};
use std::env;
use std::ffi::CString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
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

/// Canonicalizes `bundle_path` and verifies it is a `.vst3` bundle inside the standard macOS
/// system or user VST3 directories (`/Library/Audio/Plug-Ins/VST3` or
/// `~/Library/Audio/Plug-Ins/VST3`).
pub fn validate_vst3_bundle_path(bundle_path: &Path) -> Result<PathBuf, String> {
    let canonical = fs::canonicalize(bundle_path)
        .map_err(|_| "VST3 bundle path does not exist or cannot be resolved".to_owned())?;
    if canonical.extension().and_then(|e| e.to_str()) != Some("vst3") {
        return Err("VST3 bundle path must end with .vst3".to_owned());
    }
    let mut allowed_roots = Vec::new();
    if let Ok(sys) = fs::canonicalize("/Library/Audio/Plug-Ins/VST3") {
        allowed_roots.push(sys);
    }
    if let Ok(home) = env::var("HOME")
        && let Ok(user) = fs::canonicalize(PathBuf::from(home).join("Library/Audio/Plug-Ins/VST3"))
    {
        allowed_roots.push(user);
    }
    if allowed_roots.iter().any(|root| canonical.starts_with(root)) {
        Ok(canonical)
    } else {
        Err("VST3 bundle path must be inside /Library/Audio/Plug-Ins/VST3 or ~/Library/Audio/Plug-Ins/VST3".to_owned())
    }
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

/// Lists installed VST3 effects WITHOUT calling `dlopen` (zero crash risk, Invariant I7).
/// Reads official Steinberg `Contents/Resources/moduleinfo.json` when present, otherwise
/// derives metadata from the `.vst3` bundle name (exact class ID is resolved out-of-process
/// on first load).
pub fn list_vst3_plugins_safe() -> Vec<PluginDescriptor> {
    let mut out = Vec::new();
    for bundle in list_vst3_bundle_paths() {
        let bundle_str = bundle.to_string_lossy().into_owned();
        if let Some(parsed) = parse_vst3_moduleinfo(&bundle, &bundle_str)
            && !parsed.is_empty()
        {
            out.extend(parsed);
            continue;
        }
        let stem = bundle
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("VST3 Plug-in")
            .to_owned();
        out.push(PluginDescriptor {
            id: format!("vst3:auto:{stem}"),
            name: stem,
            vendor: "VST3".to_owned(),
            format: HostFormat::Vst3,
            au_type: 0,
            au_subtype: 0,
            au_manufacturer: 0,
            bundle_path: bundle_str,
        });
    }
    out
}

fn parse_vst3_moduleinfo(bundle: &Path, bundle_str: &str) -> Option<Vec<PluginDescriptor>> {
    let mi_path = bundle.join("Contents/Resources/moduleinfo.json");
    let raw = fs::read_to_string(mi_path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let factory_vendor = val
        .get("Factory Info")
        .and_then(|f| f.get("Vendor"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("VST3");
    let classes = val.get("Classes")?.as_array()?;
    let mut out = Vec::new();
    for cls in classes {
        let cat = cls
            .get("Category")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if cat != "Audio Module Class" {
            continue;
        }
        let cid = cls
            .get("CID")
            .and_then(serde_json::Value::as_str)
            .map(str::to_lowercase);
        let name = cls
            .get("Name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("VST3 Plug-in");
        let vendor = cls
            .get("Vendor")
            .and_then(serde_json::Value::as_str)
            .filter(|v| !v.is_empty())
            .unwrap_or(factory_vendor);
        if let Some(hex) = cid
            && hex.len() == 32
        {
            out.push(PluginDescriptor {
                id: format!("vst3:{hex}"),
                name: name.to_owned(),
                vendor: vendor.to_owned(),
                format: HostFormat::Vst3,
                au_type: 0,
                au_subtype: 0,
                au_manufacturer: 0,
                bundle_path: bundle_str.to_owned(),
            });
        }
    }
    Some(out)
}

/// Locates the sibling `sz-vst3-scanner` helper binary beside the current executable
/// (or one directory up for Cargo test binaries under `target/<profile>/deps/`).
pub fn find_vst3_scanner_helper() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let dir = exe.parent()?;
    let sibling = dir.join("sz-vst3-scanner");
    if sibling.is_file() {
        return Some(sibling);
    }
    if let Some(parent) = dir.parent() {
        let up = parent.join("sz-vst3-scanner");
        if up.is_file() {
            return Some(up);
        }
    }
    None
}

/// Scans one `.vst3` bundle inside an isolated child process (`helper_exe --sz-scan-vst3 <path>`).
/// If the bundle crashes during `dlopen`/init (e.g. C++ static initializer abort), the parent
/// process stays alive and receives `Err(...)` (Invariant I7).
pub fn probe_vst3_bundle_out_of_process(
    helper_exe: &Path,
    bundle_path: &Path,
) -> Result<Vec<PluginDescriptor>, String> {
    let Some(path_str) = bundle_path.to_str() else {
        return Err("invalid UTF-8 VST3 bundle path".to_owned());
    };
    match run_isolated_child(
        helper_exe,
        &["--sz-scan-vst3", path_str],
        Duration::from_secs(5),
    ) {
        OutOfProcessOutcome::Passed(stdout) => {
            serde_json::from_str::<Vec<PluginDescriptor>>(&stdout)
                .map_err(|e| format!("invalid scanner child JSON: {e}"))
        }
        OutOfProcessOutcome::TimedOut => {
            Err(format!("VST3 scan timed out for {path_str} (blocked)"))
        }
        OutOfProcessOutcome::CrashedOrFailed { exit_code, .. } => Err(format!(
            "VST3 crashed during isolated preflight (exit {exit_code:?}): {path_str}"
        )),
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

const MAX_CHILD_PIPE_BYTES: u64 = 1024 * 1024;
const PIPE_DRAIN_AFTER_EXIT: Duration = Duration::from_millis(250);

fn spawn_pipe_reader<R: Read + Send + 'static>(pipe: Option<R>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = pipe {
            let _ = p.take(MAX_CHILD_PIPE_BYTES).read_to_end(&mut buf);
        }
        let _ = tx.send(buf);
    });
    rx
}

/// Runs an arbitrary probe command in an isolated child process with timeout & crash detection
/// (Invariant I7: a crashing plug-in never takes down Sound Zero).
/// Drains stdout and stderr concurrently on bounded reader threads to prevent >64 KiB pipe deadlocks
/// and detaches readers on timeout/error so inherited daemon FDs can never hang the Main thread.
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

    let stdout_rx = spawn_pipe_reader(child.stdout.take());
    let stderr_rx = spawn_pipe_reader(child.stderr.take());

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout_bytes = stdout_rx
                    .recv_timeout(PIPE_DRAIN_AFTER_EXIT)
                    .unwrap_or_default();
                let stderr_bytes = stderr_rx
                    .recv_timeout(PIPE_DRAIN_AFTER_EXIT)
                    .unwrap_or_default();
                if status.success() {
                    return OutOfProcessOutcome::Passed(
                        String::from_utf8_lossy(&stdout_bytes).into_owned(),
                    );
                }
                return OutOfProcessOutcome::CrashedOrFailed {
                    exit_code: status.code(),
                    stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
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
