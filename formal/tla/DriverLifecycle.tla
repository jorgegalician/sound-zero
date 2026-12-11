--------------------------- MODULE DriverLifecycle ---------------------------
\* Formal TLA+ specification of the Sound Zero HAL driver <-> app lifecycle.
\* Proves Invariant I1 ("The Mac never stays silent") plus recovery liveness.
\* Checked by TLC in `./tools/gate.sh`. One tick = 100 ms.
\*
\* Mirrors the implementation:
\*   - App pulse thread (`sz_mach_link.c`) writes `app_pulse_ticks` every 150 ms
\*     (modelled as "at least every HeartbeatPeriod ticks" while the app runs).
\*   - App RT IOProc (`sz_ca_engine.c`) writes `clock_heartbeat_ticks` every 200 ms once IO starts.
\*   - Driver `sz_app_is_alive`: before the first pulse the session is alive only inside the
\*     attach grace window (SZ_ATTACH_GRACE_MS); afterwards `app_pulse_ticks` must be <= HeartbeatTimeout
\*     old (SZ_HEARTBEAT_TIMEOUT_MS), AND once RT IO has started `clock_heartbeat_ticks` must also be
\*     <= HeartbeatTimeout old (detecting RT plug-in hangs), whereas before RT IO starts (`~rtStarted`)
\*     the pre-IO window expires at MaxSilenceRecovery; a clean detach is never alive.
\*   - Driver watch thread polls visibility every 150 ms whenever attached (modelled conservatively
\*     as at least every WatchPoll) and only refreshes `driver_pulse_ticks` while visible.
\*   - Reconciler observes `systemOutputIsSZ` and `deviceVisible` directly from CoreAudio,
\*     so external user switches, RT stalls, or `coreaudiod` restarts are detected and reconciled
\*     without ever reclaiming onto a hidden virtual device.
\*   - A successful attach runs `sz_update_visibility` inside the grace window => device visible.
\*   - `coreaudiod` restart drops the driver's attachment, hides the device, and macOS moves
\*     system output away from Sound Zero; the app must re-attach and re-claim output.

EXTENDS Naturals

CONSTANTS
    HeartbeatPeriod,    \* max ticks between app pulses (150 ms => 2)
    HeartbeatTimeout,   \* SZ_HEARTBEAT_TIMEOUT_MS (1200 ms => 12)
    AttachGrace,        \* SZ_ATTACH_GRACE_MS (1000 ms => 10)
    WatchPoll,          \* max ticks between driver visibility checks while visible
    MaxSilenceRecovery, \* SZ_MAX_SILENCE_RECOVERY_MS (2000 ms => 20)
    MaxRestarts,        \* bound on coreaudiod restarts (keeps the state space finite)
    MaxTime             \* bounded horizon for finite-state checking

VARIABLES
    now,
    appState,           \* "running" | "rt_hung" (pulse alive, RT stalled) | "crashed" | "clean_quit"
    attached,           \* driver holds this app's shared block
    attachTime,
    pulsed,             \* app has pulsed (`app_pulse_ticks != 0`) in this attachment
    lastHeartbeat,
    rtStarted,          \* RT IOProc has published (`clock_heartbeat_ticks != 0`) in this attachment
    lastClockHb,
    lastCheck,          \* last driver visibility evaluation
    crashTime,
    restarts,
    deviceVisible,
    systemOutputIsSZ

vars == <<now, appState, attached, attachTime, pulsed, lastHeartbeat, rtStarted, lastClockHb,
          lastCheck, crashTime, restarts, deviceVisible, systemOutputIsSZ>>

\* Driver-side liveness predicate (`sz_app_is_alive`).
Alive ==
    /\ attached
    /\ appState # "clean_quit"
    /\ IF pulsed THEN
           /\ now - lastHeartbeat <= HeartbeatTimeout
           /\ IF rtStarted THEN now - lastClockHb <= HeartbeatTimeout
                           ELSE now - attachTime < MaxSilenceRecovery
       ELSE now - attachTime < AttachGrace

Init ==
    /\ now = 0
    /\ appState = "running"
    /\ attached = TRUE
    /\ attachTime = 0
    /\ pulsed = TRUE
    /\ lastHeartbeat = 0
    /\ rtStarted = TRUE
    /\ lastClockHb = 0
    /\ lastCheck = 0
    /\ crashTime = 0
    /\ restarts = 0
    /\ deviceVisible = TRUE
    /\ systemOutputIsSZ = TRUE

