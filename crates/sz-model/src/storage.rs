//! Versioned JSON persistence and schema migrations (Invariant I6).
//! Thread: Main/Worker thread (pure string parsing/serialization — caller owns disk I/O).

use crate::{AppState, CURRENT_SCHEMA_VERSION, DomainError};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageError {
    Parse(String),
    UnsupportedSchema(u32),
    Domain(DomainError),
}

pub fn serialize_state(state: &AppState) -> Result<String, StorageError> {
    state.validate().map_err(StorageError::Domain)?;
    serde_json::to_string_pretty(state).map_err(|e| StorageError::Parse(e.to_string()))
}

/// Deserializes and migrates any supported schema version into `CURRENT_SCHEMA_VERSION`.
pub fn deserialize_and_migrate(raw_json: &str) -> Result<AppState, StorageError> {
    let mut val: Value =
        serde_json::from_str(raw_json).map_err(|e| StorageError::Parse(e.to_string()))?;

    let version = val
        .get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);

    match version {
        CURRENT_SCHEMA_VERSION => {}
        0 => {
            // Hypothetical v0 pre-release fixture migration hook (kept tested as schema contract).
            if let Some(obj) = val.as_object_mut() {
                obj.insert(
                    "schema_version".to_owned(),
                    Value::from(CURRENT_SCHEMA_VERSION),
                );
            }
        }
        other => return Err(StorageError::UnsupportedSchema(other)),
    }

    let state: AppState =
        serde_json::from_value(val).map_err(|e| StorageError::Parse(e.to_string()))?;
    state.validate().map_err(StorageError::Domain)?;
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_state_roundtrips_and_matches_golden_snapshot() {
        let initial = AppState::initial();
        let json = serialize_state(&initial);
        assert!(json.is_ok());
        if let Ok(text) = json {
            let parsed = deserialize_and_migrate(&text);
            assert_eq!(parsed, Ok(initial));
            insta::assert_snapshot!("initial_state_v1", text);
        }
    }

    #[test]
    fn legacy_v1_state_migrates_connected_routes_to_unity_and_preserves_default_named_preset() {
        let legacy = r#"{
          "schema_version": 1,
          "consent": "Granted",
          "selected_device_uid": "dev-1",
          "fallback_device_uid": null,
          "sample_rate": 48000,
          "buffer_frames": 64,
          "global_bypass": false,
          "inputs": [
            { "id": "system", "name": "System Audio", "kind": "System", "chain": [] },
            { "id": "in-1", "name": "Synth", "kind": { "Hardware": { "channels": 2 } }, "chain": [] }
          ],
          "outputs": [
            {
              "id": "primary",
              "name": "Primary",
              "channels": 0,
              "is_primary": true,
              "bypassed": false,
              "sources": ["system", "in-1"],
              "chain": []
            }
          ],
          "presets": [
            { "name": "Default", "slots": [] }
          ],
          "blocked_plugin_ids": []
        }"#;
        let state = deserialize_and_migrate(legacy);
        assert!(
            state.is_ok(),
            "legacy state must migrate cleanly: {state:?}"
        );
        if let Ok(state) = state {
            let primary = state.outputs.first();
            assert_eq!(
                primary.and_then(|o| o.route_gain(&crate::InputId::system())),
                Some(sz_protocol::RouteGain::UNITY)
            );
            assert_eq!(
                primary.and_then(|o| o.route_gain(&crate::InputId::new("in-1").ok()?)),
                Some(sz_protocol::RouteGain::UNITY)
            );
            assert_eq!(
                primary.map(|o| o.monitor_mode),
                Some(sz_protocol::MonitorMode::Stereo)
            );
            assert_eq!(state.presets.len(), 1);
            assert_eq!(
                state.presets.first().map(|p| p.name.as_str()),
                Some("Default")
            );
        }
    }
}
