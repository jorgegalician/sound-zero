# Architectural Decisions

Append-only log. To reverse a decision, add a new entry referencing the old ID.

## D1. Clean-slate rewrite as `sound-zero` in `~/dev/sound-zero`
- **Status:** Accepted (2026-12-08)
- **Decision:** Start from a fresh repository at `~/dev/sound-zero`.
- **Why:** Allows a full architectural reset with its own bundle/driver/Mach identifiers (`com.soundzero.*`).

## D2. Rust core + SwiftUI native UI + thin C/C++ HAL & plug-in shims
- **Status:** Accepted (2026-12-08)
- **Decision:** Implement protocol, DSP, state model, RT engine, deterministic simulation, and FFI in Rust; UI and Shortcuts (`AppIntents`) in SwiftUI (macOS 15+); the CoreAudio HAL `AudioServerPlugIn` in minimal C; and plug-in hosting via native macOS AudioToolbox (AU) + MIT Steinberg VST3 SDK 3.8+ (C++).
- **Why:** Prioritizes real-time audio safety (`#![no_std]` no-alloc compile-time enforcement, zero data races) and low latency (`<= 2.0 ms`, LLVM AOT, zero GC), unlocks best-in-class 7-layer deterministic verification tooling (Clippy, Cargo DAG, proptest, cargo-mutants, Kani/Z3/TLA+, deterministic simulation), delivers a true native macOS UI overhaul, and eliminates JUCE GPL/commercial licensing.

## D3. Clock-following HAL driver (no process taps, no main-path resampling)
- **Status:** Accepted (2026-12-08)
- **Decision:** Use a virtual `AudioServerPlugIn` driver whose clock tracks the physical interface via shared memory.
- **Why:** Achieves `<= 2.0 ms` added latency at 64 frames vs ~78 ms for macOS process taps, with zero resampling on the primary path.

## D4. Focused single-clock v1 scope
- **Status:** Accepted (2026-12-08); per-app volume moved into v1 by D14 (2026-12-11)
- **Decision:** v1 supports System Audio + hardware interface inputs, primary + secondary output pairs on the same interface, AU + VST3 plug-in chains, saved chain presets + macOS Shortcuts, global & per-output bypass, and peak/LUFS metering. Multi-device resampled outputs, per-app volume/chains, virtual mic, built-in EQ/Gain, listen-mode crossovers, and Spanish localization are deferred out of v1.
- **Why:** Eliminates multi-clock resampling and complex driver-side per-app mixing from v1, keeping the driver tiny (Invariant I3) and single-clock math formally verifiable.

## D5. 7-layer deterministic verification factory from commit 1
- **Status:** Accepted (2026-12-08)
- **Decision:** Push judgment into deterministic tooling (types, `#![no_std]`, lints, boundary checks, property/differential/snapshot/mutation tests, TLA+/Z3 formal proofs, seeded deterministic simulation, single CI gate) before writing driver or UI code. Reserve `AGENTS.md` strictly for non-mechanizable judgment and back it with an eval harness.
- **Why:** Guarantees architectural discipline and audio safety as the codebase grows, minimizing regressions and wasted agent tokens.

## D6. Zero-`dlopen` VST3 discovery + isolated `--sz-scan-vst3` preflight (Invariant I7)
- **Status:** Accepted (2026-12-09)
- **Decision:** Never call `dlopen` on third-party `.vst3` bundles while listing plug-ins in the app (`list_vst3_plugins_safe` reads `moduleinfo.json` or bundle names only). Before loading any VST3 into the live host, run a disposable child process (`SoundZero --sz-scan-vst3 <bundle>`) and enforce the ban in `tools/verify/check_boundaries.py`.
- **Why:** Real-world third-party VST3 bundles can throw uncaught C++ exceptions (`SIGABRT`) inside Mach-O static initializers during `dlopen`, which would crash the live audio host.

