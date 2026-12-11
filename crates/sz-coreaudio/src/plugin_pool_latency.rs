//! Worst-case plug-in latency across the graph's paths, for the driver's latency report.
//! Thread: Main thread only.

use super::PluginPool;
use sz_engine::AudioProcessor;
use sz_model::{AppState, ChainOwner, InputId, OutputNode, PluginSlot, PluginSlotStatus};

impl PluginPool {
    /// Worst-case plug-in latency of any output path: the inputs it hears (or the primary it
    /// mirrors) plus its own chain, counting only healthy, non-bypassed slots.
    pub fn max_latency_frames(&self, state: &AppState) -> u32 {
        if state.global_bypass {
            return 0;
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
        state
            .outputs
            .iter()
            .map(|out| {
                let upstream = if out.mirror_primary {
                    primary_total
                } else {
                    fed(out)
                };
                upstream.saturating_add(own(out))
            })
            .max()
            .unwrap_or(0)
    }
}
