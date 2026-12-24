# Agent Guidelines

`./tools/gate.sh` already enforces whatever a compiler, lint, test, simulation or proof can decide. This file holds only what those tools cannot see, so keep it short.

Read [docs/SPEC.md](docs/SPEC.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) before changing an invariant or a module boundary. They say which check enforces each one.

1. **Push new failure modes down the stack.** After fixing a subtle bug, ask which layer (1–6) can forbid that whole class: a refined type, a boundary rule, a property or simulation test, a TLA+ or Z3 invariant. A note here depends on someone reading it; a check does not.
2. **Explain non-obvious architectural changes to the owner first,** briefly and with a plain systems analogy, because the owner judges the behaviour and not the diff. Record the trade-off in [docs/DECISIONS.md](docs/DECISIONS.md) in the same commit.
3. **Stay inside v1.** Multi-clock resampling, per-app plug-in chains or routing, a virtual microphone and JUCE need an entry in `docs/DECISIONS.md` first, because each one breaks the single-clock design or the driver's size budget.
4. **No speculative abstractions.** Add an interface or FFI function when a real caller needs it, because every FFI function is an ABI to keep in step on both sides.
5. **Run `./tools/gate.sh` before calling a task done or pushing,** and say so if any check was skipped or red. There is no hosted CI (D41), so nothing else catches a bad push. The Stop hook runs only the quick part, `./tools/check.sh`.
6. **Ask before anything that interrupts the owner's audio,** because this Mac is their daily listening and recording setup. That covers the driver install scripts, which restart Core Audio for every app, and most of `tools/verify/live/`. The [verify skill](.claude/skills/verify/SKILL.md) lists which.
