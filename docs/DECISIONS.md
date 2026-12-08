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
