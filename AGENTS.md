# Agent Guidelines (Layer 7 — Minimal Judgment Only)

Anything verifiable by the compiler, clippy, `cargo-deny`, `tools/verify/check_boundaries.py`, tests, TLA+, Z3, or `sz-sim` is enforced by `./tools/gate.sh` and is **intentionally omitted here**. Keep this file short and eval-tested (see `evals/`).

## Before making changes
1. Read [docs/SPEC.md](docs/SPEC.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) before altering invariants or boundaries.
2. Never modify `/Users/jgc/zero-hijack` (it is the reference implementation and daily driver).
3. Never install, remove, or restart `ZeroHijack.driver` or anything under `com.zerohijack.*`.

## Judgment rules (not mechanizable by tools)
1. **Push new failure modes down the stack.** When you fix a subtle bug, ask which layer (1–6) can permanently forbid that class of bug (a refined type, a boundary rule, a property/simulation test, a TLA+/Z3 invariant) before adding prose here.
2. **Preserve behavioral clarity for the owner.** Before a non-obvious architectural change, briefly explain what changes and why using clear systems analogies; keep docs updated in the same commit (`docs/DECISIONS.md` for trade-offs).
3. **Respect the v1 boundary.** Do not introduce multi-clock resampling, per-app mixing, virtual mic output, or JUCE without an explicit entry in `docs/DECISIONS.md`.
4. **No speculative abstractions.** Add an interface or FFI function only when a real caller needs it.
5. **Run `./tools/gate.sh` before finishing any task.** Do not report work complete while any gate check is skipped or red.
