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
            // A file without a version has the version 1 layout.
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
    fn initial_state_roundtrips_and_matches_golden_snapshot() -> Result<(), StorageError> {
        let initial = AppState::initial();
        let text = serialize_state(&initial)?;
        assert_eq!(deserialize_and_migrate(&text)?, initial);
        insta::assert_snapshot!("initial_state_v1", text);
        Ok(())
    }

    #[test]
    fn a_file_without_a_version_loads_and_a_newer_one_is_refused() -> Result<(), StorageError> {
        let text = serialize_state(&AppState::initial())?;
        let version = format!("\"schema_version\": {CURRENT_SCHEMA_VERSION},");
        let unversioned = text.replace(&version, "");
        assert_ne!(unversioned, text);
        assert_eq!(deserialize_and_migrate(&unversioned)?, AppState::initial());

        let newer = text.replace(&version, "\"schema_version\": 99,");
        assert_eq!(
            deserialize_and_migrate(&newer),
            Err(StorageError::UnsupportedSchema(99))
        );
        Ok(())
    }

    #[test]
    fn legacy_v1_state_migrates_connected_routes_to_unity_and_preserves_default_named_preset()
    -> Result<(), StorageError> {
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
        let state = deserialize_and_migrate(legacy)?;
        let primary = state.outputs.first();
        for id in ["system", "in-1"] {
            let id = crate::InputId::new(id).map_err(StorageError::Domain)?;
            assert_eq!(
                primary.and_then(|o| o.route_gain(&id)),
                Some(sz_protocol::RouteGain::UNITY)
            );
        }
        assert_eq!(
            primary.map(|o| o.monitor_mode),
            Some(sz_protocol::MonitorMode::Stereo)
        );
        let names: Vec<_> = state.presets.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Default"]);
        Ok(())
    }
}
