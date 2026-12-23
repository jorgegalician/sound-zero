# Sound Zero

Low-latency macOS system & hardware audio routing through AU and VST3 plug-in chains, built from commit 1 around a 7-layer deterministic verification architecture and a native SwiftUI interface.

## Start here

- [docs/SPEC.md](docs/SPEC.md) — Product scope, non-negotiable invariants (I1–I9), v1 boundaries, and side-by-side identifiers.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Crate DAG, 3-thread model, FFI contracts, and the 7-layer verification factory.
- [Rack + Matrix · approved UI North Star](docs/UI-NORTH-STAR.md) — Start here for the next native UI implementation. Includes the [offline prototype](docs/rack-matrix.html), reference screens and acceptance checks.
- [docs/DECISIONS.md](docs/DECISIONS.md) — Append-only architectural decision log.
- [AGENTS.md](AGENTS.md) — Minimal agent rules (only what deterministic tools cannot decide).

## Upgrading the audio path

Use the combined installer for protocol 3. The app and HAL driver must match. Installing restarts Core Audio and can interrupt playback. The app keeps existing settings. [Audio continuity checks](docs/AUDIO-CONTINUITY.md) explains Bluetooth timing, counters and the listening test.

## Verification gate

Every change must pass the single deterministic gate:

```sh
./tools/gate.sh                     # Fast loop: fmt, clippy, boundaries, C ABI, unit/proptest/snapshot/diff/E2E/sim, Z3, TLA+, Swift build
./tools/gate.sh --full              # Adds mutation testing (cargo-mutants)
./tools/build-app.sh --install --restart  # Builds, signs, installs /Applications/Sound Zero.app + szctl, and restarts the app
./tools/package.sh                  # Builds build/SoundZero-<version>.pkg (driver + app); signs/notarizes when Developer ID is set up (D17)
sudo ./tools/uninstall.sh [--purge] # Removes app, driver, szctl link and receipts (--purge also deletes settings)
./tools/verify/verify_live_app.sh   # Restarts Sound Zero.app via szctl and asserts live telemetry, safety floor, and bypass control
```

## CLI tools

- **`szctl`** (`crates/sz-ctl`, linked at `/usr/local/bin/szctl` by the installer, staged at `/Users/Shared/SoundZero/szctl` by dev builds & bundled in `Sound Zero.app/Contents/MacOS/szctl`) — Zero-audio remote control CLI for the running `Sound Zero.app` over an owner-only (`0600`) Unix domain socket (`~/Library/Application Support/SoundZero/control.sock`). Supports `status [--json]`, `bypass`, `output-bypass`, `device`, `preset`, `diagnostics`, `quit`, and `restart`.
- **`sz-engine-cli`** (`crates/sz-engine-cli`) — Standalone headless CoreAudio engine and AU/VST3 plug-in probe harness (`devices`, `plugins`, `run`, `check`). Never used to control the GUI app.

## Layout

- `crates/sz-protocol` — `#![no_std]` `#![forbid(unsafe_code)]` shared ABI structs, refined newtypes, untrusted-input clamping.
- `crates/sz-dsp` — `#![no_std]` `#![forbid(unsafe_code)]` lock-free ring index math, safety-offset latency tuner, peak metering.
- `crates/sz-model` — Pure state, commands, world events, deterministic reducer, reconciler diff, versioned state migrations.
- `crates/sz-engine` — Real-time audio graph executor, immutable graph handoff, on-request LUFS-S, debug RT-allocation trap, lock-free diagnostic ring.
- `crates/sz-sim` — Seeded deterministic simulation testing (virtual clock, devices, faults, trace replay).
- `crates/sz-ffi` — Narrow `extern "C"` bridge for SwiftUI + ABI layout checks.
- `driver/` — Minimal C CoreAudio `AudioServerPlugIn` sharing `sz_shared_layout.h`.
- `host/` — Native macOS AU (`AudioToolbox`) + MIT Steinberg VST3 SDK 3.8+ plug-in host shim.
- `app/` — Native macOS 15+ SwiftUI app & `AppIntents` (macOS Shortcuts).
- `formal/` — TLA+ lifecycle model (`formal/tla/`) and Z3 SMT invariant proofs (`formal/smt/`).
- `tools/` — Verification gate, boundary checker, and setup scripts.
- `evals/` — Evaluation harness for validating agent rules & skills.
