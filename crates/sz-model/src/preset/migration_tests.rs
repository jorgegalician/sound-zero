//! Legacy chain-only preset migration, duplicate, upgrade, and validation tests.

use crate::PresetData;
use crate::reducer::{Event, reduce};
use crate::storage::{deserialize_and_migrate, serialize_state};
use crate::*;

#[test]
#[allow(clippy::too_many_lines)]
fn legacy_chain_preset_migrates_cleanly_applies_chain_only_duplicates_and_upgrades_on_resave()
-> Result<(), DomainError> {
    let legacy_json = r#"{
      "schema_version": 1,
      "consent": "Granted",
      "selected_device_uid": "BabyfaceProFS",
      "fallback_device_uid": null,
      "sample_rate": 48000,
      "buffer_frames": 64,
      "global_bypass": false,
      "inputs": [
        { "id": "system", "name": "System Audio", "kind": "System", "chain": [] }
      ],
      "outputs": [
        {
          "id": "primary",
          "name": "Primary",
          "channels": 0,
          "is_primary": true,
          "bypassed": false,
          "sources": ["system"],
          "chain": []
        },
        {
          "id": "out-analyzer",
          "name": "Analyzer",
          "channels": 4,
          "is_primary": false,
          "bypassed": false,
          "sources": ["system"],
          "chain": []
        }
      ],
      "presets": [
        {
          "name": "HD650",
          "slots": [
            {
              "plugin_id": "au:eq",
              "display_name": "Pro-Q 4",
              "format": "AudioUnit",
              "status": "Healthy",
              "state_b64": "cafe"
            }
          ]
        },
        { "name": "Default", "slots": [] }
      ],
      "blocked_plugin_ids": []
    }"#;

    let mut state = deserialize_and_migrate(legacy_json)
        .map_err(|_| DomainError::EmptyIdentifier("migrate"))?;
    assert_eq!(state.presets.len(), 2);
    assert!(state.presets.first().is_some_and(ChainPreset::is_legacy));

    // Applying legacy HD650 replaces Primary's chain while preserving Analyzer, device, and buffer.
    (state, _) = reduce(
        &state,
        Event::ApplyPreset {
            preset_name: "HD650".to_owned(),
            output_id: OutputId::primary(),
            connected_devices: None,
            active_device_uid: None,
        },
    )?;
    assert_eq!(state.outputs.len(), 2);
    assert_eq!(state.outputs.first().map(|o| o.chain.len()), Some(1));
    assert_eq!(
        state.selected_device_uid.as_ref().map(DeviceUid::as_str),
        Some("BabyfaceProFS")
    );

    // Duplicating a legacy preset preserves legacy format; duplicating a full preset preserves full config.
    (state, _) = reduce(
        &state,
        Event::DuplicatePreset {
            source_name: "HD650".to_owned(),
            new_name: "HD650 copy".to_owned(),
        },
    )?;
    assert!(
        state
            .presets
            .iter()
            .find(|p| p.name == "HD650 copy")
            .is_some_and(ChainPreset::is_legacy)
    );

    // Saving over HD650 upgrades it in-place to a full-config preset without changing its index.
    let upgraded = ChainPreset::from_state("HD650", &state);
    (state, _) = reduce(&state, Event::SavePreset(upgraded))?;
    assert_eq!(
        state.presets.first().map(|p| p.name.as_str()),
        Some("HD650")
    );
    assert!(
        state
            .presets
            .first()
            .is_some_and(|p| matches!(p.data, PresetData::Full(_)))
    );

    // Duplicating the upgraded full preset copies the full config.
    (state, _) = reduce(
        &state,
        Event::DuplicatePreset {
            source_name: "HD650".to_owned(),
            new_name: "HD650 full copy".to_owned(),
        },
    )?;
    assert_eq!(
        state
            .presets
            .iter()
            .find(|p| p.name == "HD650 full copy")
            .and_then(ChainPreset::config),
        state.presets.first().and_then(ChainPreset::config)
    );

    // Roundtrip JSON serialization preserves both full-config and legacy presets cleanly.
    let serialized = serialize_state(&state).map_err(|_| DomainError::EmptyIdentifier("ser"))?;
    let reparsed =
        deserialize_and_migrate(&serialized).map_err(|_| DomainError::EmptyIdentifier("de"))?;
    assert_eq!(reparsed, state);
    Ok(())
}

#[test]
fn invalid_preset_config_is_rejected_by_validation_and_deserialization() {
    let invalid_overlap = r#"{
      "schema_version": 1,
      "consent": "Unclaimed",
      "selected_device_uid": null,
      "fallback_device_uid": null,
      "sample_rate": 48000,
      "buffer_frames": 64,
      "global_bypass": false,
      "inputs": [
        { "id": "system", "name": "System Audio", "kind": "System", "chain": [] }
      ],
      "outputs": [
        {
          "id": "primary", "name": "Primary", "channels": 0, "is_primary": true,
          "bypassed": false, "sources": ["system"], "chain": []
        }
      ],
      "presets": [
        {
          "name": "Corrupt",
          "config": {
            "buffer_frames": 64,
            "global_bypass": false,
            "inputs": [
              { "id": "system", "name": "System Audio", "kind": "System", "chain": [] }
            ],
            "outputs": [
              {
                "id": "primary", "name": "Primary", "channels": 0, "is_primary": true,
                "bypassed": false, "sources": ["system"], "chain": []
              },
              {
                "id": "bad", "name": "Overlap", "channels": 0, "is_primary": false,
                "bypassed": false, "sources": ["system"], "chain": []
              }
            ]
          }
        }
      ],
      "blocked_plugin_ids": []
    }"#;
    let err = deserialize_and_migrate(invalid_overlap);
    assert!(
        matches!(
            err,
            Err(crate::storage::StorageError::Domain(
                DomainError::OverlappingOutputChannels { .. }
            ))
        ),
        "expected overlapping channel rejection, got {err:?}"
    );
}
