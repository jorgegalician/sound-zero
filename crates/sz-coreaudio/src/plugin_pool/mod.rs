//! Live AU/VST3 instance pool and hex state serialization for `LiveController`.
//! Thread: Main thread only.

use self::vst3_preflight::{SCAN_LIMIT, Vst3Preflight};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use sz_engine::AudioProcessor;
use sz_host::safe_mode::{SafeLoadGuard, clear_active_plugins_sentinel};
use sz_host::scanner::{
    find_vst3_scanner_helper, probe_vst3_bundle_out_of_process, validate_vst3_bundle_path,
};
use sz_host::{HostFormat, HostedPlugin, PluginDescriptor, SharedHostedProcessor};
use sz_model::{ChainOwner, PluginFormat, PluginSlot, PluginSlotStatus};
use sz_protocol::SampleRate;

pub type SlotKey = (ChainOwner, usize, String);

mod latency;
pub use latency::SlotLatency;
mod vst3_preflight;

#[derive(Debug)]
struct LiveSlot {
    plugin: Arc<HostedPlugin>,
    last_applied_state: Option<String>,
}

impl LiveSlot {
    /// Whether `slot` still describes this instance, rather than settings loaded over it since.
    fn matches_state(&self, slot: &PluginSlot) -> bool {
        slot.state_b64.is_none() || slot.state_b64 == self.last_applied_state
    }
}

/// Retains live `Arc<HostedPlugin>` instances across wait-free graph rebuilds so open
/// native editor windows stay alive and glitch-free while routing/bypass/order changes.
#[derive(Debug)]
pub struct PluginPool {
    data_dir: PathBuf,
    live: HashMap<SlotKey, LiveSlot>,
    preflight: Vst3Preflight,
    last_load_error: Option<String>,
}

impl Default for PluginPool {
    fn default() -> Self {
        Self::with_data_dir(app_support_dir())
    }
}

