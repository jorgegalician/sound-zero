//! Tick payload for the `SwiftUI` host: cached device enumeration + delta encoding.
//! Thread: Main thread only.
//!
//! The UI polls at 20 Hz for meters. Device enumeration (dozens of `CoreAudio` property reads per
//! device), the driver `stat()`, and the full `AppState` are only re-sent when they change:
//! devices refresh on `CoreAudio` notifications about the list or a listed device (plus a slow
//! backstop), and `state`/`devices` are omitted from UI ticks when unchanged.

use serde::Serialize;
use std::path::Path;
use std::time::{Duration, Instant};
use sz_coreaudio::controller::LiveController;
use sz_coreaudio::device::volume::{HardwareMute, HardwareVolume, VolumeScalar};
use sz_coreaudio::{device_info_generation, list_devices};
use sz_engine::meters::linear_to_dbfs;
use sz_model::AppState;

pub(crate) const DRIVER_PATH: &str = "/Library/Audio/Plug-Ins/HAL/SoundZero.driver";

/// Notifications refresh the device list. This only bounds how long a change that some device
/// driver never announced can stay unseen, because a full enumeration holds Main for ~20 ms (D39).
const DEVICE_REFRESH_TTL: Duration = Duration::from_secs(60);
/// The driver bundle appears without a notification; checking for it is one `stat()`.
const DRIVER_CHECK_TTL: Duration = Duration::from_secs(5);

fn expired(since: Option<Instant>, ttl: Duration) -> bool {
    since.is_none_or(|t| t.elapsed() >= ttl)
}

// A flat JSON wire DTO mirrored by Swift's `DeviceModel`: each bool is an independent device fact.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Serialize, Clone, PartialEq)]
pub(crate) struct DeviceDto {
    uid: String,
    name: String,
    output_channels: u32,
    input_channels: u32,
    output_pair_names: Vec<String>,
    input_pair_names: Vec<String>,
    nominal_sample_rate: f64,
    is_default_output: bool,
    is_built_in: bool,
    /// `sz_coreaudio::device::transport::Transport` wire name, for the menu-bar device icon.
    transport: &'static str,
    /// The built-in headphone jack is the selected output.
    headphones: bool,
    /// `false` for audio interfaces: the UI shows a disabled volume slider.
    has_volume: bool,
    /// `true` when the consumer output exposes a settable hardware mute control.
    has_mute: bool,
    #[serde(skip)]
    device_id: u32,
    #[serde(skip)]
    hardware_volume: Option<HardwareVolume>,
    #[serde(skip)]
    hardware_mute: Option<HardwareMute>,
}

#[derive(Serialize)]
struct MeterDto {
    /// The input or output node id.
    id: String,
    peak_dbfs: f32,
    /// Per-side peaks for the UI's stereo meter (`peak_dbfs` is their max).
    peak_left_dbfs: f32,
    peak_right_dbfs: f32,
    /// `null` until something has asked for loudness for three seconds (D40).
    lufs_short: Option<f32>,
}

#[derive(Serialize)]
struct AppDto {
    /// Bundle id (`proc:<name>` outside an app bundle); the key for volume and star.
    id: String,
    name: String,
    /// The `.app` path, for the icon; absent for bare processes.
    bundle_path: Option<String>,
    peak_left_dbfs: f32,
    peak_right_dbfs: f32,
    /// Slider position 0..1 (kept while muted).
    volume: f32,
    muted: bool,
    playing: bool,
    favorite: bool,
}

/// The delay one plug-in adds, in frames.
#[derive(Serialize)]
struct SlotLatencyDto {
    owner_id: String,
    slot_index: usize,
    frames: u32,
}

#[derive(Serialize)]
pub(crate) struct TelemetryDto {
    sample_rate: f64,
    buffer_frames: u32,
    applied_safety_frames: u32,
    callbacks: u64,
    late_callbacks: u64,
    driver_holding: bool,
    driver_io_running: bool,
    is_wireless: bool,
    active_callbacks: u64,
    startup_missing_frames: u64,
    invalid_blocks: u64,
    output_gaps: u64,
    overloads: u64,
    render_overruns: u64,
    max_render_us: u64,
    max_block_frames: u64,
    min_block_frames: u64,
    clock_retries: u64,
    clock_resets: u64,
    plugin_latency_frames: u64,
    deadline_misses: u64,
    min_slack_us: u64,
    margin_histogram: [u64; 16],
    driver_sample_rate: f64,
    hardware_safety_frames: u64,
    session_id: u64,
    recovery_count: u64,
    total_missing_frames: u64,
    total_invalid_blocks: u64,
    total_deadline_misses: u64,
    total_output_gaps: u64,
    main_latency_frames: u64,
    silent_frames: u64,
    requested_safety_frames: u32,
    min_margin_frames: i64,
}

