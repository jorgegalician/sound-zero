# Sound Zero — Architecture & 7-Layer Verification Factory

## 1. System topology

```
  macOS apps ──► SoundZero.driver (C AudioServerPlugIn in coreaudiod)
                        │  lock-free SPSC ring + atomic clock/heartbeat
                        ▼  (shared memory, ABI-checked C/Rust layout)
              ┌──────────────────────────────────────────────────────────┐
              │                     Sound Zero.app                       │
              │                                                          │
              │  Audio Thread (RT, no-alloc, lock-free)                  │
              │    CoreAudio IOProc ──► sz-engine (immutable Graph)      │
              │         ▲                      │  AU / VST3 C-ABI host   │
              │         │ hardware inputs      ▼  (AudioToolbox + VST3)  │
              │         └──────────► Primary & Secondary Output Pairs    │
              │                      + lock-free Meter/Diag ring         │
              │                               ▲                          │
              │             immutable Graph   │  atomic meters/health    │
              │                               │                          │
              │  Main Thread (single state writer)                       │
              │    SwiftUI App + AppIntents ◄─► sz-ffi ◄─► sz-model      │
              │    (adaptive Light/Dark,        (C ABI)    pure reducer  │
              │     horizontal signal-flow)                + reconciler  │
              │                                                          │
              │  Worker Threads (scans, file IO, notifications)          │
              │    Never mutate state; emit typed WorldEvents only.      │
              └──────────────────────────────────────────────────────────┘
```

The version 3 shared block publishes a contiguous valid interval and a ring epoch. The producer invalidates old slots before reuse. The consumer rechecks the interval and epoch after copying atomically and conceals a failed read without waiting. The clock holds a coherent recent anchor across a busy publication and preserves timestamp order within a seed.

