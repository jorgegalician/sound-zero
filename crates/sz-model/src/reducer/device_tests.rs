use super::{Event, reduce};
use crate::device_preset::REPLACED_PRESET;
use crate::{
    AppState, ChainOwner, ChainPreset, DeviceAssignment, DevicePreset, DeviceUid, DomainError,
    InputId, OutputId, PluginFormat, PluginSlot, PluginSlotStatus,
};
use sz_protocol::{ChannelPair, RouteGain};

fn apply(state: &mut AppState, event: Event) -> Result<(), DomainError> {
    *state = reduce(state, event)?.0;
    Ok(())
}

fn uid(name: &str) -> Result<DeviceUid, DomainError> {
    DeviceUid::new(name)
}

fn opening(state: &mut AppState, device: &str) -> Result<(), DomainError> {
    let device_uid = uid(device)?;
    apply(state, Event::WorldDeviceOpening { device_uid })
}

fn assign(state: &mut AppState, device: &str, preset: DevicePreset) -> Result<(), DomainError> {
    let assignment = Some(DeviceAssignment {
        preset,
        device_name: device.to_owned(),
    });
    let device_uid = uid(device)?;
    apply(
        state,
        Event::SetDevicePreset {
            device_uid,
            assignment,
        },
    )
}

fn add_plugin(state: &mut AppState, id: &str) -> Result<(), DomainError> {
    let slot = PluginSlot {
        plugin_id: id.to_owned(),
        display_name: id.to_owned(),
        nickname: None,
        format: PluginFormat::AudioUnit,
        status: PluginSlotStatus::Healthy,
        bundle_path: None,
        state_b64: None,
    };
    let owner = ChainOwner::Output(OutputId::primary());
    apply(state, Event::AddPluginSlot { owner, slot })
}

fn main_chain(state: &AppState) -> Vec<&str> {
    let main = state.chain(&ChainOwner::Output(OutputId::primary()));
    main.into_iter()
        .flatten()
        .map(|s| s.plugin_id.as_str())
        .collect()
}

fn load(state: &mut AppState, name: &str) -> Result<(), DomainError> {
    apply(
        state,
        Event::ApplyPreset {
            preset_name: name.to_owned(),
            output_id: OutputId::primary(),
            connected_devices: None,
            active_device_uid: state.last_device.clone(),
        },
    )
}

/// Playing on "Babyface" with presets "HD650" (its automatic one) and "Monitors".
fn on_babyface() -> Result<AppState, DomainError> {
    let mut s = AppState::initial();
    let device_uid = uid("Babyface")?;
    apply(&mut s, Event::GrantSystemAudioConsent { device_uid })?;
    opening(&mut s, "Babyface")?;
    let monitors = ChainPreset::from_state("Monitors", &s);
    apply(&mut s, Event::SavePreset(monitors))?;
    add_plugin(&mut s, "headphone-eq")?;
    let hd650 = ChainPreset::from_state("HD650", &s);
    apply(&mut s, Event::SavePreset(hd650))?;
    assign(&mut s, "Babyface", DevicePreset::Saved("HD650".to_owned()))?;
    Ok(s)
}

#[test]
fn a_stand_in_output_loads_its_preset_and_the_chosen_device_gets_its_own_back()
-> Result<(), DomainError> {
    let mut s = on_babyface()?;
    assign(&mut s, "Speakers", DevicePreset::Default)?;
    opening(&mut s, "Speakers")?;
    assert!(main_chain(&s).is_empty(), "no headphone EQ on the speakers");
    assert_eq!(s.selected_device_uid, Some(uid("Babyface")?));
    opening(&mut s, "Babyface")?;
    assert_eq!(main_chain(&s), ["headphone-eq"]);

    // A device without a preset keeps what is playing.
    opening(&mut s, "Display")?;
    assert_eq!(main_chain(&s), ["headphone-eq"]);
    Ok(())
}

#[test]
fn reopening_the_same_device_keeps_the_preset_loaded_by_hand() -> Result<(), DomainError> {
    let mut s = on_babyface()?;
    load(&mut s, "Monitors")?;
    opening(&mut s, "Babyface")?;
    assert_eq!(main_chain(&s), [""; 0]);

    // The same after quitting and starting again.
    let saved =
        crate::storage::serialize_state(&s).map_err(|_| DomainError::EmptyIdentifier("s"))?;
    let mut s = crate::storage::deserialize_and_migrate(&saved)
        .map_err(|_| DomainError::EmptyIdentifier("s"))?;
    opening(&mut s, "Babyface")?;
    assert_eq!(main_chain(&s), [""; 0]);
    Ok(())
}