\* Time advances one tick, but never past a deadline a live thread is guaranteed to meet:
\* a running or rt_hung attached app pulses within HeartbeatPeriod; a healthy running app
\* starts RT IO within HeartbeatPeriod after attach; a visible device is re-checked within WatchPoll.
Tick ==
    /\ now < MaxTime
    /\ (appState \in {"running", "rt_hung"} /\ attached) =>
           now + 1 - (IF pulsed THEN lastHeartbeat ELSE attachTime) <= HeartbeatPeriod
    /\ (appState = "running" /\ attached /\ ~rtStarted) =>
           now + 1 - attachTime <= HeartbeatPeriod
    /\ deviceVisible => now + 1 - lastCheck <= WatchPoll
    /\ now' = now + 1
    /\ UNCHANGED <<appState, attached, attachTime, pulsed, lastHeartbeat, rtStarted, lastClockHb,
                   lastCheck, crashTime, restarts, deviceVisible, systemOutputIsSZ>>

\* Pulse thread updates `app_pulse_ticks`; if RT IO is running and healthy, `clock_heartbeat_ticks`
\* advances alongside it; if `rt_hung`, only `app_pulse_ticks` advances.
SendHeartbeat ==
    /\ appState \in {"running", "rt_hung"}
    /\ attached
    /\ ~(pulsed /\ lastHeartbeat = now)
    /\ pulsed' = TRUE
    /\ lastHeartbeat' = now
    /\ lastClockHb' = IF (appState = "running" /\ rtStarted) THEN now ELSE lastClockHb
    /\ UNCHANGED <<now, appState, attached, attachTime, rtStarted, lastCheck, crashTime, restarts,
                   deviceVisible, systemOutputIsSZ>>

\* RT IOProc publishes its first `clock_heartbeat_ticks` after attach (exiting pre-IO window).
StartRtIO ==
    /\ appState = "running"
    /\ attached
    /\ ~rtStarted
    /\ rtStarted' = TRUE
    /\ lastClockHb' = now
    /\ UNCHANGED <<now, appState, attached, attachTime, pulsed, lastHeartbeat, lastCheck, crashTime,
                   restarts, deviceVisible, systemOutputIsSZ>>

\* Driver watch thread (or attach thread) re-evaluates visibility; hiding makes macOS fall back.
DriverCheck ==
    /\ lastCheck # now
    /\ lastCheck' = now
    /\ deviceVisible' = Alive
    /\ systemOutputIsSZ' = (systemOutputIsSZ /\ Alive)
    /\ UNCHANGED <<now, appState, attached, attachTime, pulsed, lastHeartbeat, rtStarted, lastClockHb,
                   crashTime, restarts>>

\* App crashes (SIGKILL, deadlock): both pulse and RT heartbeats stop.
AppCrash ==
    /\ appState = "running"
    /\ appState' = "crashed"
    /\ crashTime' = now
    /\ UNCHANGED <<now, attached, attachTime, pulsed, lastHeartbeat, rtStarted, lastClockHb,
                   lastCheck, restarts, deviceVisible, systemOutputIsSZ>>

\* RT plug-in hangs: pulse thread stays alive, but RT `clock_heartbeat_ticks` freezes (or never starts).
AppRtHang ==
    /\ appState = "running"
    /\ attached
    /\ appState' = "rt_hung"
    /\ crashTime' = now
    /\ UNCHANGED <<now, attached, attachTime, pulsed, lastHeartbeat, rtStarted, lastClockHb,
                   lastCheck, restarts, deviceVisible, systemOutputIsSZ>>

\* Clean quit: app restores system output, sets clean_detach, detaches => driver hides at once.
AppCleanQuit ==
    /\ appState = "running"
    /\ appState' = "clean_quit"
    /\ attached' = FALSE
    /\ deviceVisible' = FALSE
    /\ systemOutputIsSZ' = FALSE
    /\ UNCHANGED <<now, attachTime, pulsed, lastHeartbeat, rtStarted, lastClockHb, lastCheck,
                   crashTime, restarts>>

\* coreaudiod restarts: driver reloads hidden & unattached; macOS picks another output.
CoreAudioRestart ==
    /\ restarts < MaxRestarts
    /\ restarts' = restarts + 1
    /\ attached' = FALSE
    /\ deviceVisible' = FALSE
    /\ systemOutputIsSZ' = FALSE
    /\ lastCheck' = now
    /\ UNCHANGED <<now, appState, attachTime, pulsed, lastHeartbeat, rtStarted, lastClockHb,
                   crashTime>>

