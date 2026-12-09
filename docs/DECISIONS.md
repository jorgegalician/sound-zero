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
- **Status:** Accepted (2026-12-08)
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