impl TelemetryDto {
    pub(crate) fn from_session(t: &sz_coreaudio::SessionTelemetry) -> Self {
        Self {
            sample_rate: t.sample_rate,
            buffer_frames: t.buffer_frames,
            applied_safety_frames: t.applied_safety_frames,
            callbacks: t.callbacks,
            late_callbacks: t.late_callbacks,
            driver_holding: t.driver_holding != 0,
            driver_io_running: t.driver_io_running != 0,
            is_wireless: t.is_wireless != 0,
            active_callbacks: t.active_callbacks,
            startup_missing_frames: t.startup_missing_frames,
            invalid_blocks: t.invalid_blocks,
            output_gaps: t.output_gaps,
            overloads: t.overloads,
            render_overruns: t.render_overruns,
            max_render_us: t.max_render_us,
            max_block_frames: t.max_block_frames,
            min_block_frames: t.min_block_frames,
            clock_retries: t.clock_retries,
            clock_resets: t.clock_resets,
            plugin_latency_frames: t.plugin_latency_frames,
            deadline_misses: t.deadline_misses,
            min_slack_us: t.min_slack_us,
            margin_histogram: t.margin_histogram,
            driver_sample_rate: t.driver_sample_rate,
            hardware_safety_frames: t.hardware_safety_frames,
            session_id: t.session_id,
            recovery_count: t.recovery_count,
            total_missing_frames: t.total_missing_frames,
            total_invalid_blocks: t.total_invalid_blocks,
            total_deadline_misses: t.total_deadline_misses,
            total_output_gaps: t.total_output_gaps,
            main_latency_frames: t.main_latency_frames,
            silent_frames: t.silent_frames,
            requested_safety_frames: t.requested_safety_frames,
            min_margin_frames: t.min_margin_frames,
        }
    }
}

pub(crate) const CONTROL_PROTOCOL_VERSION: u32 = 2;

/// `state` and `devices` are `None` when unchanged since the last UI tick (delta mode).
#[derive(Serialize)]
struct TickPayload<'a> {
    control_protocol_version: u32,
    /// Monotonically increasing state/device revision (used by `szctl wait --revision`).
    revision: u64,
    app_version: &'static str,
    state: Option<&'a AppState>,
    active_device_uid: Option<String>,
    devices: Option<&'a [DeviceDto]>,
    /// Hardware volume of the active (else selected) device; `None` when it has none.
    device_volume: Option<f32>,
    /// Hardware mute state of the active device; `None` when inactive or unsupported.
    device_muted: Option<bool>,
    telemetry: TelemetryDto,
    meters: Vec<MeterDto>,
    apps: Vec<AppDto>,
    slot_latency: Vec<SlotLatencyDto>,
    recovery_events: Vec<String>,
    last_error: Option<String>,
    driver_installed: bool,
    quit_requested: bool,
}

pub(crate) fn is_driver_installed() -> bool {
    Path::new(DRIVER_PATH).exists()
}

pub(crate) fn collect_device_dtos() -> Vec<DeviceDto> {
    list_devices()
        .into_iter()
        .map(|d| DeviceDto {
            uid: d.uid,
            name: d.name,
            output_channels: d.output_channels.min(32),
            input_channels: d.input_channels,
            output_pair_names: d.output_pair_names,
            input_pair_names: d.input_pair_names,
            nominal_sample_rate: d.nominal_sample_rate,
            is_default_output: d.is_default_output,
            is_built_in: d.is_built_in,
            transport: d.transport.as_str(),
            headphones: d.headphones,
            has_volume: d.hardware_volume.is_some(),
            has_mute: d.hardware_mute.is_some(),
            device_id: d.device_id,
            hardware_volume: d.hardware_volume,
            hardware_mute: d.hardware_mute,
        })
        .collect()
}

/// Device list + driver presence, refreshed on `CoreAudio` notifications or TTL expiry.
#[derive(Debug, Default)]
pub(crate) struct DeviceCache {
    generation: u64,
    fetched_at: Option<Instant>,
    driver_checked_at: Option<Instant>,
    devices: Vec<DeviceDto>,
    driver_installed: bool,
    revision: u64,
}

impl DeviceCache {
    fn refresh_if_stale(&mut self) {
        let mut changed = self.revision == 0;
        if expired(self.driver_checked_at, DRIVER_CHECK_TTL) {
            self.driver_checked_at = Some(Instant::now());
            let installed = is_driver_installed();
            changed |= installed != self.driver_installed;
            self.driver_installed = installed;
        }
        let generation = device_info_generation();
        if generation != self.generation || expired(self.fetched_at, DEVICE_REFRESH_TTL) {
            self.generation = generation;
            self.fetched_at = Some(Instant::now());
            let devices = collect_device_dtos();
            changed |= devices != self.devices;
            self.devices = devices;
        }
        if changed {
            self.revision += 1;
        }
    }
}