impl PluginPool {
    pub fn with_data_dir(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            live: HashMap::new(),
            preflight: Vst3Preflight::default(),
            last_load_error: None,
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn clear_active_sentinel(&self) {
        clear_active_plugins_sentinel(&self.data_dir);
    }

    /// Call before building the chains of a graph; `retain_owners` ends the build.
    pub fn begin_build(&mut self) {
        self.last_load_error = None;
        self.preflight.begin_build();
    }

    /// Whether a slow VST3 scan has answered, so the graph should be rebuilt.
    pub(crate) fn take_late_scans(&mut self) -> bool {
        self.preflight.collect_late()
    }

    pub fn build_chain(
        &mut self,
        owner: &ChainOwner,
        slots: &[PluginSlot],
        blocked: &[String],
        rate: SampleRate,
    ) -> Vec<Box<dyn AudioProcessor>> {
        let data_dir = self.data_dir.clone();
        let mut next_entries = Vec::new();
        let mut chain: Vec<Box<dyn AudioProcessor>> = Vec::new();

        // Extract existing entries for this output so slot index shifts (remove/reorder)
        // still reuse live instances without closing open editor windows.
        let mut prev_for_out: Vec<(usize, String, LiveSlot)> = Vec::new();
        let prev_keys: Vec<SlotKey> = self
            .live
            .keys()
            .filter(|(oid, _, _)| oid == owner)
            .cloned()
            .collect();
        for k in prev_keys {
            if let Some(v) = self.live.remove(&k) {
                prev_for_out.push((k.1, k.2, v));
            }
        }

        for (idx, slot) in slots.iter().enumerate() {
            if blocked.contains(&slot.plugin_id) {
                continue;
            }
            let key = (owner.clone(), idx, slot.plugin_id.clone());
            // Never call `set_state_bytes` on a live `Arc<HostedPlugin>` while the RT audio thread
            // may be running `process_rt`: only reuse an existing instance when its state is
            // unchanged; otherwise open a fresh configured instance and swap via `TripleBuffer`.
            let matched_pos = prev_for_out
                .iter()
                .position(|(pi, pid, ex)| {
                    *pi == idx && *pid == slot.plugin_id && ex.matches_state(slot)
                })
                .or_else(|| {
                    prev_for_out
                        .iter()
                        .position(|(_, pid, ex)| *pid == slot.plugin_id && ex.matches_state(slot))
                });
            let entry_opt = if let Some(pos) = matched_pos {
                let (_, _, existing) = prev_for_out.swap_remove(pos);
                Some(existing)
            } else {
                match self.resolve_safe_descriptor(slot) {
                    Ok(desc) => {
                        let _guard = SafeLoadGuard::enter(&data_dir, &slot.plugin_id);
                        match HostedPlugin::open(&desc, rate, 4096) {
                            Ok(p) => {
                                if let Some(ref hex) = slot.state_b64
                                    && let Some(bytes) = decode_hex(hex)
                                {
                                    let _ = p.set_state_bytes(&bytes);
                                }
                                Some(LiveSlot {
                                    plugin: Arc::new(p),
                                    last_applied_state: slot.state_b64.clone(),
                                })
                            }
                            Err(e) => {
                                self.last_load_error =
                                    Some(format!("Failed to load {}: {e:?}", slot.display_name));
                                None
                            }
                        }
                    }
                    Err(msg) => {
                        self.last_load_error = Some(msg);
                        None
                    }
                }
            };

            if let Some(entry) = entry_opt {
                if slot.status == PluginSlotStatus::Healthy {
                    chain.push(Box::new(SharedHostedProcessor(Arc::clone(&entry.plugin))));
                }
                next_entries.push((key, entry));
            }
        }

        // Explicitly close editor windows on evicted/replaced instances so old `Arc<HostedPlugin>`
        // handles sitting in `TripleBuffer`'s spare slot never leave zombie windows alive.
        for (_, _, evicted) in prev_for_out {
            evicted.plugin.close_editor();
        }
        for (k, v) in next_entries {
            self.live.insert(k, v);
        }
        chain
    }

    /// Sweeps plug-ins belonging to nodes that were removed from `AppState`, closing their
    /// editor windows before dropping their pool handles.
    pub fn retain_owners(&mut self, active: &[ChainOwner]) {
        self.preflight.end_build();
        let stale_keys: Vec<SlotKey> = self
            .live
            .keys()
            .filter(|(oid, _, _)| !active.contains(oid))
            .cloned()
            .collect();
        for k in stale_keys {
            if let Some(evicted) = self.live.remove(&k) {
                evicted.plugin.close_editor();
            }
        }
    }

    pub fn last_load_error(&self) -> Option<&str> {
        self.last_load_error.as_deref()
    }

    pub fn get_live(&self, owner: &ChainOwner, slot_index: usize) -> Option<Arc<HostedPlugin>> {
        self.live
            .iter()
            .find(|((oid, idx, _), _)| oid == owner && *idx == slot_index)
            .map(|(_, entry)| Arc::clone(&entry.plugin))
    }

    fn resolve_safe_descriptor(&mut self, slot: &PluginSlot) -> Result<PluginDescriptor, String> {
        let desc = descriptor_from_slot(slot)
            .ok_or_else(|| format!("Invalid plug-in descriptor for {}", slot.display_name))?;
        if desc.format != HostFormat::Vst3 {
            return Ok(desc);
        }
        // Invariant I7 & I8: canonicalize/allowlist the VST3 bundle path and preflight-probe it
        // in the separate `sz-vst3-scanner` helper binary (never under `com.soundzero.app`).
        let canonical = validate_vst3_bundle_path(Path::new(&desc.bundle_path))?;
        let helper = find_vst3_scanner_helper().ok_or_else(|| {
            format!(
                "VST3 scanner helper not found while probing {}",
                slot.display_name
            )
        })?;
        let bundle = canonical.clone();
        let scanned = self.preflight.check(&canonical, move || {
            probe_vst3_bundle_out_of_process(&helper, &bundle, SCAN_LIMIT)
        })?;
        if desc.id.starts_with("vst3:auto:") {
            scanned
                .into_iter()
                .next()
                .ok_or_else(|| format!("No audio effect class in {}", slot.display_name))
        } else {
            scanned
                .into_iter()
                .find(|d| d.id == desc.id)
                .ok_or_else(|| {
                    format!(
                        "Plug-in class {} not found in verified bundle {}",
                        desc.id, slot.display_name
                    )
                })
        }
    }

    pub fn clear(&mut self) {
        for entry in self.live.values() {
            entry.plugin.close_editor();
        }
        self.live.clear();
        clear_active_plugins_sentinel(&self.data_dir);
    }

    pub fn open_editor(&self, owner: &ChainOwner, slot_index: usize, title: &str) -> bool {
        self.live
            .iter()
            .find(|((oid, idx, _), _)| oid == owner && *idx == slot_index)
            .is_some_and(|(_, entry)| {
                let _guard = SafeLoadGuard::enter(&self.data_dir, &entry.plugin.descriptor().id);
                entry.plugin.open_editor(title)
            })
    }

    /// The current settings of the plug-in running in `slot`. `None` when the instance at that
    /// position is another plug-in, or `slot` was given other settings (a preset) that it has not
    /// loaded yet: capturing then would overwrite the user's choice with the old sound (D35).
    pub fn capture_state_hex(
        &self,
        owner: &ChainOwner,
        slot_index: usize,
        slot: &PluginSlot,
    ) -> Option<String> {
        let key = (owner.clone(), slot_index, slot.plugin_id.clone());
        let entry = self.live.get(&key).filter(|e| e.matches_state(slot))?;
        let _guard = SafeLoadGuard::enter(&self.data_dir, &entry.plugin.descriptor().id);
        entry.plugin.get_state_bytes().map(|b| encode_hex(&b))
    }

    pub fn capture_and_sync_state_hex(
        &mut self,
        owner: &ChainOwner,
        slot_index: usize,
        slot: &PluginSlot,
    ) -> Option<String> {
        let hex = self.capture_state_hex(owner, slot_index, slot)?;
        let key = (owner.clone(), slot_index, slot.plugin_id.clone());
        self.live.get_mut(&key)?.last_applied_state = Some(hex.clone());
        Some(hex)
    }
}

impl Drop for PluginPool {
    fn drop(&mut self) {
        for entry in self.live.values() {
            entry.plugin.close_editor();
        }
        clear_active_plugins_sentinel(&self.data_dir);
    }
}

pub fn app_support_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("SZ_DATA_DIR")
        && !custom.trim().is_empty()
    {
        return PathBuf::from(custom);
    }
    std::env::var("HOME").map_or_else(
        |_| std::env::temp_dir().join("SoundZero"),
        |h| PathBuf::from(h).join("Library/Application Support/SoundZero"),
    )
}

