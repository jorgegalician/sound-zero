--------------------------- MODULE DriverLifecycle ---------------------------
\* Formal TLA+ specification of the Sound Zero HAL driver <-> app lifecycle.
\* Proves Invariant I1 ("The Mac never stays silent") plus recovery liveness.
\* Checked by TLC in `./tools/gate.sh`. One tick = 100 ms.
\*
\* Mirrors the implementation:
\*   - App pulse thread (`sz_mach_link.c`) writes `app_pulse_ticks` every 150 ms
\*     (modelled as "at least every HeartbeatPeriod ticks" while the app runs).
\*   - Driver `sz_app_is_alive`: before the first pulse the session is alive only inside the
\*     attach grace window (SZ_ATTACH_GRACE_MS); afterwards a pulse must be <= HeartbeatTimeout
\*     old (SZ_HEARTBEAT_TIMEOUT_MS); a clean detach is never alive.
\*   - Driver watch thread polls visibility every 150 ms while the device is visible
\*     (modelled conservatively as "at least every WatchPoll ticks", 250 ms).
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
    appState,           \* "running" | "crashed" (crash or hang: no more pulses) | "clean_quit"
    attached,           \* driver holds this app's shared block
    attachTime,
    pulsed,             \* app has pulsed at least once in this attachment
    lastHeartbeat,
    lastCheck,          \* last driver visibility evaluation
    crashTime,
    restarts,
    deviceVisible,
    systemOutputIsSZ

vars == <<now, appState, attached, attachTime, pulsed, lastHeartbeat, lastCheck, crashTime,
          restarts, deviceVisible, systemOutputIsSZ>>

\* Driver-side liveness predicate (`sz_app_is_alive`).
Alive ==
    /\ attached
    /\ appState # "clean_quit"
    /\ IF pulsed THEN now - lastHeartbeat <= HeartbeatTimeout
                 ELSE now - attachTime < AttachGrace

Init ==
    /\ now = 0
    /\ appState = "running"
    /\ attached = TRUE
    /\ attachTime = 0
    /\ pulsed = TRUE
    /\ lastHeartbeat = 0
    /\ lastCheck = 0
    /\ crashTime = 0
    /\ restarts = 0
    /\ deviceVisible = TRUE
    /\ systemOutputIsSZ = TRUE

\* Time advances one tick, but never past a deadline a live thread is guaranteed to meet:
\* a running, attached app pulses within HeartbeatPeriod; a visible device is re-checked
\* within WatchPoll.
Tick ==
    /\ now < MaxTime
    /\ (appState = "running" /\ attached) =>
           now + 1 - (IF pulsed THEN lastHeartbeat ELSE attachTime) <= HeartbeatPeriod
    /\ deviceVisible => now + 1 - lastCheck <= WatchPoll
    /\ now' = now + 1
    /\ UNCHANGED <<appState, attached, attachTime, pulsed, lastHeartbeat, lastCheck, crashTime,
                   restarts, deviceVisible, systemOutputIsSZ>>

SendHeartbeat ==
    /\ appState = "running"
    /\ attached
    /\ ~(pulsed /\ lastHeartbeat = now)
    /\ pulsed' = TRUE
    /\ lastHeartbeat' = now
    /\ UNCHANGED <<now, appState, attached, attachTime, lastCheck, crashTime, restarts,
                   deviceVisible, systemOutputIsSZ>>

\* Driver watch thread (or attach thread) re-evaluates visibility; hiding makes macOS fall back.
DriverCheck ==
    /\ lastCheck # now
    /\ lastCheck' = now
    /\ deviceVisible' = Alive
    /\ systemOutputIsSZ' = (systemOutputIsSZ /\ Alive)
    /\ UNCHANGED <<now, appState, attached, attachTime, pulsed, lastHeartbeat, crashTime,
                   restarts>>

\* App crashes or hangs (SIGKILL, deadlock): pulses stop, attachment remains until expiry.
AppCrash ==
    /\ appState = "running"
    /\ appState' = "crashed"
    /\ crashTime' = now
    /\ UNCHANGED <<now, attached, attachTime, pulsed, lastHeartbeat, lastCheck, restarts,
                   deviceVisible, systemOutputIsSZ>>