The controller chooses the initial virtual safety request once the actual hardware
block and native safety are known. At 48 kHz on a 32-frame USB output the
[phase allowance](DECISIONS.md#d25-budget-for-asynchronous-producer-phase-on-short-usb-blocks-amends-d20-and-d24)
can raise the learned minimum within 96 frames. The hardware callback never
waits for the writer. Incident snapshots retain the committed range, write
advance, initial prefix and callback spacing without recording samples.

The controller owns the only mutable application state. When an app attenuation exists, a session worker receives volume snapshots, resolves new client identities independently of the UI, and writes generation-tagged gains. It never drains peaks. The controller joins it before detaching shared memory. See D20 for operational limits.

## 2. Crate & module DAG (strict downward-only dependencies)

Every boundary is enforced by Cargo workspace dependencies **and** `tools/verify/check_boundaries.py`.

| Layer / Module | Path | Language & Guarantees | Allowed Dependencies |
|---|---|---|---|
| **Protocol** | `crates/sz-protocol` | Rust `#![no_std]`, `#![forbid(unsafe_code)]`, `#[repr(C)]` ABI types, refined newtypes, clamping | none |
| **DSP & Ring** | `crates/sz-dsp` | Rust `#![no_std]`, `#![forbid(unsafe_code)]`, lock-free ring index math, latency tuner, peak | `sz-protocol` |
| **Model** | `crates/sz-model` | Rust `#![forbid(unsafe_code)]`, pure state, commands, world events, reducer, reconciler diff, schema migrations | `sz-protocol` |
| **Engine** | `crates/sz-engine` | Rust RT graph executor, immutable graph swap, K-weighted three-second LUFS on request (D40), `AudioProcessor` trait, debug RT-alloc trap, lock-free diagnostic ring | `sz-protocol`, `sz-dsp` |
| **Simulation** | `crates/sz-sim` | Deterministic simulation testing: virtual clock, virtual devices, fault injector, seeded PRNG, trace record/replay | `sz-protocol`, `sz-dsp`, `sz-model`, `sz-engine` |
| **Plug-in Host** | `crates/sz-host` | Native macOS AU (`AudioToolbox`) + MIT Steinberg VST3 SDK 3.8+ behind narrow C ABI, plus separate `sz-vst3-scanner` helper (`com.soundzero.vst3-scanner`) | `sz-protocol`, `sz-engine` |
| **CoreAudio Bridge** | `crates/sz-coreaudio` | Live `CoreAudio` `IOProc`, Mach IPC driver link, `LiveController`, `PluginPool`, volume-keys mirror | `sz-protocol`, `sz-dsp`, `sz-engine`, `sz-model`, `sz-host` |
| **FFI Bridge** | `crates/sz-ffi` | Narrow `extern "C"` bridge (`include/sound_zero_ffi.h`) + `0600` `control.sock` server | `sz-protocol`, `sz-model`, `sz-engine`, `sz-host`, `sz-coreaudio` |
| **Engine CLI** | `crates/sz-engine-cli` | `#![forbid(unsafe_code)]` standalone audio & plug-in diagnostic CLI | `sz-protocol`, `sz-model`, `sz-engine`, `sz-host`, `sz-coreaudio` |
| **Remote CLI** | `crates/sz-ctl` | `#![forbid(unsafe_code)]` pure `control.sock` client (`szctl`, zero audio/driver deps) | none |
| **HAL Driver** | `driver/` | Minimal C `AudioServerPlugIn` (<= 1,650 LOC, D14, D30), maps shared block, follows interface clock, hides on heartbeat timeout | `driver/include/sz_shared_layout.h` (ABI-verified against `sz-protocol`) |
| **UI & Intents** | `app/` | Native macOS 15+ SwiftUI + `AppIntents` (Shortcuts) + `NSViewRepresentable` plug-in editors | `sz-ffi` C header only |

## 3. The 7-layer deterministic factory

Every guideline is implemented as runnable code in this repository from commit 1:

### Layer 1 — Codebase shape (the right thing is the easy thing)
- **Illegal states unrepresentable:** Refined newtypes (`SampleRate`, `BufferFrames`, `ChannelPair`, `GainDb`, `SafetyOffsetFrames`, `SlotIndex`, `ProtocolVersion`) reject invalid values at construction. `RoutingConfig` guarantees non-overlapping output channel pairs and valid input-to-output references by construction.
- **Compile-time RT safety:** `sz-protocol` and `sz-dsp` are `#![no_std]` with no `alloc` crate — heap allocation, mutexes, and blocking syscalls cannot even compile there.
- **Deep modules & file ceilings:** Source files stay focused (soft ceiling 400 lines, enforced in `tools/verify/check_boundaries.py`).

### Layer 2 — Static analysis (catches problems before anything runs)
- Workspace-wide `clippy` pedantic + `unwrap_used`/`expect_used`/`panic`/`indexing_slicing` denied in library crates.
- `rustfmt --check` and `clang-format` for formatting determinism.
- `deny.toml` (`cargo-deny`) for license, advisory, and banned-crate checks.
- `tools/verify/check_boundaries.py` enforcing the crate DAG, `#![no_std]` headers, RT-banned APIs, C/Rust shared layout parity, and file size budgets.
- Dead-code and unused-import compiler denials (`-D dead_code -D unused_imports`) + `cargo-machete` for unused dependencies.

### Layer 3 — Testing (checks behavior on examples & generated inputs)
- **Integration & end-to-end tests** over isolated trivial unit tests.
- **Property-based testing (`proptest`)** on ring wraparound, clock drift/offset arithmetic, shared-memory clamping, and state-machine command sequences.
- **Golden/snapshot testing (`insta`)** for state serialization and versioned migrations.
- **Differential testing** comparing fast RT `f32` DSP/metering against high-precision `f64` reference implementations.
- **Fuzzing (`driver/tests/fuzz_shared_block.c`)** of everything the driver decodes from the app-written shared block (Invariant I3): starts from a valid block so the clock-following path is reached, corrupts chosen fields with NaN/Inf/denormal/extreme or raw bits, and checks each reader's promise (clamped ranges, attenuate-only gain, pre-gain peaks, ring bounds, period-aligned and monotonic timestamps) under ASan + UBSan. The gate runs 20k seeded inputs and fails if the slaved/free-running and alive/dead paths were not all reached; `tools/fuzz-driver.sh [seconds]` runs long, coverage-guided with libFuzzer when Homebrew `llvm` is installed.
- **Mutation testing (`.config/mutants.toml` / `cargo-mutants`)** verifying tests actually catch injected bugs.

### Layer 4 — Formal methods (proves behavior on all inputs)
- **TLA+ (`formal/tla/DriverLifecycle.tla`)** model-checked by TLC to prove Invariant I1 (liveness & safety of attach, heartbeat expiry, crash hide, clean quit, and `coreaudiod` restart).
- **SMT / Z3 (`formal/smt/verify_invariants.smt2`)** proving ring-buffer wraparound indexing, clamping safety, and the I4 latency bound over every reachable wired safety offset. The gate fails unless every `(check-sat)` prints `unsat`.
- **Kani bounded model checking (`#[cfg(kani)] mod proofs`)** in `sz-protocol` (untrusted shared-block decoding is total and clamped for every bit pattern, visibility honours the I1 heartbeat deadlines, every refined type's clamp is valid, channel-pair overlap is symmetric) and `sz-dsp` (ring slot/inspection bounds without overflow, safety range and tuner invariants, the metered peak is finite and covers every sample). 12 harnesses, about 5 s, in the gate; `tools/setup.sh` installs Kani.

### Layer 5 — Runtime verification & deterministic simulation
- **RT allocation trap** in `sz-engine` tests/debug builds: panics immediately if any heap allocation occurs inside an audio callback.
- **Deterministic simulation (`crates/sz-sim`)**: seeded virtual world running audio callbacks, device unplugs, sample-rate jumps, sleep/wake, heartbeat loss, and corrupted shared memory in milliseconds — with full trace recording and exact seed replay.
- **Lock-free RT-to-main diagnostic ring** for structured observability without blocking audio.

### Layer 6 — The feedback loop
- Single hermetic entrypoint `./tools/gate.sh` running every fast check in seconds (`--full` adds mutation testing).
- GitHub Actions CI (`.github/workflows/ci.yml`) running the exact same gate.

### Layer 7 — Agent judgment (the minimal sliver)
- `AGENTS.md` contains **only** rules no deterministic tool above can decide.
- `evals/` contains a lightweight evaluation harness to verify whether rules/skills measurably improve outcomes before keeping them.

## 4. Build stages

| Stage | Goal | Proof |
|---|---|---|
| **0** | 7-layer factory, specs, `sz-protocol`, `sz-dsp`, `sz-model`, `sz-engine`, `sz-sim`, `sz-ffi`, TLA+/Z3 proofs, driver/app skeletons | `./tools/gate.sh` green end-to-end |
| **1** | Minimal `SoundZero.driver` + CLI audio runner: system sound flows end-to-end with clock following & hide-on-crash | Added latency `<= 2.0 ms` @ 64 frames (Z3 Proof 4; [loopback probe](RME-BENCH.md)); `kill -9` restores output `<= 2 s`; 30 min 0 dropouts (`tools/verify/test_soak_live.py`: -60 dBFS tone through the driver, fails on any late callback, stalled callbacks, non-ACTIVE state, recovery event or missing tone; `--passive` watches daily listening instead; passed 2026-12-12: 30 min on built-in speakers, 64 frames, 0 dropouts, tone on the meter in 305/305 samples; [Babyface investigation](RME-RESULTS.md)) |
| **2** | Resilience & hardware inputs + secondary output pairs on one interface | Scripted unplug, rate-change, sleep/wake, `coreaudiod` restart + tone-routing proofs |
| **3** | Native AU + MIT VST3 plug-in hosting, out-of-process scan, safe-mode blocklist, preset save/recall | Tone through plug-in verifies gain/state; crash-plugin test passes I7 |
| **4** | Native macOS SwiftUI overhaul (menu-bar popover + compact horizontal signal-flow workspace, adaptive Light/Dark) + `AppIntents` Shortcuts | Accessibility/VoiceOver audit: `swift tools/verify/ax_audit.swift` opens the real panel, expands every row and Settings, and fails on any control without a spoken name, or any pressable/adjustable element under a role VoiceOver cannot announce (needs an unlocked screen; passed 2026-12-12, 18 controls, after the volume slider moved from AXUnknown to a real AXSlider). UI policy tests (`test_app_policies.sh`) replaced snapshot tests when D12 moved the UI to the menu-bar panel |
| **5** | Signing, `.pkg` installer, login item, uninstall, daily-driver cutover (D17: `tools/package.sh`, `tools/uninstall.sh`) | Package payload test in the gate (`test_pkg.sh`); live clean-install test `sudo tools/verify/test_install_live.sh` (uninstall → `installer -pkg` → owners/receipts/signatures/driver registered/app attached → shipped uninstaller leaves nothing → reinstall; root-only, outside the gate; passed 2026-12-12 on macOS 27.2.1, same Mac with settings kept, not yet a fresh VM); **Done 2026-12-12:** Jorge switched daily listening to Sound Zero |