## D7. Spec-compliant VST3 parameter/message plumbing + E2E DSP-action gate tests
- **Status:** Accepted (2026-12-09)
- **Decision:** Implement `IComponentHandler`, lock-free SPSC `IParameterChanges`/`IParamValueQueue`, `IConnectionPoint`, and `IMessage`/`IAttributeList` in `crates/sz-host`, and enforce automated E2E DSP-action + state-persistence tests in `tools/gate.sh` (asserting real >24 dB AU filtering, real VST3 `performEdit` attenuation on Pro-Q 4/EQuilibrium, and live state survival across pool restarts).
- **Why:** Pass-through tone tests alone cannot detect broken UI→DSP parameter delivery or silent plug-in load drops.

## D8. Split `szctl` (zero-audio app remote control) from `sz-engine-cli` (headless engine harness)
- **Status:** Accepted (2026-12-09)
- **Decision:** Keep two strictly separated CLIs: `szctl` (`crates/sz-ctl`, zero internal workspace deps, `#![forbid(unsafe_code)]`, talks exclusively over owner-only `0600` `~/Library/Application Support/SoundZero/control.sock`) for controlling/restarting/verifying the running `Sound Zero.app`, and `sz-engine-cli` (`crates/sz-engine-cli`) for standalone headless audio-engine and plug-in probe debugging.
- **Why:** Prevents mixing live GUI app control with headless CoreAudio claim ownership, keeps `szctl` zero-risk (cannot hold the HAL driver or `dlopen` plug-ins), preserves zero network ports (Invariant I9), and enables deterministic post-build verification (`tools/verify/verify_live_app.sh`).

## D9. Added latency == safety offset; UI tick sends deltas; clock re-anchors owned by the IO thread
- **Status:** Accepted (2026-12-09)
- **Decision:** (1) Report added latency as `safety_offset + plugin_latency` (`LatencyBreakdown`, `TelemetryModel.addedLatencyMs`); the safety offset (`buf + 16..32` wired) already reserves the app's IO hop, so adding `buffer_frames` again double-counted it. Z3 Proof 4 covers every reachable wired value for all buffers. (2) The 20 Hz UI tick (`sz-ffi/src/tick.rs`) omits `state`/`devices` when unchanged and re-enumerates devices only on `CoreAudio` device-list notifications or a 5 s TTL; plug-in search filters an in-memory catalog loaded off the Main thread. (3) In the driver, HAL threads post a re-anchor request (`g_clock_reanchor`) that the IO thread applies in `GetZeroTimeStamp`, so `sz_clock_state_t` has a single writer; the app publishes a fresh `app.epoch` per clock timeline so the driver bumps its seed across sessions and device switches.
- **Why:** The double count overstated latency (3.3 ms vs 2.0 ms at 64 frames) and let the old Z3 proof pass on unreachable values; per-tick device enumeration and full-state JSON on the Main thread caused avoidable UI work; the lock-free `g_clock_state` writes from two threads were a data race.

## D10. Output volume = the device's own hardware volume; interfaces get a disabled slider
- **Status:** Accepted (2026-12-09)
- **Decision:** The app's volume slider writes `kAudioDevicePropertyVolumeScalar` (main element, else elements 1+2) on the active output device only when `HardwareVolume::resolve` (`crates/sz-coreaudio/src/volume.rs`, unit-tested) accepts it: a consumer transport (built-in, Bluetooth/LE, AirPlay, HDMI, DisplayPort), <= 2 output channels, and a settable control. Everything else, i.e. audio interfaces, shows a disabled slider. Sound Zero applies no digital gain for volume. The volume keys reach the same control through the driver (D11).
- **Why:** AirPods and laptop speakers need everyday volume and their own control is lossless and is what macOS itself moves. On interfaces the matching controls are mixer faders (`TotalMix`) or a physical knob, so driving them from Sound Zero would fight the owner's monitor setup.

