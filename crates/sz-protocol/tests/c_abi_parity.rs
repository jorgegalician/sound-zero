//! Two-sided C/Rust ABI parity (Invariant I3): compiles `tools/verify/gate/check_c_abi.c` against the
//! real driver headers, runs it, and compares every field offset/size and ABI constant with Rust.

use core::mem::{offset_of, size_of, size_of_val};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use sz_protocol::{RawAppState, RawDriverState, RawSharedBlockHeader, RawSharedHeader};

macro_rules! field {
    ($m:ident, $c:literal, $t:ty, $f:ident) => {{
        let probe = <$t>::zeroed_for_abi();
        $m.insert(
            format!("{}.{}", $c, stringify!($f)),
            format!("{} {}", offset_of!($t, $f), size_of_val(&probe.$f)),
        );
    }};
}

trait ZeroedForAbi {
    fn zeroed_for_abi() -> Self;
}
impl ZeroedForAbi for RawSharedHeader {
    fn zeroed_for_abi() -> Self {
        Self::new_default()
    }
}
impl ZeroedForAbi for RawAppState {
    fn zeroed_for_abi() -> Self {
        Self::zeroed()
    }
}
impl ZeroedForAbi for RawDriverState {
    fn zeroed_for_abi() -> Self {
        Self::zeroed()
    }
}
impl ZeroedForAbi for RawSharedBlockHeader {
    fn zeroed_for_abi() -> Self {
        Self {
            header: RawSharedHeader::new_default(),
            app: RawAppState::zeroed(),
            driver: RawDriverState::zeroed(),
        }
    }
}

fn rust_table() -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    field!(m, "sz_shared_header_t", RawSharedHeader, magic);
    field!(m, "sz_shared_header_t", RawSharedHeader, version);
    field!(m, "sz_shared_header_t", RawSharedHeader, ring_frames);
    field!(m, "sz_shared_header_t", RawSharedHeader, channels);
    field!(m, "sz_app_state_t", RawAppState, anchor_seq);
    field!(m, "sz_app_state_t", RawAppState, epoch);
    field!(m, "sz_app_state_t", RawAppState, anchor_sample_bits);
    field!(m, "sz_app_state_t", RawAppState, anchor_host_ticks);
    field!(m, "sz_app_state_t", RawAppState, ticks_per_frame_bits);
    field!(m, "sz_app_state_t", RawAppState, clock_heartbeat_ticks);
    field!(m, "sz_app_state_t", RawAppState, app_pulse_ticks);
    field!(m, "sz_app_state_t", RawAppState, requested_safety_frames);
    field!(m, "sz_app_state_t", RawAppState, clean_detach);
    field!(m, "sz_app_state_t", RawAppState, volume_seq);
    field!(m, "sz_app_state_t", RawAppState, volume_scalar_bits);
    field!(m, "sz_app_state_t", RawAppState, protect_clients);
    field!(m, "sz_app_state_t", RawAppState, mute_seq);
    field!(m, "sz_app_state_t", RawAppState, mute_value);
    field!(m, "sz_app_state_t", RawAppState, mute_settable);
    field!(m, "sz_app_state_t", RawAppState, input_write_end);
    field!(m, "sz_app_state_t", RawAppState, input_valid_start);
    field!(m, "sz_app_state_t", RawAppState, input_active);
    field!(m, "sz_app_state_t", RawAppState, input_sample_rate);
    field!(m, "sz_app_state_t", RawAppState, volume_settable);
    field!(m, "sz_app_state_t", RawAppState, reported_latency_frames);
    field!(m, "sz_app_state_t", RawAppState, hardware_sample_rate_bits);
    field!(m, "sz_driver_state_t", RawDriverState, write_end);
    field!(m, "sz_driver_state_t", RawDriverState, sample_rate_bits);
    field!(m, "sz_driver_state_t", RawDriverState, cycles_written);
    field!(m, "sz_driver_state_t", RawDriverState, driver_pulse_ticks);
    field!(m, "sz_driver_state_t", RawDriverState, io_running);
    field!(m, "sz_driver_state_t", RawDriverState, driver_attached);
    field!(m, "sz_driver_state_t", RawDriverState, last_cycle_frames);
    field!(
        m,
        "sz_driver_state_t",
        RawDriverState,
        applied_safety_frames
    );
    field!(m, "sz_driver_state_t", RawDriverState, volume_seq);
    field!(m, "sz_driver_state_t", RawDriverState, volume_scalar_bits);
    field!(m, "sz_driver_state_t", RawDriverState, valid_start);
    field!(m, "sz_driver_state_t", RawDriverState, ring_epoch);
    field!(m, "sz_driver_state_t", RawDriverState, clock_retries);
    field!(m, "sz_driver_state_t", RawDriverState, clock_resets);
    field!(m, "sz_driver_state_t", RawDriverState, mute_seq);
    field!(m, "sz_driver_state_t", RawDriverState, mute_value);
    field!(m, "sz_shared_block_t", RawSharedBlockHeader, header);
    field!(m, "sz_shared_block_t", RawSharedBlockHeader, app);
    field!(m, "sz_shared_block_t", RawSharedBlockHeader, driver);
    m.extend(rust_consts());
    m
}

