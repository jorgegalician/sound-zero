# Sound Zero

Low-latency macOS system & hardware audio routing through AU and VST3 plug-in chains, built from commit 1 around a 7-layer deterministic verification architecture and a native SwiftUI interface.

## Start here

- [docs/SPEC.md](docs/SPEC.md) — Product scope, non-negotiable invariants (I1–I9), v1 boundaries, and side-by-side identifiers.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Crate DAG, 3-thread model, FFI contracts, and the 7-layer verification factory.
- [Rack + Matrix · approved UI North Star](docs/UI-NORTH-STAR.md) — The design the app implements (D23). Includes the [offline prototype](docs/rack-matrix.html), reference screens and acceptance checks.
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

- **`szctl`** (`crates/sz-ctl`, linked at `/usr/local/bin/szctl` by the installer, staged at `/Users/Shared/SoundZero/szctl` by dev builds & bundled in `Sound Zero.app/Contents/MacOS/szctl`) — Zero-audio remote control CLI for the running `Sound Zero.app` over an owner-only (`0600`) Unix domain socket (`~/Library/Application Support/SoundZero/control.sock`). `szctl --help` lists the commands.
- **`sz-engine-cli`** (`crates/sz-engine-cli`) — Standalone headless CoreAudio engine and AU/VST3 plug-in probe harness (`devices`, `plugins`, `run`, `check`). Never used to control the GUI app.

## Layout

`crates/` holds the Rust workspace, `driver/` the C HAL driver, `app/` the SwiftUI app, `formal/` the TLA+ and Z3 proofs, `tools/` the build, install and verification scripts, and `evals/` the agent rule checks. The [module table](docs/ARCHITECTURE.md#2-crate--module-dag-strict-downward-only-dependencies) says what each crate may depend on.
