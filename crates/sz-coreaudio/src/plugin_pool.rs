//! Live AU/VST3 instance pool and hex state serialization for `LiveController`.
//! Thread: Main thread only.

use core::ffi::c_void;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use sz_engine::AudioProcessor;
use sz_host::safe_mode::SafeLoadGuard;
use sz_host::scanner::probe_vst3_bundle_out_of_process;
use sz_host::{HostFormat, HostedPlugin, PluginDescriptor, SharedHostedProcessor};
use sz_model::{OutputId, PluginFormat, PluginSlot, PluginSlotStatus};
use sz_protocol::SampleRate;

pub type SlotKey = (OutputId, usize, String);

#[derive(Debug)]
struct LiveSlot {
    plugin: Arc<HostedPlugin>,
    last_applied_state: Option<String>,
}

/// Retains live `Arc<HostedPlugin>` instances across wait-free graph rebuilds so open
/// native editor windows stay alive and glitch-free while routing/bypass/order changes.
#[derive(Debug, Default)]
pub struct PluginPool {
    live: HashMap<SlotKey, LiveSlot>,
    verified_vst3: HashMap<String, Option<Vec<PluginDescriptor>>>,
    last_load_error: Option<String>,
}

impl PluginPool {
    pub fn build_chain(
        &mut self,
        output_id: &OutputId,
        slots: &[PluginSlot],
        blocked: &[String],
        rate: SampleRate,
    ) -> Vec<Box<dyn AudioProcessor>> {
        let data_dir = app_support_dir();
        let mut next_entries = Vec::new();
        let mut chain: Vec<Box<dyn AudioProcessor>> = Vec::new();
        self.last_load_error = None;

        for (idx, slot) in slots.iter().enumerate() {
            if blocked.contains(&slot.plugin_id) {
                continue;
            }
            let key = (output_id.clone(), idx, slot.plugin_id.clone());
            let entry_opt = if let Some(existing) = self.live.get(&key) {
                let mut applied = existing.last_applied_state.clone();
                if slot.state_b64.is_some()
                    && slot.state_b64 != existing.last_applied_state
                    && let Some(ref hex) = slot.state_b64
                    && let Some(bytes) = decode_hex(hex)
                {
                    let _ = existing.plugin.set_state_bytes(&bytes);
                    applied.clone_from(&slot.state_b64);
                }
                Some(LiveSlot {
                    plugin: Arc::clone(&existing.plugin),
                    last_applied_state: applied,
                })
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

        // Replace entries for this output only (drop removed plug-ins cleanly on Main thread).
        self.live.retain(|(oid, _, _), _| oid != output_id);
        for (k, v) in next_entries {
            self.live.insert(k, v);
        }
        chain
    }

    pub fn last_load_error(&self) -> Option<&str> {
        self.last_load_error.as_deref()
    }

    pub fn get_live(&self, output_id: &OutputId, slot_index: usize) -> Option<Arc<HostedPlugin>> {
        self.live
            .iter()
            .find(|((oid, idx, _), _)| oid == output_id && *idx == slot_index)
            .map(|(_, entry)| Arc::clone(&entry.plugin))
    }

    fn resolve_safe_descriptor(&mut self, slot: &PluginSlot) -> Result<PluginDescriptor, String> {
        let desc = descriptor_from_slot(slot)
            .ok_or_else(|| format!("Invalid plug-in descriptor for {}", slot.display_name))?;
        if desc.format != HostFormat::Vst3 {
            return Ok(desc);
        }
        // Invariant I7: preflight-probe every VST3 bundle in an isolated child process before
        // calling `dlopen` inside the live host so a crashing static initializer never kills us.
        let bundle = desc.bundle_path.clone();
        let scanned = self
            .verified_vst3
            .entry(bundle.clone())
            .or_insert_with(|| {
                let exe = std::env::current_exe().ok()?;
                probe_vst3_bundle_out_of_process(&exe, Path::new(&bundle)).ok()
            })
            .clone()
            .ok_or_else(|| {
                format!(
                    "Blocked unsafe or unreadable VST3 bundle: {}",
                    slot.display_name
                )
            })?;
        if desc.id.starts_with("vst3:auto:") {
            scanned
                .into_iter()
                .next()
                .ok_or_else(|| format!("No audio effect class in {}", slot.display_name))
        } else {
            Ok(scanned
                .into_iter()
                .find(|d| d.id == desc.id)
                .unwrap_or(desc))
        }
    }

    pub fn clear(&mut self) {
        self.live.clear();
    }

    /// Forwards the active `CoreAudio` real-time `os_workgroup_t` to all hosted AU plug-ins.
    ///
    /// # Safety
    /// `workgroup` must be null or a valid `os_workgroup_t` pointer for the active session.
    pub unsafe fn apply_workgroup(&self, workgroup: *mut c_void) {
        if workgroup.is_null() {
            return;
        }
        for entry in self.live.values() {
            let _ = unsafe { entry.plugin.set_audio_workgroup(workgroup) };
        }
    }

    pub fn open_editor(&self, output_id: &OutputId, slot_index: usize, title: &str) -> bool {
        self.live
            .iter()
            .find(|((oid, idx, _), _)| oid == output_id && *idx == slot_index)
            .is_some_and(|(_, entry)| entry.plugin.open_editor(title))
    }

    pub fn capture_state_hex(&self, output_id: &OutputId, slot_index: usize) -> Option<String> {
        let (_, entry) = self
            .live
            .iter()
            .find(|((oid, idx, _), _)| oid == output_id && *idx == slot_index)?;
        entry.plugin.get_state_bytes().map(|b| encode_hex(&b))
    }

    pub fn capture_and_sync_state_hex(
        &mut self,
        output_id: &OutputId,
        slot_index: usize,
    ) -> Option<String> {
        let (_, entry) = self
            .live
            .iter_mut()
            .find(|((oid, idx, _), _)| oid == output_id && *idx == slot_index)?;
        let hex = entry.plugin.get_state_bytes().map(|b| encode_hex(&b))?;
        entry.last_applied_state = Some(hex.clone());
        Some(hex)
    }
}

pub fn app_support_dir() -> PathBuf {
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
