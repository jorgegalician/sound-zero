use super::*;
use sz_protocol::BufferFrames;

type Res = Result<(), String>;

fn dir(name: &str) -> Result<PathBuf, String> {
    let d = PathBuf::from(format!("/tmp/sz-set-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

fn with_buffer(b: BufferFrames) -> AppState {
    let mut s = AppState::initial();
    s.buffer_frames = b;
    s
}

fn damaged_copies(d: &Path) -> Result<Vec<Vec<u8>>, String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(d).map_err(|e| e.to_string())? {
        let p = entry.map_err(|e| e.to_string())?.path();
        if p.to_string_lossy().contains("state.damaged-") {
            found.push(fs::read(p).map_err(|e| e.to_string())?);
        }
    }
    Ok(found)
}

#[test]
fn damaged_file_restores_the_previous_save_and_saving_works_again() -> Res {
    // Truncated, empty, not text, and well-formed JSON that is not valid settings.
    let samples: [&[u8]; 4] = [b"{", b"", &[0xff, 0x00], br#"{"schema_version":1}"#];
    for (i, raw) in samples.into_iter().enumerate() {
        let d = dir(&format!("restore{i}"))?;
        persist_state(&d, &with_buffer(BufferFrames::F128))?;
        persist_state(&d, &with_buffer(BufferFrames::F256))?;
        fs::write(d.join(FILE), raw).map_err(|e| e.to_string())?;

        let (state, message) = load_or_recover(&d);
        assert_eq!(state.buffer_frames, BufferFrames::F128, "sample {i}");
        assert!(message.is_some_and(|m| m.contains("previous save was restored")));
        assert_eq!(
            damaged_copies(&d)?,
            vec![raw.to_vec()],
            "original bytes kept"
        );

        // Recovery is already on disk, and later saves are not blocked.
        assert_eq!(load_or_recover(&d), (state, None));
        persist_state(&d, &with_buffer(BufferFrames::F64))?;
        assert_eq!(load_or_recover(&d).0.buffer_frames, BufferFrames::F64);
        let _ = fs::remove_dir_all(&d);
    }
    Ok(())
}

#[test]
fn damaged_file_without_a_usable_backup_starts_from_defaults() -> Res {
    let d = dir("defaults")?;
    fs::write(d.join(FILE), "{").map_err(|e| e.to_string())?;
    fs::write(d.join(BACKUP), "{").map_err(|e| e.to_string())?;
    let (state, message) = load_or_recover(&d);
    assert_eq!(state, AppState::initial());
    assert!(message.is_some_and(|m| m.contains("default settings")));
    assert_eq!(damaged_copies(&d)?.len(), 1);
    let _ = fs::remove_dir_all(&d);
    Ok(())
}

#[test]
fn settings_from_a_newer_version_are_never_replaced() -> Res {
    let d = dir("newer")?;
    let raw = r#"{"schema_version":99999}"#;
    fs::write(d.join(FILE), raw).map_err(|e| e.to_string())?;
    let (_, message) = load_or_recover(&d);
    assert!(message.is_some_and(|m| m.contains("newer version")));
    assert!(persist_state(&d, &AppState::initial()).is_err());
    assert_eq!(fs::read_to_string(d.join(FILE)).ok().as_deref(), Some(raw));
    let _ = fs::remove_dir_all(&d);
    Ok(())
}

#[test]
fn saving_unchanged_settings_keeps_the_older_backup() -> Res {
    let d = dir("same")?;
    persist_state(&d, &with_buffer(BufferFrames::F128))?;
    for _ in 0..3 {
        persist_state(&d, &with_buffer(BufferFrames::F256))?;
    }
    let backup = inspect(&d.join(BACKUP))?;
    assert!(
        matches!(backup, OnDisk::Good { state, .. } if state.buffer_frames == BufferFrames::F128)
    );
    let names = fs::read_dir(&d).map_err(|e| e.to_string())?.count();
    assert_eq!(names, 2, "no temporary files left behind");
    let _ = fs::remove_dir_all(&d);
    Ok(())
}

#[test]
fn launch_reports_the_damage_until_the_panel_closes() -> Res {
    let d = dir("launch")?;
    fs::write(d.join(FILE), "{").map_err(|e| e.to_string())?;
    let mut app = crate::start_live_app(d.clone(), d.join("control.sock"))
        .ok_or_else(|| "app must start with damaged settings".to_owned())?;
    let notice = app.ui_sync.storage_error.clone();
    assert!(notice.is_some_and(|m| m.starts_with("Settings file was damaged")));
    // Closing the panel sends this; by then the user has seen the notice.
    crate::dispatch(&mut app, crate::UiCommand::PersistLiveState)?;
    assert_eq!(app.ui_sync.storage_error, None);
    drop(app);
    let _ = fs::remove_dir_all(&d);
    Ok(())
}

#[test]
fn change_is_saved_even_when_the_output_does_not_open() -> Res {
    let d = dir("open-fails")?;
    let ctrl = sz_coreaudio::controller::LiveController::new_with_data_dir(
        with_buffer(BufferFrames::F256),
        false,
        d.clone(),
    );
    let failed = Err(sz_coreaudio::CoreAudioError::DeviceNotFound);
    assert_eq!(
        crate::commands::save_then_report(&ctrl, false, failed),
        Err("Selected audio device is not connected.".to_owned())
    );
    assert_eq!(load_or_recover(&d).0.buffer_frames, BufferFrames::F256);
    let _ = fs::remove_dir_all(&d);
    Ok(())
}