\* Running app (re)attaches; the driver unhides inside the attach grace window and wakes the
\* watch thread. Without this unhide the app would be wedged after a coreaudiod restart.
AppAttach ==
    /\ appState = "running"
    /\ ~attached
    /\ attached' = TRUE
    /\ attachTime' = now
    /\ pulsed' = FALSE
    /\ rtStarted' = FALSE
    /\ lastClockHb' = 0
    /\ deviceVisible' = TRUE
    /\ lastCheck' = now
    /\ UNCHANGED <<now, appState, lastHeartbeat, crashTime, restarts, systemOutputIsSZ>>

\* Reconciler claims system output only once the virtual device is visible.
AppClaimOutput ==
    /\ appState = "running"
    /\ deviceVisible
    /\ ~systemOutputIsSZ
    /\ systemOutputIsSZ' = TRUE
    /\ UNCHANGED <<now, appState, attached, attachTime, pulsed, lastHeartbeat, rtStarted, lastClockHb,
                   lastCheck, crashTime, restarts, deviceVisible>>

\* User/launchd relaunches (or controller reopens after RT hang) once the old device is hidden.
AppRelaunch ==
    /\ appState \in {"crashed", "rt_hung", "clean_quit"}
    /\ ~deviceVisible
    /\ appState' = "running"
    /\ attached' = FALSE
    /\ crashTime' = 0
    /\ UNCHANGED <<now, attachTime, pulsed, lastHeartbeat, rtStarted, lastClockHb, lastCheck,
                   restarts, deviceVisible, systemOutputIsSZ>>

\* Stuttering terminal state once finite time horizon is reached.
Done ==
    /\ now = MaxTime
    /\ UNCHANGED vars

Next ==
    \/ Tick
    \/ SendHeartbeat
    \/ StartRtIO
    \/ DriverCheck
    \/ AppCrash
    \/ AppRtHang
    \/ AppCleanQuit
    \/ CoreAudioRestart
    \/ AppAttach
    \/ AppClaimOutput
    \/ AppRelaunch
    \/ Done

TypeOK ==
    /\ now \in 0..MaxTime
    /\ appState \in {"running", "rt_hung", "crashed", "clean_quit"}
    /\ attached \in BOOLEAN
    /\ pulsed \in BOOLEAN
    /\ rtStarted \in BOOLEAN
    /\ restarts \in 0..MaxRestarts
    /\ deviceVisible \in BOOLEAN
    /\ systemOutputIsSZ \in BOOLEAN

\* Safety 1: Clean quit NEVER leaves Sound Zero visible or active as system output.
CleanQuitRestoresImmediately ==
    (appState = "clean_quit") => (~deviceVisible /\ ~systemOutputIsSZ)

\* Safety 2: System output can NEVER point at Sound Zero if the virtual device is hidden.
NoDanglingSystemOutput ==
    systemOutputIsSZ => deviceVisible

\* Safety 3 (Invariant I1): a crashed or RT-hung app's device is hidden within the heartbeat timeout
\* (or attach/pre-IO grace) plus one watch poll, and never later than MaxSilenceRecovery after crash/RT hang.
BoundedSilenceOnCrash ==
    (appState \in {"crashed", "rt_hung"} /\ deviceVisible) =>
        /\ (pulsed => now - lastHeartbeat <= HeartbeatTimeout + WatchPoll)
        /\ ((pulsed /\ rtStarted) => now - lastClockHb <= HeartbeatTimeout + WatchPoll)
        /\ ((pulsed /\ ~rtStarted) => now - attachTime <= MaxSilenceRecovery + WatchPoll)
        /\ (~pulsed => now - attachTime <= AttachGrace + WatchPoll)
        /\ ((appState = "crashed" \/ rtStarted) => now - crashTime <= MaxSilenceRecovery)

\* Liveness: a running app always regains system output (unless it stops running), including
\* after coreaudiod restarts and attach-grace expiry.
RoutingRecovers ==
    [](appState = "running" => <>(systemOutputIsSZ \/ appState # "running"))

Fairness ==
    /\ WF_vars(SendHeartbeat)
    /\ WF_vars(StartRtIO)
    /\ WF_vars(DriverCheck)
    /\ WF_vars(AppAttach)
    /\ WF_vars(AppClaimOutput)

Spec == Init /\ [][Next]_vars /\ Fairness

=============================================================================