#[test]
fn a_preset_the_user_loads_wins_over_the_automatic_one() -> Result<(), DomainError> {
    let mut s = on_babyface()?;
    let device_uid = uid("AirPods")?;
    apply(&mut s, Event::SelectDevice { device_uid })?;
    opening(&mut s, "AirPods")?;
    load(&mut s, "Monitors")?;
    opening(&mut s, "Babyface")?;
    assert!(
        main_chain(&s).is_empty(),
        "Monitors was asked for, not HD650"
    );

    // Choosing the device by hand afterwards is automatic again.
    for device in ["AirPods", "Babyface"] {
        let device_uid = uid(device)?;
        apply(&mut s, Event::SelectDevice { device_uid })?;
        opening(&mut s, device)?;
    }
    assert_eq!(main_chain(&s), ["headphone-eq"]);
    Ok(())
}

#[test]
fn an_automatic_change_keeps_unsaved_work_in_one_preset() -> Result<(), DomainError> {
    let mut s = on_babyface()?;
    assign(&mut s, "Speakers", DevicePreset::Default)?;
    let kept = |s: &AppState| {
        let preset = s.presets.iter().find(|p| p.name == REPLACED_PRESET);
        preset.map(|p| p.primary_slots().len())
    };
    // Everything is saved in HD650.
    let mut clean = s.clone();
    opening(&mut clean, "Speakers")?;
    assert_eq!(kept(&clean), None);

    add_plugin(&mut s, "limiter")?;
    opening(&mut s, "Speakers")?;
    assert_eq!(kept(&s), Some(2));
    Ok(())
}

#[test]
fn deleting_a_preset_frees_its_devices_and_unknown_presets_are_refused() -> Result<(), DomainError>
{
    let mut s = on_babyface()?;
    let missing = DevicePreset::Saved("Gone".to_owned());
    assert_eq!(
        assign(&mut s, "Speakers", missing),
        Err(DomainError::UnknownPreset("Gone".to_owned()))
    );
    let name = "HD650".to_owned();
    apply(&mut s, Event::DeletePreset { name })?;
    assert!(s.device_presets.is_empty());
    Ok(())
}

#[test]
fn a_disarmed_input_is_silent_everywhere_and_no_preset_opens_it() -> Result<(), DomainError> {
    let mut s = on_babyface()?;
    let mic = InputId::new("mic")?;
    let add = |id: InputId, channels| Event::AddHardwareInput {
        id,
        name: "Mic".to_owned(),
        device: None,
        channels,
    };
    apply(&mut s, add(mic.clone(), ChannelPair::PAIR_1_2))?;
    let connect = Event::SetOutputSource {
        output_id: OutputId::primary(),
        input_id: mic.clone(),
        enabled: true,
    };
    apply(&mut s, connect)?;
    let with_mic = ChainPreset::from_state("With mic", &s);
    apply(&mut s, Event::SavePreset(with_mic))?;
    let arm = |input_id: &InputId, armed| Event::SetInputArmed {
        input_id: input_id.clone(),
        armed,
    };
    let heard = |s: &AppState| s.outputs.first().and_then(|o| s.heard_gain(o, &mic));
    apply(&mut s, arm(&mic, false))?;
    assert_eq!(heard(&s), Some(RouteGain::Muted));

    // Away to a setup without the microphone and back.
    load(&mut s, "HD650")?;
    assert_eq!(heard(&s), None);
    load(&mut s, "With mic")?;
    assert_eq!(heard(&s), Some(RouteGain::Muted));

    // It stays disarmed on another pair, and arming restores the route's own gain.
    let to_3_4 = Event::SetInputChannels {
        input_id: mic.clone(),
        channels: ChannelPair::PAIR_3_4,
    };
    apply(&mut s, to_3_4)?;
    assert!(!s.is_input_armed(&mic));
    apply(&mut s, arm(&mic, true))?;
    assert_eq!(heard(&s), Some(RouteGain::UNITY));
    assert_eq!(
        reduce(&s, arm(&InputId::system(), false)).map(|_| ()),
        Err(DomainError::HardwareInputOnly)
    );
    Ok(())
}
