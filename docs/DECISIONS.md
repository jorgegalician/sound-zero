# Architectural Decisions

Append-only log. To reverse a decision, add a new entry referencing the old ID.

## D1. Clean-slate rewrite as `sound-zero` in `~/dev/sound-zero`
- **Status:** Accepted (2026-12-08)
- **Decision:** Start from a fresh repository at `~/dev/sound-zero`, remove the empty `~/dev/zero-hijack2` scaffold, and keep `/Users/jgc/zero-hijack` untouched as the daily driver and behavioral reference.
- **Why:** Allows full architectural reset with distinct bundle/driver/Mach identifiers (`com.soundzero.*`) and clean side-by-side coexistence.

## D2. Rust core + SwiftUI native UI + thin C/C++ HAL & plug-in shims
- **Status:** Accepted (2026-12-08)
- **Decision:** Implement protocol, DSP, state model, RT engine, deterministic simulation, and FFI in Rust; UI and Shortcuts (`AppIntents`) in SwiftUI (macOS 15+); the CoreAudio HAL `AudioServerPlugIn` in minimal C; and plug-in hosting via native macOS AudioToolbox (AU) + MIT Steinberg VST3 SDK 3.8+ (C++).
- **Why:** Prioritizes real-time audio safety (`#![no_std]` no-alloc compile-time enforcement, zero data races) and low latency (~1.5 ms, LLVM AOT, zero GC), unlocks best-in-class 7-layer deterministic verification tooling (Clippy, Cargo DAG, proptest, cargo-mutants, Kani/Z3/TLA+, deterministic simulation), delivers a true native macOS UI overhaul, and eliminates JUCE GPL/commercial licensing.

## D3. Clock-following HAL driver (no process taps, no main-path resampling)
- **Status:** Accepted (2026-12-08)
- **Decision:** Retain `zero-hijack`'s proven virtual `AudioServerPlugIn` driver whose clock tracks the physical interface via shared memory.
- **Why:** Achieves ~1.5 ms added latency at 64 frames vs ~78 ms for macOS process taps, with zero resampling on the primary path.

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