## D11. Volume keys via a driver volume control; driver line budget 1,200 -> 1,400
- **Status:** Accepted (2026-12-09)
- **Decision:** The `Sound Zero` device exposes one output volume control (`driver/src/driver_volume.c`, object `SZ_OBJ_VOLUME`), so macOS' volume keys and the Control Center slider work while it is the system output. The value is **never applied to audio**. The two sides of the mirror talk through padding in the shared block (no size or protocol-version change): the driver bumps `driver.volume_seq` when a HAL client sets the control; the app (`volume::sync_keys`, every UI tick) writes that level to the device's own hardware volume, then publishes the device's volume back through `app.volume_seq` / `volume_scalar_bits` / `volume_settable`, which the driver's watch thread adopts and announces with `PropertiesChanged`. When the device has no hardware volume (interfaces, D10) `volume_settable = 0` and the control reports itself not settable. Every volume value crossing into the driver is clamped by `sz_volume_sanitize` / `sz_volume_db_to_scalar` (driver C tests + Z3 Proof 6). The `driver/src` budget rises from 1,200 to 1,400 lines (`check_boundaries.py`).
- **Why:** The keys are the everyday volume control and only a HAL control object can receive them. The HAL volume object needs ~170 lines (class/owner/scope properties, scalar and dB values, dB range, scalar/dB conversions, set/notify, app polling); squeezing it under the old cap would have meant compacting the most crash-sensitive code. The budget stays a tripwire: raising it needs an entry here. All sync logic lives in the app; the driver only stores, clamps, and announces.

