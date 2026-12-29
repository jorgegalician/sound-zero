//! When to try opening the output again after it failed or fell back.
//! Thread: Main thread only.

use super::LiveController;
use crate::CoreAudioError;
use crate::graph_compiler::format_controller_error;
use std::time::{Duration, Instant};

/// Doubles the wait after each failed open (1, 2, 4, 8 s): an attempt can block Main for seconds
/// when the driver does not reply. Any device-list change starts again at 1 s.
#[derive(Debug, Default)]
pub(super) struct RetryBackoff {
    failures: u32,
    generation: u64,
}

impl RetryBackoff {
    pub(super) fn record(&mut self, opened: bool) {
        self.failures = if opened {
            0
        } else {
            self.failures.saturating_add(1)
        };
    }

    pub(super) fn note_devices(&mut self, generation: u64) {
        if generation != self.generation {
            self.generation = generation;
            self.failures = 0;
        }
    }

    pub(super) fn delay(&self) -> Duration {
        Duration::from_secs(1 << self.failures.saturating_sub(1).min(3))
    }
}

impl LiveController {
    /// Every attempt to open the output ends here, whether a command or a retry started it, so the
    /// error shows while the output is down and goes away as soon as a retry succeeds.
    pub(super) fn record_open(&mut self, opened: &Result<(), CoreAudioError>) {
        self.retry.record(opened.is_ok());
        self.last_error = opened.as_ref().err().map(format_controller_error);
    }

    /// Why the output is not open, if the last attempt failed.
    pub fn output_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    // A headset can get its output channels back without a device-list event. Stream listeners
    // follow the active fallback, so probe only the pending UID at the retry cadence.
    pub(super) fn retry_due(&mut self, now: Instant, playable: impl FnOnce(&str) -> bool) -> bool {
        if self.sleeping
            || self.state.consent != sz_model::ConsentState::Granted
            || self
                .last_reconcile_attempt
                .is_some_and(|t| now.duration_since(t) < self.retry.delay())
        {
            return false;
        }
        let Some(active) = &self.active_uid else {
            return true;
        };
        let Some(selected) = &self.state.selected_device_uid else {
            return false;
        };
        if active == selected {
            return false;
        }
        self.last_reconcile_attempt = Some(now);
        playable(selected.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_pool::PluginPool;
    use std::sync::Arc;
    use sz_engine::OutputFeed;
    use sz_model::reducer::{Event, reduce};
    use sz_model::{AppState, ChainOwner, DeviceUid, InputId, OutputId, PluginSlot};
    use sz_protocol::{BufferFrames, RouteGain, SampleRate};

    fn controller(tag: &str, state: AppState) -> LiveController {
        let dir = std::env::temp_dir().join(format!("sound-zero-{tag}-{}", std::process::id()));
        LiveController::new_with_data_dir(state, false, dir)
    }

    #[test]
    fn failed_opens_back_off_and_a_device_change_retries_soon() {
        let mut state = AppState::initial();
        state.consent = sz_model::ConsentState::Granted;
        let mut ctrl = controller("backoff", state);
        let t0 = Instant::now();
        ctrl.last_reconcile_attempt = Some(t0);
        for secs in [1, 2, 4, 8, 8] {
            ctrl.retry.record(false);
            let due = Duration::from_secs(secs);
            assert!(!ctrl.retry_due(t0 + due.saturating_sub(Duration::from_millis(1)), |_| true));
            assert!(ctrl.retry_due(t0 + due, |_| true));
        }
        ctrl.retry.note_devices(7);
        assert_eq!(ctrl.retry.delay(), Duration::from_secs(1));
    }

    #[test]
    fn device_that_will_not_open_keeps_loaded_plugins() -> Result<(), sz_model::DomainError> {
        // Apple's AULowpass ships with macOS.
        let slot = PluginSlot {
            plugin_id: "au:61756678:6c706173:6170706c".to_owned(),
            display_name: "AULowpass".to_owned(),
            nickname: None,
            format: sz_model::PluginFormat::AudioUnit,
            status: sz_model::PluginSlotStatus::Healthy,
            bundle_path: None,
            state_b64: None,
        };
        let mut state = AppState::initial();
        if let Some(out) = state.outputs.first_mut() {
            out.chain.push(slot);
        }
        let mut ctrl = controller("open-fails", state);
        let rate = SampleRate::HZ_48000;
        let _ = LiveController::compile_graph(&ctrl.state, &mut ctrl.plugins, rate);
        let owner = ChainOwner::Output(OutputId::primary());
        let live = |pool: &PluginPool| pool.get_live(&owner, 0);
        let before = live(&ctrl.plugins);
        assert!(before.is_some());

        let missing = DeviceUid::new("no-such-device")?;
        assert_eq!(
            ctrl.open_device(&missing, rate, BufferFrames::F64, &[]),
            Err(crate::CoreAudioError::DeviceNotFound)
        );
        ctrl.record_open(&Err(CoreAudioError::DeviceNotFound));
        assert!(ctrl.output_error().is_some());
        ctrl.record_open(&Ok(()));
        assert_eq!(ctrl.output_error(), None, "a successful retry clears it");
        let after = live(&ctrl.plugins);
        assert!(
            before.zip(after).is_some_and(|(a, b)| Arc::ptr_eq(&a, &b)),
            "a failed open must not reload plug-ins"
        );
        Ok(())
    }

    #[test]
    fn route_gain_reaches_the_running_graph_without_a_rebuild() -> Result<(), sz_model::DomainError>
    {
        let mut ctrl = controller("live-gain", AppState::initial());
        let (graph, _, routes) =
            LiveController::compile_graph(&ctrl.state, &mut ctrl.plugins, SampleRate::HZ_48000);
        ctrl.routes = routes;
        let (next, _) = reduce(
            &ctrl.state,
            Event::SetRouteGain {
                output_id: OutputId::primary(),
                input_id: InputId::system(),
                gain: RouteGain::Muted,
            },
        )?;
        ctrl.set_state_without_rebuild(next);
        let Some(OutputFeed::Inputs(feeds)) = graph.outputs.first().map(|o| &o.feed) else {
            return Err(sz_model::DomainError::UnknownOutput("primary".to_owned()));
        };
        assert_eq!(
            feeds.first().map(|f| f.target().get().to_bits()),
            Some(0.0_f32.to_bits())
        );
        Ok(())
    }
}