/// What the `SwiftUI` host has already received, so UI ticks can omit unchanged sections.
#[derive(Debug, Default)]
pub(crate) struct UiSync {
    pub(crate) storage_error: Option<String>,
    pub(crate) command_error: Option<String>,
    pub(crate) pending_save: Option<Instant>,
    pub(crate) cache: DeviceCache,
    pub(crate) revision: u64,
    sent_state: Option<AppState>,
    sent_device_revision: u64,
}

/// `delta = true` for the 20 Hz UI tick (advances controller + volume-keys mirror);
/// `delta = false` for read-only `control.sock` snapshots (never mutates controller state,
/// consumes world events, or resets UI meter peaks).
pub(crate) fn build_tick_json(
    controller: &mut LiveController,
    sync: &mut UiSync,
    quit_requested: bool,
    delta: bool,
) -> Option<String> {
    if delta
        && sync
            .pending_save
            .is_some_and(|t| t.elapsed() >= Duration::from_millis(300))
    {
        sync.storage_error =
            crate::settings_file::persist_state(controller.data_dir(), controller.state()).err();
        sync.pending_save = None;
    }
    let snap = if delta {
        controller.tick()
    } else {
        controller.snapshot_readonly()
    };
    sync.cache.refresh_if_stale();
    let target_dev = crate::commands::volume_target_uid(controller)
        .and_then(|uid| sync.cache.devices.iter().find(|d| d.uid == uid));
    let device = target_dev.and_then(|d| Some((d.device_id, d.hardware_volume?)));
    let mute_device = target_dev.and_then(|d| Some((d.device_id, d.hardware_mute?)));
    let device_volume = if delta {
        controller.sync_device_volume(device).map(VolumeScalar::get)
    } else {
        controller
            .read_device_volume_readonly(device)
            .map(VolumeScalar::get)
    };
    let device_muted = if delta {
        controller.sync_device_mute(mute_device)
    } else {
        controller.read_device_mute_readonly(mute_device)
    };
    let state = controller.state();
    let state_changed = sync.sent_state.as_ref() != Some(state);
    let devices_changed = sync.sent_device_revision != sync.cache.revision;
    if sync.revision == 0 {
        sync.revision = 1;
    } else if devices_changed {
        sync.revision = sync.revision.saturating_add(1);
    }
    let send_state = !delta || state_changed;
    let send_devices = !delta || devices_changed;
    if delta {
        if send_state {
            // The controller changed these itself, so no command has saved them.
            if sync.sent_state.as_ref().is_some_and(|old| {
                old.learned_safety_offsets != state.learned_safety_offsets
                    || old.last_device != state.last_device
            }) {
                sync.pending_save = Some(Instant::now());
            }
            sync.sent_state = Some(state.clone());
        }
        sync.sent_device_revision = sync.cache.revision;
    }
    let payload = TickPayload {
        control_protocol_version: CONTROL_PROTOCOL_VERSION,
        revision: sync.revision,
        app_version: crate::APP_VERSION,
        state: send_state.then_some(state),
        active_device_uid: snap.active_device_uid,
        devices: send_devices.then_some(sync.cache.devices.as_slice()),
        device_volume,
        device_muted,
        telemetry: TelemetryDto::from_session(&snap.telemetry),
        meters: snap
            .meters
            .into_iter()
            .map(|m| MeterDto {
                id: m.node_id,
                peak_dbfs: m.reading.peak_dbfs,
                peak_left_dbfs: linear_to_dbfs(m.reading.peak_left),
                peak_right_dbfs: linear_to_dbfs(m.reading.peak_right),
                lufs_short: m.reading.lufs_short,
            })
            .collect(),
        apps: snap
            .apps
            .into_iter()
            .map(|a| AppDto {
                id: a.app_id,
                name: a.name,
                bundle_path: a.bundle_path,
                peak_left_dbfs: linear_to_dbfs(a.peak_left),
                peak_right_dbfs: linear_to_dbfs(a.peak_right),
                volume: a.volume,
                muted: a.muted,
                playing: a.playing,
                favorite: a.favorite,
            })
            .collect(),
        slot_latency: slot_latency_dtos(&snap.slot_latency),
        recovery_events: snap.recovery_events,
        last_error: snap
            .last_error
            .or_else(|| sync.storage_error.clone())
            .or_else(|| sync.command_error.clone()),
        driver_installed: sync.cache.driver_installed,
        quit_requested,
    };
    serde_json::to_string(&payload).ok()
}

fn slot_latency_dtos(slots: &[sz_coreaudio::plugin_pool::SlotLatency]) -> Vec<SlotLatencyDto> {
    slots
        .iter()
        .map(|s| SlotLatencyDto {
            owner_id: s.owner.as_str().to_owned(),
            slot_index: s.slot_index,
            frames: s.frames,
        })
        .collect()
}

#[cfg(test)]
mod tests;
