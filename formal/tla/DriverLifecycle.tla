--------------------------- MODULE DriverLifecycle ---------------------------
\* Formal TLA+ specification of the Sound Zero HAL driver <-> app lifecycle.
\* Proves Invariant I1: "The Mac never stays silent."
\* Checked by TLC in `./tools/gate.sh`.

EXTENDS Naturals

CONSTANTS
    HeartbeatPeriod,    \* e.g. 2 (200 ms units)
    HeartbeatTimeout,   \* e.g. 15 (1500 ms)
    MaxSilenceRecovery, \* e.g. 20 (2000 ms)
    MaxTime             \* bounded horizon for finite-state checking

VARIABLES
    now,
    appState,           \* "running" | "crashed" | "clean_quit"
    lastHeartbeat,
    crashTime,
    deviceVisible,
    systemOutputIsSZ

vars == <<now, appState, lastHeartbeat, crashTime, deviceVisible, systemOutputIsSZ>>

Init ==
    /\ now = 0
    /\ appState = "running"
    /\ lastHeartbeat = 0
    /\ crashTime = 0
    /\ deviceVisible = TRUE
    /\ systemOutputIsSZ = TRUE

\* App sends periodic heartbeat while alive.
SendHeartbeat ==
    /\ appState = "running"
    /\ now < MaxTime
    /\ now' = now + 1
    /\ lastHeartbeat' = now'
    /\ UNCHANGED <<appState, crashTime, deviceVisible, systemOutputIsSZ>>

\* App crashes unexpectedly (SIGKILL / hang).
AppCrash ==
    /\ appState = "running"
    /\ appState' = "crashed"
    /\ crashTime' = now
    /\ UNCHANGED <<now, lastHeartbeat, deviceVisible, systemOutputIsSZ>>

\* App performs a clean quit: immediately hides virtual device and restores system output.
AppCleanQuit ==
    /\ appState = "running"
    /\ appState' = "clean_quit"
    /\ deviceVisible' = FALSE
    /\ systemOutputIsSZ' = FALSE
    /\ UNCHANGED <<now, lastHeartbeat, crashTime>>

\* Time advances by 1 tick (100 ms); HAL driver checks heartbeat deadline unconditionally
\* (catches both crashed apps and hung apps whose heartbeat thread stalls).
TickAndDriverCheck ==
    /\ now < MaxTime
    /\ now' = now + 1
    /\ IF (now' - lastHeartbeat > HeartbeatTimeout)
       THEN /\ deviceVisible' = FALSE
            /\ systemOutputIsSZ' = FALSE
       ELSE /\ UNCHANGED <<deviceVisible, systemOutputIsSZ>>
    /\ UNCHANGED <<appState, lastHeartbeat, crashTime>>

\* App relaunches cleanly after hiding.
AppRelaunch ==
    /\ appState \in {"crashed", "clean_quit"}
    /\ deviceVisible = FALSE
    /\ appState' = "running"
    /\ lastHeartbeat' = now
    /\ crashTime' = 0
    /\ deviceVisible' = TRUE
    /\ systemOutputIsSZ' = TRUE
    /\ UNCHANGED <<now>>

\* Stuttering terminal state once finite time horizon is reached.
Done ==
    /\ now = MaxTime
    /\ UNCHANGED vars

Next ==
    \/ SendHeartbeat
    \/ AppCrash
    \/ AppCleanQuit
    \/ TickAndDriverCheck
    \/ AppRelaunch
    \/ Done

TypeOK ==
    /\ now \in 0..MaxTime
    /\ appState \in {"running", "crashed", "clean_quit"}
    /\ deviceVisible \in BOOLEAN
    /\ systemOutputIsSZ \in BOOLEAN

\* Safety 1: Clean quit NEVER leaves Sound Zero visible or active as system output.
CleanQuitRestoresImmediately ==
    (appState = "clean_quit") => (~deviceVisible /\ ~systemOutputIsSZ)

\* Safety 2: System output can NEVER point at Sound Zero if the virtual device is hidden.
NoDanglingSystemOutput ==
    systemOutputIsSZ => deviceVisible

\* Safety 3 (Invariant I1): After a crash, once HeartbeatTimeout elapses, device MUST be hidden,
\* and silence while visible after crash NEVER exceeds MaxSilenceRecovery (2000 ms).
BoundedSilenceOnCrash ==
    (appState = "crashed" /\ deviceVisible) =>
        /\ (now - lastHeartbeat <= HeartbeatTimeout)
        /\ (now - crashTime <= MaxSilenceRecovery)

Spec == Init /\ [][Next]_vars

=============================================================================