fn descriptor_from_slot(slot: &PluginSlot) -> Option<PluginDescriptor> {
    match slot.format {
        PluginFormat::AudioUnit => {
            let parts: Vec<&str> = slot.plugin_id.split(':').collect();
            if parts.len() != 4 || parts.first() != Some(&"au") {
                return None;
            }
            let au_type = u32::from_str_radix(parts.get(1)?, 16).ok()?;
            let au_subtype = u32::from_str_radix(parts.get(2)?, 16).ok()?;
            let au_manufacturer = u32::from_str_radix(parts.get(3)?, 16).ok()?;
            Some(PluginDescriptor {
                id: slot.plugin_id.clone(),
                name: slot.display_name.clone(),
                vendor: String::new(),
                format: HostFormat::AudioUnit,
                au_type,
                au_subtype,
                au_manufacturer,
                bundle_path: String::new(),
            })
        }
        PluginFormat::Vst3 => Some(PluginDescriptor {
            id: slot.plugin_id.clone(),
            name: slot.display_name.clone(),
            vendor: String::new(),
            format: HostFormat::Vst3,
            au_type: 0,
            au_subtype: 0,
            au_manufacturer: 0,
            bundle_path: slot.bundle_path.clone()?,
        }),
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        if let (Some(&hi), Some(&lo)) =
            (HEX.get(usize::from(b >> 4)), HEX.get(usize::from(b & 0x0F)))
        {
            out.push(char::from(hi));
            out.push(char::from(lo));
        }
    }
    out
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let nib = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(10 + (c - b'a')),
            b'A'..=b'F' => Some(10 + (c - b'A')),
            _ => None,
        }
    };
    let (chunks, _) = bytes.as_chunks::<2>();
    let mut out = Vec::with_capacity(chunks.len());
    for &[c_hi, c_lo] in chunks {
        let hi = nib(c_hi)?;
        let lo = nib(c_lo)?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}