## D12. Menu-bar-only UI in our own Mono · Red look (supersedes the UI direction in SPEC §3 / UI-DIRECTION.md)
- **Status:** Accepted (2026-12-11)
- **Decision:** The app is an `LSUIElement` menu-bar app. A status item opens a 620 pt borderless panel (`PanelController`); the pin turns it into a floating window. The signal-flow workspace window and the separate Settings window are removed; settings open in place under the header. One dark theme only (Mono · Red: hue-free neutrals, white = on, red only for clip, blocked plug-ins and bypass), no vibrancy or stock control chrome, Michroma + Schibsted Grotesk bundled under the OFL (`app/Resources/Fonts`). The agreed board is the "Sound Zero target design" canvas. Efficiency: meters are Core Animation layers driven by one `CADisplayLink` that exists only while the panel is on screen; meter levels bypass `@Observable` (`MeterFeed`); the UI tick runs at 20 Hz while the panel is visible and 2 Hz while it is closed, returning to 20 Hz for 3 s after any new dropout so the safety tuner (one step per tick that saw late callbacks) reacts as fast as before. The tick's meter DTO now carries per-side peaks (`peak_left_dbfs`, `peak_right_dbfs`) for the stereo meter, so `sz-ffi` depends on `sz-engine` for `linear_to_dbfs`.
- **Why:** The owner uses Sound Zero in glances from the menu bar next to dark DAW windows; a rack-style panel reads faster than a window of native controls, and drawing meters only while visible keeps the closed app near idle. Per-app rows, "Mirror main", multiple hardware inputs and input plug-in chains shown on the board are **not** part of this decision (see the board's open questions); the UI hides them until each gets its own entry (now D13 and D14).

## D13. Inputs as rows with their own chains; "Mirror main" outputs; up to four hardware inputs
- **Status:** Accepted (2026-12-11)
- **Decision:** Chains are addressed by owner (`sz_model::ChainOwner::{Output, Input}`) in the reducer, the plug-in pool and the FFI (`"chain": {"Output": id}` / `{"Input": id}`); input and output ids may not collide. The engine compiles each input to a `CompiledInput` (capture → own chain unless bypassed or Bypass all → meter) and each output reads either the sum of its processed inputs or, with `mirror_primary`, the primary output's signal after the primary's chain, then runs its own chain (`OutputFeed::{Inputs, MirrorFirst}`; the compiler puts the primary first). New outputs added with + start as "Mirror main". Every input and output publishes a meter keyed by node id. Hardware inputs are capped at four (`MAX_HARDWARE_INPUTS`, the IO layer's `SZ_MAX_HW_INPUTS`) and may not share channels; the reducer enforces both. Plug-in latency reported to the driver is the worst path: input chain + output chain, or primary path + mirror chain. Changes the reducer marks persist-only (presets, app levels, stars) no longer rebuild the graph.
- **Why:** SPEC v1 already promised input chains and routing; the board made them visible. Mirroring after Main's chain is what "plays exactly what Main gets" means for an analyzer or a second pair of monitors, without the user re-picking sources. All buffers stay allocated at graph build (`rt_alloc_trap` covers inputs and mirroring). Tests in the unit/e2e layers cover what this machine cannot (its built-in mic is a separate one-channel device).

## D14. Per-app volume in the driver (supersedes D4's deferral of per-app volume); driver budget 1,400 -> 1,550
- **Status:** Accepted (2026-12-11)
- **Decision:** The driver tracks HAL clients (`AddDeviceClient` / `RemoveDeviceClient`, `driver/src/driver_clients.c`) and handles the per-client `ProcessOutput` IO operation: before the HAL mixes clients, it multiplies that client's buffer by the gain the app wrote and raises the client's per-side peaks. The shared block grows a 128-slot client table after the ring (a desktop easily has 30+ idle clients: daemons and apps that keep a connection open) (`sz_client_slot_t`, protocol version 2, so app and driver must be updated together). A slot's gain applies only while `gain_generation == generation`, so a gain never outlives the client it was set for; gains are clamped to 0..1 (never amplify, Z3 Proof 7, C tests with NaN/garbage). The app maps a client's pid to its responsible app (Safari for WebKit's audio process, Chrome for its helpers) and bundle id, merges clients per app, and stores volumes (`AppVolume`, thousandths, attenuate-only) and stars by bundle id. The APPS row lists apps playing now (peak above -80 dBFS in the last 2 s) or starred. Slider position maps to gain on a squared taper. While any app is turned down the closed UI tick runs at 10 Hz (was 2 Hz), since the tick is what applies an app's volume to a newly connected client. Per-app mute is volume 0; per-app plug-in chains and per-app routing remain out of scope (that would be per-app mixing).
- **Why:** The owner asked for the board's APPS row. `ProcessOutput` is the only point where the HAL still has each app's audio separately, so the driver must do the multiply; everything else (identity, persistence, policy) stays in the app. The ~150 driver lines are a slot table, two client callbacks, one IO branch and a wait-free gain/peak loop; the budget rises to 1,550 with this entry, as D11 did. Process taps were rejected again (D3): they add ~78 ms and a second capture path.


## D15. `szctl start` may grant system-output consent over `control.sock` (amends D8)
- **Status:** Accepted (2026-12-11)
- **Decision:** `GrantConsentAndStart` joins the `control.sock` allowlist and `szctl start <name-or-uid>` sends it. Invariant I5 is unchanged: output is still never claimed until the owner explicitly asks, now either with the panel's Start button or by typing `szctl start`. Plug-in loading, unblocking and editor commands stay refused over IPC.
- **Why:** The owner asked to drive first-run routing from the terminal (scripted screenshots, verification without clicking). The socket is owner-only `0600`, so whoever can send the command is the same person who could click Start.

## D16. The panel's window keeps a fixed size while open; SwiftUI animates only the content (amends D12)
- **Status:** Accepted (2026-12-11)
- **Decision:** `PanelController` no longer resizes its window to the content height. While open, the window spans from 6 pt under the status item to the bottom of the screen (`PanelGeometryPolicy.frame`, tested in `test_app_policies.sh`; it takes no content height, so it cannot depend on it). The panel is drawn at the window's top and the rest is transparent; the window server passes clicks on transparent pixels through to whatever is underneath, so a click there still counts as an outside click and closes the popover. Content height changes only refresh the window-server shadow for ~0.4 s while SwiftUI animates. The header sits above (`zIndex`) and opaque over the settings section that slides in from under it.
- **Why:** Opening a row (chevron) or settings resized the window inside the SwiftUI animation. NSHostingView then re-placed the content outside that animation while its size kept animating, so the panel's top edge jumped down by half the growth (20 pt for Main's well, 93 pt for settings, measured from window captures) and slid back, which looked like the window reloading. Closing cut the content off instead of animating it. Like a monitor bridge that stays put while the gear on it moves: the frame no longer moves with the content.
