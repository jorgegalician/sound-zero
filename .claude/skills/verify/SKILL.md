---
name: verify
description: Check a Sound Zero change by running the real thing (UI journeys, szctl, the installed app). Use after changing app, Rust core, driver or tools code, and before committing.
---

# Verify a change

The goal is evidence that the changed behaviour works and that a wrong input still fails. Tests passing is not enough on its own. Needs macOS 15 or later on Apple silicon.

## 1. Set up (fresh clone or worktree)

`./tools/setup.sh` installs Kani and downloads `.tools/tla2tools.jar`. It does not install Rust, `z3`, `cargo-deny` or Java.

## 2. Exercise what changed, without touching the owner's audio

These use throwaway settings, sockets and synthetic signals.

| Changed | Run |
|---|---|
| A UI journey | `./tools/verify/gate/run_journeys.py --id <id>` (`--list` shows the IDs, [the map](../../../docs/UI-VERIFICATION.md) says what each must do) |
| How a screen looks | `./tools/verify/gate/test_ui_visual.sh --render-only <dir>`, then open the PNGs and look at them |
| App state or `szctl` | `./tools/verify/gate/test_ui_cli_bidirectional.sh` |
| What the driver reads from shared memory | `./tools/fuzz-driver.sh 60` |
| Packaging or uninstall | `./tools/verify/gate/test_pkg.sh` |

Also try one thing that should be rejected, such as an out-of-range gain or a locked mirrored route, and show the error.

A failed visual test writes actual, expected and diff images to `build/ui-visual-diffs/`. A baseline is the design reference (D43), so show the owner the difference and let them decide on `--update-baselines`.

## 3. Run the gate

`./tools/gate.sh` must end with `ALL SOUND-ZERO GATES PASSED.`

## 4. Put it in the running app

After changing app, Rust core or driver code, the owner tries it straight away, so finish with:

```sh
./tools/build/build-app.sh --install --restart   # audio drops out briefly while the app restarts
szctl status                                     # quote this in the report
```

- Relaunch with `szctl restart`, not `open`. An app opened from an agent's shell inherits the session's environment and is killed when the turn ends.
- This does not update the installed driver. If the driver changed, the app reports `BadVersion` or keeps the old behaviour until the driver is reinstalled. Ask the owner to do that.

## Live checks: ask first

They use the real driver and output, so the owner may be listening or recording.

| Script in `tools/verify/live/` | Effect |
|---|---|
| `verify_live_app.sh` | Restarts the app and toggles bypass |
| `test_apps_live.sh` | Plays a quiet tone and restarts the app |
| `test_soak_live.py` | Plays a quiet tone for 30 minutes (`--passive` only watches) |
| `test_kill9_hide.sh` | Starts and kills a second engine |
| `rme_bench.py` | Needs the interface to itself; read `docs/benchmarks/RME-BENCH.md` |
| `ax_audit.swift` | Opens and clicks through the real panel; needs an unlocked screen |
| `test_install_live.sh` | Root. Uninstalls, reinstalls and restarts Core Audio three times |

`test_i8_reject_live.sh` does not disturb the running app. `tools/install/*.sh` and `sudo` always need the owner.

## Report

Say what you ran, show the output or screenshot, and list what you could not check and why. Missing hardware or permission is "blocked", not "pass".
