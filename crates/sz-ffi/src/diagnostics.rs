//! Shareable callback history. JSON and state filtering run on the control thread only.
use serde_json::{Value, json};
use sz_coreaudio::controller::incidents::{Incident, IncidentHistory};
use sz_model::AppState;

pub(crate) fn report_state(state: &AppState) -> AppState {
    // Don't query live plug-ins during playback or put opaque state in a support report.
    let mut report = state.clone();
    for slots in report
        .inputs
        .iter_mut()
        .map(|n| &mut n.chain)
        .chain(report.outputs.iter_mut().map(|n| &mut n.chain))
    {
        for slot in slots {
            slot.bundle_path = None;
            slot.state_b64 = None;
        }
    }
    for preset in &mut report.presets {
        preset.strip_private_plugin_data();
    }
    report
}

fn incident(i: &Incident) -> Value {
    let e = &i.event;
    let valid = e.invalid_output == 0;
    let running = valid && e.running != 0;
    json!({
        "unix_us": i.unix_us,
        "session_id": i.session_id,
        "device_uid": i.device_uid,
        "sample_rate": i.sample_rate,
        "buffer_frames": i.buffer_frames,
        "callback": e.callback,
        "output_sample": valid.then_some(e.output_sample),
        "frames": e.frames,
        "writer_frames": running.then_some(e.writer_frames),
        "valid_start": running.then_some(e.valid_start),
        "write_end": running.then_some(e.write_end),
        "writer_advance_frames": (running && e.writer_continuous != 0).then_some(e.writer_advance_frames),
        "entry_interval_us": (e.entry_interval_us != 0).then_some(e.entry_interval_us),
        "preroll_frames": running.then_some(e.preroll_frames),
        "driver_io_running": valid.then_some(running),
        "settling": running && e.settling != 0,
        "applied_safety_frames": valid.then_some(e.applied_safety),
        "requested_safety_frames": valid.then_some(e.requested_safety),
        "margin_frames": running.then_some(e.margin_frames),
        "missing_frames": e.missing_frames,
        "ring_epoch": valid.then_some(e.ring_epoch),
        "read_invalidated": running && e.invalidated != 0,
        "invalid_output": !valid,
        "output_gap_frames": e.output_gap_frames,
        "render_us": valid.then_some(e.render_us),
        "slack_us": valid.then_some(e.slack_us),
        "render_overrun": e.render_overrun != 0,
        "deadline_miss": e.deadline_miss != 0,
        "hardware_overloads": e.hardware_overloads,
        "virtual_overloads": (e.virtual_overloads != u64::MAX).then_some(e.virtual_overloads),
        "clock_resets": e.clock_resets,
        "clock_restarted": e.clock_restarted != 0,
    })
}

pub(crate) fn timeline(history: &IncidentHistory) -> Value {
    json!({
        "dropped": history.dropped,
        "evicted": history.evicted,
        "events": history.recent.iter().map(incident).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sz_coreaudio::controller::incidents::CallbackEvent;
    use sz_model::{ChainPreset, PluginFormat, PluginSlot, PluginSlotStatus};

    #[test]
    fn report_distinguishes_source_shortfall_from_output_overload() {
        let mut history = IncidentHistory::default();
        let mut i = Incident {
            unix_us: 123,
            session_id: 7,
            sample_rate: 48000.0,
            buffer_frames: 64,
            device_uid: None,
            event: CallbackEvent::default(),
        };
        i.event.running = 1;
        i.event.margin_frames = -2;
        i.event.missing_frames = 2;
        i.event.slack_us = 541;
        history.recent.push_back(i.clone());
        i.event.margin_frames = 64;
        i.event.missing_frames = 0;
        i.event.slack_us = -101;
        i.event.hardware_overloads = 1;
        i.event.deadline_miss = 1;
        history.recent.push_back(i);
        let report = timeline(&history);
        assert_eq!(report.pointer("/events/0/margin_frames"), Some(&json!(-2)));
        assert_eq!(
            report.pointer("/events/0/deadline_miss"),
            Some(&json!(false))
        );
        assert_eq!(report.pointer("/events/1/slack_us"), Some(&json!(-101)));
        assert_eq!(
            report.pointer("/events/1/hardware_overloads"),
            Some(&json!(1))
        );
        assert_eq!(report, timeline(&history));
    }

    #[test]
    fn support_report_omits_plugin_blobs_and_paths_without_changing_settings() {
        let mut state = AppState::initial();
        let slot = PluginSlot {
            plugin_id: "id".into(),
            display_name: "Compressor".into(),
            nickname: None,
            format: PluginFormat::AudioUnit,
            status: PluginSlotStatus::Healthy,
            bundle_path: Some("private-path".into()),
            state_b64: Some("private-state".into()),
        };
        for (_, slots) in state.chains_mut() {
            slots.push(slot.clone());
        }
        state
            .presets
            .push(ChainPreset::legacy_chain("legacy-test", vec![slot]));
        state
            .presets
            .push(ChainPreset::from_state("full-test", &state));
        let exported = json!(report_state(&state)).to_string();
        assert!(exported.contains("Compressor"));
        assert!(!exported.contains("private-"));
        assert!(json!(state).to_string().contains("private-state"));
    }
}