\* Clean quit: app restores system output, sets clean_detach, detaches => driver hides at once.
AppCleanQuit ==
    /\ appState = "running"
    /\ appState' = "clean_quit"
    /\ attached' = FALSE
    /\ deviceVisible' = FALSE
    /\ systemOutputIsSZ' = FALSE
    /\ UNCHANGED <<now, attachTime, pulsed, lastHeartbeat, lastCheck, crashTime, restarts>>

\* coreaudiod restarts: driver reloads hidden & unattached; macOS picks another output.
CoreAudioRestart ==
    /\ restarts < MaxRestarts
    /\ restarts' = restarts + 1
    /\ attached' = FALSE
    /\ deviceVisible' = FALSE
    /\ systemOutputIsSZ' = FALSE
    /\ lastCheck' = now
    /\ UNCHANGED <<now, appState, attachTime, pulsed, lastHeartbeat, crashTime>>

\* Running app (re)attaches; the driver unhides inside the attach grace window and wakes the
\* watch thread. Without this unhide the app would be wedged after a coreaudiod restart.
AppAttach ==
    /\ appState = "running"
    /\ ~attached
    /\ attached' = TRUE
    /\ attachTime' = now
    /\ pulsed' = FALSE
    /\ deviceVisible' = TRUE
    /\ lastCheck' = now
    /\ UNCHANGED <<now, appState, lastHeartbeat, crashTime, restarts, systemOutputIsSZ>>

\* Reconciler claims system output only once the virtual device is visible.
AppClaimOutput ==
    /\ appState = "running"
    /\ deviceVisible
    /\ ~systemOutputIsSZ
    /\ systemOutputIsSZ' = TRUE
    /\ UNCHANGED <<now, appState, attached, attachTime, pulsed, lastHeartbeat, lastCheck,
                   crashTime, restarts, deviceVisible>>

\* User/launchd relaunches the app once the old device is hidden; it must attach again.
AppRelaunch ==
    /\ appState \in {"crashed", "clean_quit"}
    /\ ~deviceVisible
    /\ appState' = "running"
    /\ attached' = FALSE
    /\ crashTime' = 0
    /\ UNCHANGED <<now, attachTime, pulsed, lastHeartbeat, lastCheck, restarts, deviceVisible,
                   systemOutputIsSZ>>

\* Stuttering terminal state once finite time horizon is reached.
Done ==
    /\ now = MaxTime
    /\ UNCHANGED vars

Next ==
    \/ Tick
    \/ SendHeartbeat
    \/ DriverCheck
    \/ AppCrash
    \/ AppCleanQuit
    \/ CoreAudioRestart
    \/ AppAttach
    \/ AppClaimOutput
    \/ AppRelaunch
    \/ Done

TypeOK ==
    /\ now \in 0..MaxTime
    /\ appState \in {"running", "crashed", "clean_quit"}
    /\ attached \in BOOLEAN
    /\ pulsed \in BOOLEAN
    /\ restarts \in 0..MaxRestarts
    /\ deviceVisible \in BOOLEAN
    /\ systemOutputIsSZ \in BOOLEAN

\* Safety 1: Clean quit NEVER leaves Sound Zero visible or active as system output.
CleanQuitRestoresImmediately ==
    (appState = "clean_quit") => (~deviceVisible /\ ~systemOutputIsSZ)

\* Safety 2: System output can NEVER point at Sound Zero if the virtual device is hidden.
NoDanglingSystemOutput ==
    systemOutputIsSZ => deviceVisible

\* Safety 3 (Invariant I1): a crashed/hung app's device is hidden within the heartbeat timeout
\* (or attach grace) plus one watch poll, and never later than MaxSilenceRecovery after the crash.
BoundedSilenceOnCrash ==
    (appState = "crashed" /\ deviceVisible) =>
        /\ (pulsed => now - lastHeartbeat <= HeartbeatTimeout + WatchPoll)
        /\ (~pulsed => now - attachTime <= AttachGrace + WatchPoll)
        /\ (now - crashTime <= MaxSilenceRecovery)

\* Liveness: a running app always regains system output (unless it stops running), including
\* after coreaudiod restarts and attach-grace expiry.
RoutingRecovers ==
    [](appState = "running" => <>(systemOutputIsSZ \/ appState # "running"))

Fairness ==
    /\ WF_vars(SendHeartbeat)
    /\ WF_vars(DriverCheck)
    /\ WF_vars(AppAttach)
    /\ WF_vars(AppClaimOutput)

Spec == Init /\ [][Next]_vars /\ Fairness

=============================================================================
