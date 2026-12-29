//! Worst-case plug-in latency across the graph's paths, for the driver's latency report.
//! Thread: Main thread only.

use super::PluginPool;
use sz_engine::AudioProcessor;
use sz_model::{AppState, ChainOwner, InputId, OutputNode, PluginSlot, PluginSlotStatus};

/// The delay one loaded plug-in adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotLatency {
    pub owner: ChainOwner,
    pub slot_index: usize,
    pub frames: u32,
}

impl PluginPool {
    /// Every loaded plug-in, bypassed ones too: the figure says what turning it on costs.
    pub(crate) fn slot_latencies(&self) -> Vec<SlotLatency> {
        self.live
            .iter()
            .map(|((owner, slot_index, _), entry)| SlotLatency {
                owner: owner.clone(),
                slot_index: *slot_index,
                frames: entry.plugin.latency_frames(),
            })
            .collect()
    }

    pub(crate) fn render_error(&self) -> Option<String> {
        self.live
            .iter()
            .find(|(_, entry)| entry.plugin.faulted())
            .map(|((_, idx, id), _)| {
                format!(
                    "Bypassed {id} in slot {} after invalid audio or a render error",
                    idx + 1
                )
            })
    }
    /// Worst-case plug-in latency of any output path: the inputs it hears (or the primary it
    /// mirrors) plus its own chain, counting only healthy, non-bypassed slots.
    pub fn max_latency_frames(&self, state: &AppState) -> u32 {
        self.path_latency(state, 32).1
    }
    pub(crate) fn path_latency(&self, state: &AppState, channels: u32) -> (u32, u32) {
        if state.global_bypass {
            return (0, 0);
        }
        let chain_latency = |owner: ChainOwner, slots: &[PluginSlot]| -> u32 {
            slots
                .iter()
                .enumerate()
                .filter(|(_, slot)| slot.status == PluginSlotStatus::Healthy)
                .filter_map(|(idx, slot)| {
                    self.live
                        .get(&(owner.clone(), idx, slot.plugin_id.clone()))
                        .map(|e| e.plugin.latency_frames())
                })
                .fold(0_u32, u32::saturating_add)
        };
        let input_latency = |id: &InputId| -> u32 {
            state
                .inputs
                .iter()
                .find(|i| &i.id == id && !i.bypassed)
                .map_or(0, |i| {
                    chain_latency(ChainOwner::Input(i.id.clone()), &i.chain)
                })
        };
        let own = |out: &OutputNode| -> u32 {
            if out.bypassed {
                0
            } else {
                chain_latency(ChainOwner::Output(out.id.clone()), &out.chain)
            }
        };
        let fed =
            |out: &OutputNode| -> u32 { out.sources.iter().map(input_latency).max().unwrap_or(0) };
        let primary_total = state
            .outputs
            .iter()
            .find(|o| o.is_primary)
            .map_or(0, |p| fed(p).saturating_add(own(p)));
        let main = state.outputs.iter().find(|o| o.is_primary).map_or(
            sz_protocol::ChannelPair::PAIR_1_2,
            |o| {
                if u32::from(o.channels.right()) < channels {
                    o.channels
                } else {
                    sz_protocol::ChannelPair::PAIR_1_2
                }
            },
        );
        let maximum = state
            .outputs
            .iter()
            .filter(|o| {
                o.is_primary
                    || (u32::from(o.channels.right()) < channels && !o.channels.overlaps(main))
            })
            .map(|out| {
                let upstream = if out.mirror_primary {
                    primary_total
                } else {
                    fed(out)
                };
                upstream.saturating_add(own(out))
            })
            .max()
            .unwrap_or(0);
        (primary_total, maximum)
    }
}