fn rust_consts() -> BTreeMap<String, String> {
    [
        ("ring_offset", size_of::<RawSharedBlockHeader>() as u64),
        ("clients_offset", sz_protocol::CLIENTS_OFFSET),
        ("MAX_CLIENTS", u64::from(sz_protocol::MAX_CLIENTS)),
        ("client_slot_size", 32),
        ("input_ring_offset", sz_protocol::INPUT_RING_OFFSET),
        (
            "INPUT_CHANNELS",
            u64::from(sz_protocol::INPUT_DEVICE_CHANNELS),
        ),
        (
            "INPUT_RING_FRAMES",
            u64::from(sz_protocol::INPUT_RING_FRAMES),
        ),
        ("SHARED_MAGIC", u64::from(sz_protocol::SHARED_MAGIC)),
        ("PROTOCOL_VERSION", u64::from(sz_protocol::PROTOCOL_VERSION)),
        (
            "RING_FRAMES",
            u64::from(sz_protocol::DEFAULT_RING_CAPACITY_FRAMES),
        ),
        ("RING_CHANNELS", u64::from(sz_protocol::RING_CHANNELS)),
        (
            "MIN_SAMPLE_RATE_HZ",
            u64::from(sz_protocol::MIN_SAMPLE_RATE_HZ),
        ),
        (
            "MAX_SAMPLE_RATE_HZ",
            u64::from(sz_protocol::MAX_SAMPLE_RATE_HZ),
        ),
        (
            "MIN_BUFFER_FRAMES",
            u64::from(sz_protocol::MIN_BUFFER_FRAMES),
        ),
        (
            "MAX_BUFFER_FRAMES",
            u64::from(sz_protocol::MAX_BUFFER_FRAMES),
        ),
        (
            "MAX_SAFETY_OFFSET_FRAMES",
            u64::from(sz_protocol::MAX_SAFETY_OFFSET_FRAMES),
        ),
        (
            "DEFAULT_SAFETY_OFFSET_FRAMES",
            u64::from(sz_protocol::DEFAULT_SAFETY_OFFSET_FRAMES),
        ),
        ("HEARTBEAT_TIMEOUT_MS", sz_protocol::HEARTBEAT_TIMEOUT_MS),
        (
            "MAX_SILENCE_RECOVERY_MS",
            sz_protocol::MAX_SILENCE_RECOVERY_MS,
        ),
    ]
    .into_iter()
    .map(|(k, v): (&str, u64)| (k.to_owned(), v.to_string()))
    .collect()
}

fn c_table() -> Result<BTreeMap<String, String>, String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let exe = std::env::temp_dir().join(format!("sz_c_abi_parity_{}", std::process::id()));
    let status = Command::new("clang")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-I"])
        .arg(root.join("driver/include"))
        .arg("-I")
        .arg(root.join("crates/sz-ffi/include"))
        .arg(root.join("tools/verify/gate/check_c_abi.c"))
        .arg("-o")
        .arg(&exe)
        .status()
        .map_err(|e| format!("clang not runnable: {e}"))?;
    if !status.success() {
        return Err(format!("clang failed to build check_c_abi.c: {status}"));
    }
    let out = Command::new(&exe).output().map_err(|e| e.to_string());
    let _ = std::fs::remove_file(&exe);
    let out = out?;
    if !out.status.success() {
        return Err(format!("check_c_abi exited with {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect())
}

#[test]
fn c_header_and_rust_mirror_agree_field_by_field() -> Result<(), String> {
    let c = c_table()?;
    let rust = rust_table();
    assert_eq!(
        c.len(),
        rust.len(),
        "C/Rust ABI tables list different entries"
    );
    for (k, rv) in &rust {
        assert_eq!(c.get(k), Some(rv), "ABI mismatch for `{k}` (C vs Rust)");
    }
    Ok(())
}
