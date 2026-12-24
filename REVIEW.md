# Review instructions

Failure in this repo means the Mac goes silent (I1), the audio thread waits or allocates (I2), or the driver can crash `coreaudiod` (I3). Those are always Important. So is losing or overwriting the user's saved settings (I6). [docs/SPEC.md](docs/SPEC.md) defines the invariants.

- A claim about behaviour needs a file and a line as evidence.
- If a bug is part of a pattern, say so, so that every case gets fixed.
- When `driver/` or `sz_shared_layout.h` changes, check that every value read from shared memory is clamped before use, and that the Rust and C sides still agree.
- When device selection, mute or reopening changes in `sz-coreaudio` or `sz-model`, trace unplug, sleep/wake and a Bluetooth profile switch. Most past regressions came from there.
- When persisted state changes, check that an older `state.json` still loads.
- Flag a change that makes a check weaker: a raised budget, a removed proof, a looser assertion or an updated screen baseline without a stated reason.
- Skip `Cargo.lock`, `third_party/`, `docs/benchmarks/data/` and anything `./tools/gate.sh` already checks.
- Style and naming are a Nit. Report five of those at most.
