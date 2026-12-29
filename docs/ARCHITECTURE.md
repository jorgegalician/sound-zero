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
              │    (menu-bar panel,             (C ABI)    pure reducer  │
              │     Rack + Matrix)                         + reconciler  │
              │                                                          │
              │  Worker Threads (scans, file IO, notifications)          │
              │    Never mutate state; emit typed WorldEvents only.      │
              └──────────────────────────────────────────────────────────┘
```

The version 5 shared block publishes a contiguous valid interval and a ring epoch. The producer invalidates old slots before reuse. The consumer rechecks the interval and epoch after copying atomically and conceals a failed read without waiting. The clock holds a coherent recent anchor across a busy publication and preserves timestamp order within a seed.

The block also holds a second ring, from the app to the driver, for the Sound Zero input
device (D56). `CompiledGraph::render_sends_rt` adds the processed hardware inputs up after the
outputs, and the callback writes them under the sample numbers of the block being played. The
driver reads only what lies inside the published interval and checks it again after copying.

A microphone of another device runs on its own clock (D58). Its callback writes a ring, and the
output callback reads that ring through a windowed-sinc resampler whose speed is corrected by at
most 0.5 % to keep their distance constant (`csrc/sz_ca_mic.h`). `controller/mics.rs` decides which
microphones are open, and `controller/input_claim.rs` which input the Mac uses. System audio and the
playing interface's own inputs never pass through a resampler.

The controller chooses the initial virtual safety request once the actual hardware
block and native safety are known. At 48 kHz on a 32-frame USB output the
[phase allowance](DECISIONS.md#d25-budget-for-asynchronous-producer-phase-on-short-usb-blocks-amends-d20-and-d24)
can raise the learned minimum within 96 frames. The hardware callback never
waits for the writer. Incident snapshots retain the committed range, write
advance, initial prefix and callback spacing without recording samples.

The controller owns the only mutable application state. When an app attenuation exists, a session worker receives volume snapshots, resolves new client identities independently of the UI, and writes generation-tagged gains. It never drains peaks. The controller joins it before detaching shared memory. See D20 for operational limits.

## 2. Crate & module DAG (strict downward-only dependencies)

Every boundary is enforced by Cargo workspace dependencies **and** `tools/verify/gate/check_boundaries.py`.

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
| **HAL Driver** | `driver/` | Minimal C `AudioServerPlugIn` (<= 1,800 LOC, D14, D30, D56), maps shared block, follows interface clock, hides on heartbeat timeout | `driver/include/sz_shared_layout.h` (ABI-verified against `sz-protocol`) |
| **UI & Intents** | `app/` | Native macOS 15+ SwiftUI + `AppIntents` (Shortcuts) + `NSViewRepresentable` plug-in editors | `sz-ffi` C header, and Sparkle in `Platform/AppUpdates.swift` only (D48) |

## 3. The 7-layer deterministic factory

Every guideline is implemented as runnable code in this repository from commit 1:

### Layer 1 — Codebase shape (the right thing is the easy thing)
- **Illegal states unrepresentable:** Refined newtypes (`SampleRate`, `BufferFrames`, `ChannelPair`, `RouteGainDb`, `SafetyOffsetFrames`, `RingCapacityFrames`) reject invalid values at construction. `AppState::validate` rejects overlapping output channel pairs and unknown input references, and every reducer transition must pass it.
- **Compile-time RT safety:** `sz-protocol` and `sz-dsp` are `#![no_std]` with no `alloc` crate — heap allocation, mutexes, and blocking syscalls cannot even compile there.
- **Deep modules & file ceilings:** Source files stay focused (soft ceiling 400 lines, enforced in `tools/verify/gate/check_boundaries.py`).

### Layer 2 — Static analysis (catches problems before anything runs)
- Workspace-wide `clippy` pedantic + `unwrap_used`/`expect_used`/`panic`/`indexing_slicing` denied in library crates.
- `rustfmt --check` for formatting determinism.
- `deny.toml` (`cargo-deny`) for license, advisory, and banned-crate checks.
- `tools/verify/gate/check_boundaries.py` enforcing the crate DAG, `#![no_std]` headers, RT-banned APIs, C/Rust shared layout parity, and file size budgets.
- Dead-code and unused-import compiler denials (`-D dead_code -D unused_imports`).

