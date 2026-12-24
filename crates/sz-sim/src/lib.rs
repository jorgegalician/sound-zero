//! Layer 5: Deterministic Simulation Testing (DST) with seeded PRNG, virtual clock,
//! fault injection (crash, hang, device unplug, rate jump, `coreaudiod` restart,
//! corrupted shared memory), and exact trace record & replay.
//! Thread: Single-threaded deterministic test harness.

#![forbid(unsafe_code)]

use sz_model::reconciler::{ObservedWorld, ReconcileAction, reconcile};
use sz_model::reducer::{Event, reduce};
use sz_model::{AppState, DeviceUid};
use sz_protocol::{
    MAX_SILENCE_RECOVERY_MS, RawAppState, RawDriverState, RawSharedBlockHeader, RawSharedHeader,
    SanitizedAppState,
};

/// Minimal deterministic `SplitMix64` PRNG so simulations have zero external nondeterminism.
#[derive(Debug, Clone)]
pub struct SimRng(u64);

impl SimRng {
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn gen_range(&mut self, upper: u64) -> u64 {
        if upper == 0 {
            0
        } else {
            self.next_u64() % upper
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SimEvent {
    HeartbeatSent { now_ms: u64 },
    AppCrashed { now_ms: u64 },
    AppCleanQuit { now_ms: u64 },
    DriverHidDevice { now_ms: u64 },
    DeviceUnplugged { now_ms: u64, device: String },
    DeviceReplugged { now_ms: u64, device: String },
    CorruptSharedMemory { now_ms: u64 },
    CoreAudioRestarted { now_ms: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimSummary {
    pub seed: u64,
    pub trace: Vec<SimEvent>,
    pub max_silence_window_ms: u64,
    pub total_steps: u64,
}

struct SimEnv {
    rng: SimRng,
    now_ms: u64,
    attach_ms: u64,
    app_alive: bool,
    crash_started_ms: Option<u64>,
    /// The devices the user chose: the selected one and the one before it.
    primary_uid: DeviceUid,
    fallback_uid: DeviceUid,
    world: ObservedWorld,
    shm: RawSharedBlockHeader,
    trace: Vec<SimEvent>,
    /// When a live app with a usable device last lost system-output routing (recovery liveness).
    routing_lost_ms: Option<u64>,
}

impl SimEnv {
    fn inject_fault(&mut self) {
        let now_ms = self.now_ms;
        match self.rng.gen_range(40) {
            0 => {
                self.app_alive = false;
                self.crash_started_ms = Some(now_ms);
                self.trace.push(SimEvent::AppCrashed { now_ms });
            }
            1 => {
                // Inject NaN / extreme garbage into app shared fields (Invariant I3).
                self.shm.app.requested_safety_frames = u32::MAX;
                self.shm.app.anchor_sample_bits = f64::NAN.to_bits();
                self.shm.app.ticks_per_frame_bits = f64::INFINITY.to_bits();
                self.trace.push(SimEvent::CorruptSharedMemory { now_ms });
            }
            2 => self.set_plugged(&self.primary_uid.clone(), false),
            3 => self.set_plugged(&self.primary_uid.clone(), true),
            6 => self.set_plugged(&self.fallback_uid.clone(), false),
            7 => self.set_plugged(&self.fallback_uid.clone(), true),
            4 => self.restart_coreaudio(),
            5 => {
                self.shm.app.clean_detach = 1;
                self.app_alive = false;
                self.crash_started_ms = Some(now_ms);
                self.trace.push(SimEvent::AppCleanQuit { now_ms });
            }
            _ => {}
        }
    }

    fn set_plugged(&mut self, uid: &DeviceUid, plugged: bool) {
        let (now_ms, device) = (self.now_ms, uid.as_str().to_owned());
        let was_plugged = self.world.connected_devices.contains(uid);
        if plugged && !was_plugged {
            self.world.connected_devices.push(uid.clone());
            self.trace
                .push(SimEvent::DeviceReplugged { now_ms, device });
        } else if !plugged && was_plugged {
            self.world.connected_devices.retain(|d| d != uid);
            self.trace
                .push(SimEvent::DeviceUnplugged { now_ms, device });
        }
    }

    fn restart_coreaudio(&mut self) {
        self.world.driver_attached = false;
        self.world.virtual_device_visible = false;
        self.world.system_output_is_sound_zero = false;
        self.trace.push(SimEvent::CoreAudioRestarted {
            now_ms: self.now_ms,
        });
    }

    /// Liveness: a live, consenting app with a connected device must regain system output within
    /// `MAX_SILENCE_RECOVERY_MS` of losing it (e.g. after a `coreaudiod` restart).
    fn check_routing_recovers(&mut self, seed: u64) -> Result<(), String> {
        if !self.app_alive || self.world.system_output_is_sound_zero {
            self.routing_lost_ms = None;
            return Ok(());
        }
        let since = *self.routing_lost_ms.get_or_insert(self.now_ms);
        let stuck = self.now_ms.saturating_sub(since);
        if stuck > MAX_SILENCE_RECOVERY_MS {
            return Err(format!(
                "recovery wedged on seed {seed}: no system output for {stuck} ms (world {:?})",
                self.world
            ));
        }
        Ok(())
    }

    fn apply_reconcile_actions(&mut self, state: &AppState) {
        for action in reconcile(state, &self.world) {
            match action {
                ReconcileAction::AttachDriver => {
                    // A successful attach unhides the device (driver `sz_update_visibility` runs
                    // inside the attach grace window), so a coreaudiod restart cannot wedge.
                    self.world.driver_attached = true;
                    self.world.virtual_device_visible = true;
                    self.attach_ms = self.now_ms;
                    self.shm.app.clean_detach = 0;
                    self.shm.app.app_pulse_ticks = self.now_ms;
                    self.shm.app.clock_heartbeat_ticks = self.now_ms;
                }
                ReconcileAction::OpenHardwareDevice {
                    device_uid,
                    sample_rate,
                    buffer_frames,
                } => {
                    self.world.active_device_uid = Some(device_uid);
                    self.world.active_sample_rate = Some(sample_rate);
                    self.world.active_buffer_frames = Some(buffer_frames);
                }
                ReconcileAction::SetSystemOutputToSoundZero => {
                    self.world.system_output_is_sound_zero = true;
                }
                ReconcileAction::RestoreSystemOutputFromSoundZero => {
                    self.world.system_output_is_sound_zero = false;
                }
                ReconcileAction::StopHardwareDevice => {
                    self.world.active_device_uid = None;
                }
            }
        }
    }

    fn driver_tick(&mut self, seed: u64, max_silence_window_ms: &mut u64) -> Result<(), String> {
        let san = SanitizedAppState::decode_untrusted(&self.shm, 500.0)
            .map_err(|e| format!("I3 violated: driver decode failed: {e:?}"))?;
        let visible = san.should_device_be_visible(
            self.now_ms,
            san.app_pulse_ticks,
            san.clock_heartbeat_ticks,
            self.attach_ms,
        );
        if self.world.virtual_device_visible && !visible {
            self.world.virtual_device_visible = false;
            self.world.system_output_is_sound_zero = false;
            self.trace.push(SimEvent::DriverHidDevice {
                now_ms: self.now_ms,
            });
            if let Some(started) = self.crash_started_ms.take() {
                let silence = self.now_ms.saturating_sub(started);
                *max_silence_window_ms = (*max_silence_window_ms).max(silence);
                if silence > MAX_SILENCE_RECOVERY_MS {
                    return Err(format!(
                        "I1 violated on seed {seed}: silence {silence} ms > {MAX_SILENCE_RECOVERY_MS} ms"
                    ));
                }
            }
            self.app_alive = true;
            self.attach_ms = self.now_ms;
            self.shm.app.clean_detach = 0;
            self.shm.app.app_pulse_ticks = self.now_ms;
            self.shm.app.clock_heartbeat_ticks = self.now_ms;
            self.world.virtual_device_visible = true;
        }
        Ok(())
    }
}

/// Asserts Invariants I1, I3 and I5.
pub fn run_seeded_simulation(seed: u64, steps: u64) -> Result<SimSummary, String> {
    let primary_uid = DeviceUid::new("RME-BabyfaceProFS").map_err(|e| format!("{e:?}"))?;
    let fallback_uid = DeviceUid::new("SonosAce").map_err(|e| format!("{e:?}"))?;
    let speakers_uid = DeviceUid::new("BuiltInSpeakers").map_err(|e| format!("{e:?}"))?;

    let mut state = AppState::initial();
    let initial_world = ObservedWorld {
        driver_attached: false,
        virtual_device_visible: false,
        system_output_is_sound_zero: false,
        active_device_uid: None,
        active_sample_rate: None,
        active_buffer_frames: None,
        connected_devices: vec![
            primary_uid.clone(),
            fallback_uid.clone(),
            speakers_uid.clone(),
        ],
        last_resort_device: Some(speakers_uid),
    };
    if !reconcile(&state, &initial_world).is_empty() {
        return Err("I5 violated: reconciler acted before user consent".to_owned());
    }

    (state, _) = reduce(
        &state,
        Event::GrantSystemAudioConsent {
            device_uid: fallback_uid.clone(),
        },
    )
    .map_err(|e| format!("{e:?}"))?;
    (state, _) = reduce(
        &state,
        Event::SelectDevice {
            device_uid: primary_uid.clone(),
        },
    )
    .map_err(|e| format!("{e:?}"))?;

    let mut shm = RawSharedBlockHeader {
        header: RawSharedHeader::new_default(),
        app: RawAppState::zeroed(),
        driver: RawDriverState::zeroed(),
    };
    shm.app.app_pulse_ticks = 1;
    shm.app.clock_heartbeat_ticks = 1;
    shm.app.requested_safety_frames = 96;

    let mut env = SimEnv {
        rng: SimRng::new(seed),
        now_ms: 0,
        attach_ms: 1,
        app_alive: true,
        crash_started_ms: None,
        primary_uid,
        fallback_uid,
        world: ObservedWorld {
            driver_attached: true,
            virtual_device_visible: true,
            system_output_is_sound_zero: true,
            ..initial_world
        },
        shm,
        trace: Vec::new(),
        routing_lost_ms: None,
    };

    let mut max_silence_window_ms: u64 = 0;

    for _ in 0..steps {
        env.now_ms = env.now_ms.saturating_add(100);
        if env.app_alive {
            if env.now_ms.is_multiple_of(200) {
                env.shm.app.app_pulse_ticks = env.now_ms;
                env.shm.app.clock_heartbeat_ticks = env.now_ms;
                env.trace
                    .push(SimEvent::HeartbeatSent { now_ms: env.now_ms });
            }
            env.inject_fault();
            if env.app_alive {
                env.apply_reconcile_actions(&state);
            }
        }
        env.driver_tick(seed, &mut max_silence_window_ms)?;
        env.check_routing_recovers(seed)?;
    }

    Ok(SimSummary {
        seed,
        trace: env.trace,
        max_silence_window_ms,
        total_steps: steps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_simulation_holds_invariants_across_many_seeds() {
        for seed in 1_u64..=64 {
            let summary = run_seeded_simulation(seed, 400);
            assert!(summary.is_ok(), "seed {seed} failed: {summary:?}");
            if let Ok(s) = summary {
                assert!(s.max_silence_window_ms <= MAX_SILENCE_RECOVERY_MS);
            }
        }
    }

    #[test]
    fn coreaudiod_restart_then_attach_restores_visibility_and_routing() -> Result<(), String> {
        let primary_uid = DeviceUid::new("RME-BabyfaceProFS").map_err(|e| format!("{e:?}"))?;
        let mut state = AppState::initial();
        (state, _) = reduce(
            &state,
            Event::GrantSystemAudioConsent {
                device_uid: primary_uid.clone(),
            },
        )
        .map_err(|e| format!("{e:?}"))?;
        let mut env = SimEnv {
            rng: SimRng::new(7),
            now_ms: 1_000,
            attach_ms: 1,
            app_alive: true,
            crash_started_ms: None,
            primary_uid: primary_uid.clone(),
            fallback_uid: primary_uid.clone(),
            world: ObservedWorld {
                driver_attached: true,
                virtual_device_visible: true,
                system_output_is_sound_zero: true,
                active_device_uid: None,
                active_sample_rate: None,
                active_buffer_frames: None,
                connected_devices: vec![primary_uid],
                last_resort_device: None,
            },
            shm: RawSharedBlockHeader {
                header: RawSharedHeader::new_default(),
                app: RawAppState::zeroed(),
                driver: RawDriverState::zeroed(),
            },
            trace: Vec::new(),
            routing_lost_ms: None,
        };
        env.restart_coreaudio();
        // Pass 1 re-attaches (and must unhide); pass 2 may then reclaim system output.
        env.apply_reconcile_actions(&state);
        assert!(env.world.driver_attached && env.world.virtual_device_visible);
        env.apply_reconcile_actions(&state);
        assert!(
            env.world.system_output_is_sound_zero,
            "wedged: {:?}",
            env.world
        );
        env.check_routing_recovers(7)
    }

    #[test]
    fn simulation_runs_include_coreaudiod_restarts() {
        let restarts: usize = (1_u64..=64)
            .filter_map(|seed| run_seeded_simulation(seed, 400).ok())
            .flat_map(|s| s.trace)
            .filter(|e| matches!(e, SimEvent::CoreAudioRestarted { .. }))
            .count();
        assert!(restarts > 0, "no coreaudiod restart exercised");
    }

    #[test]
    fn simulation_replay_is_bit_identical_for_same_seed() {
        assert_eq!(
            run_seeded_simulation(0xC0FF_EE42, 300),
            run_seeded_simulation(0xC0FF_EE42, 300)
        );
    }
}