### Layer 3 — Testing (checks behavior on examples & generated inputs)
- **Integration & end-to-end tests** over isolated trivial unit tests.
- **Property-based testing (`proptest`)** on reducer command sequences, the app-list rule and metering. Ring, clock-tuner and shared-memory bounds are proved for every input in Layer 4 instead.
- **Golden/snapshot testing (`insta`)** for state serialization and versioned migrations.
- **Differential testing** comparing fast RT `f32` DSP/metering against high-precision `f64` reference implementations.
- **Fuzzing (`driver/tests/fuzz_shared_block.c`)** of everything the driver decodes from the app-written shared block (Invariant I3): starts from a valid block so the clock-following path is reached, corrupts chosen fields with NaN/Inf/denormal/extreme or raw bits, and checks each reader's promise (clamped ranges, attenuate-only gain, pre-gain peaks, ring bounds, period-aligned and monotonic timestamps) under ASan + UBSan. The gate runs 20k seeded inputs and fails if the slaved/free-running and alive/dead paths were not all reached; `tools/fuzz-driver.sh [seconds]` runs long, coverage-guided with libFuzzer when Homebrew `llvm` is installed.
- **Mutation testing (`.config/mutants.toml` / `cargo-mutants`)** verifying tests actually catch injected bugs.

### Layer 4 — Formal methods (proves behavior on all inputs)
- **TLA+ (`formal/tla/DriverLifecycle.tla`)** model-checked by TLC to prove Invariant I1 (liveness & safety of attach, heartbeat expiry, crash hide, clean quit, and `coreaudiod` restart).
- **SMT / Z3 (`formal/smt/verify_invariants.smt2`)** proving ring-buffer wraparound indexing, clamping safety, and the I4 latency bound over every reachable wired safety offset. The gate fails unless every `(check-sat)` prints `unsat`.
- **Kani bounded model checking (`#[cfg(kani)] mod proofs`)** in `sz-protocol` (untrusted shared-block decoding is total and clamped for every bit pattern, visibility honours the I1 heartbeat deadlines, every refined type's clamp is valid, channel-pair overlap is symmetric) and `sz-dsp` (ring slot/inspection bounds without overflow, safety range and tuner invariants, the metered peak is finite and covers every sample). 14 harnesses in the gate; `tools/setup.sh` installs Kani.

### Layer 5 — Runtime verification & deterministic simulation
- **RT allocation trap** in `sz-engine` tests/debug builds: panics immediately if any heap allocation occurs inside an audio callback.
- **Deterministic simulation (`crates/sz-sim`)**: seeded virtual world running audio callbacks, device unplugs, sample-rate jumps, sleep/wake, heartbeat loss, and corrupted shared memory in milliseconds — with full trace recording and exact seed replay.
- **Lock-free RT-to-main diagnostic ring** for structured observability without blocking audio.

### Layer 6 — The feedback loop
- Single hermetic entrypoint `./tools/gate.sh` running every fast check in seconds (`--full` adds mutation testing).
- `./tools/check.sh` is the gate's quick first part. A Claude Code Stop hook runs it, so an agent cannot end a turn on red checks (D47).
- The gate runs on the developer's Mac only; there is no hosted CI (D41).

### Layer 7 — Agent judgment (the minimal sliver)
- `AGENTS.md` contains **only** rules no deterministic tool above can decide.
- `.claude/` holds the agent setup: permission rules, the Stop hook and the `verify` skill. `REVIEW.md` tells a reviewer what failure means here (D47).
- `evals/` describes cases for judging those rules. The gate checks that each case is well formed; nothing runs them yet.

## 4. Checks outside the gate

These need a real Mac session, audio hardware or root, so the gate cannot run them.

| Check | Command | Last result |
|---|---|---|
| Added latency `<= 2.0 ms` at 64 frames | [Loopback probe](benchmarks/RME-BENCH.md) (Z3 Proof 4 covers the arithmetic in the gate) | [Babyface investigation](benchmarks/RME-RESULTS.md) |
| No dropouts in 30 minutes | `tools/verify/live/test_soak_live.py`: plays a -60 dBFS tone through the driver and fails on any late callback, stall, non-ACTIVE state, recovery event or missing tone. `--passive` watches daily listening instead | Passed 2026-12-12: built-in speakers, 64 frames, tone on the meter in 305/305 samples |
| VoiceOver audit | `swift tools/verify/live/ax_audit.swift`: opens the real panel, expands every row and Settings, and fails on any control without a spoken name or with a role VoiceOver cannot announce. Needs an unlocked screen | Passed 2026-12-12, 18 controls |
| Clean install and uninstall | `sudo tools/verify/live/test_install_live.sh`: uninstall, install the `.pkg`, check owners, receipts, signatures and driver attach, run the shipped uninstaller, reinstall | Passed 2026-12-12 on macOS 27.2.1, same Mac with settings kept, not yet a fresh VM |
