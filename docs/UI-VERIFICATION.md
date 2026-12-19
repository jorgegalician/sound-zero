# Rack + Matrix verification plan

This is part of the [approved UI handoff](UI-NORTH-STAR.md). The map describes the target native app. The new tests and CLI capabilities below are work for the implementation agent. Build verification alongside each feature so a later agent can reproduce a failure without this conversation.

## Where to start today

- Read the [feature audit](design-audit.md) for existing behavior. Compare the [interactive reference](rack-matrix.html) and the [seven captures](ui-reference/) with the native build. Preserve the reference files.
- The installed command is `szctl` ([CLI](../crates/sz-ctl/src/main.rs), [app controls](../crates/sz-ctl/src/apps_cmd.rs)). With a running app, `szctl status --json` and `szctl apps --json` are read-only starting points. Check the build and socket before exercising anything. A globally installed binary may belong to a different checkout.
- [App policy checks](../tools/verify/test_app_policies.sh) run in [the gate](../tools/gate.sh). The [AX audit](../tools/verify/ax_audit.swift) uses the real menu bar and checks reachable controls, roles, names and slider values. It needs an unlocked Mac and Accessibility access. Expand it to assert which screens and controls were reached. A nonzero control count alone cannot detect a missing screen.
- Review [live app](../tools/verify/verify_live_app.sh) and [app volume](../tools/verify/test_apps_live.sh) tests before reuse. Keep tests that affect routing, installed software, user presets or system audio isolated from everyday sessions. Default to disposable settings, deterministic devices, synthetic signals, a test plug-in and a dedicated socket. Fail closed if the target is ambiguous. Restore the initial state on success, failure and cancellation.

## Feature map

Start at the menu-bar item with a known fixture. Each ID identifies a repeatable journey. Use the first column as a durable key in test names, reports and documentation. The paths name user actions. Bind them to stable accessibility identifiers in the native build. Resolve dynamic rows and cells by identity, including both ends of a route. Never rely on coordinates, array position or localized labels alone.

| ID | Navigate and act | What must be observable |
| --- | --- | --- |
| shell | Menu bar → open → pin → drag → unpin → dismiss → reopen | Main peaks, rate, latency, dropouts, top anchoring, focus and transient dismissal work. Rack opens on first visit. |
| device | Rack → Outputs → Main → device → drawer → pair | Test speakers and an interface. The horizontal slider and volume keys change supported hardware. On device is disabled otherwise. Test unavailable pairs and fallback. |
| pairs | Rack → Main + → secondary drawer → remove. Inputs → first + → add through limit → remove | Unique free pairs, four-input cap, empty and exhausted states, protected Main, no stale routes. System stays last. |
| mirror | Secondary drawer → uncheck Mirror main → edit sources and gains → check → Matrix → Rack → uncheck | New secondary starts mirrored. One checkbox. Locked cells while mirrored. Main post-chain signal runs through secondary FX. Independent mix returns intact. |
| apps | Rack → System disclosure → star app → adjust volume → mute → unmute → zero → reopen | Separate app peaks and attenuation, other app unchanged, mute silences the app and keeps its slider (unmute restores it; moving the slider unmutes), 2 s activity and 10 s retention with a test clock, favorites persist. Matrix sees one System source. |
| meters | Feed distinct L/R peaks and a clip → clear hold → bypass → hide panel | Vertical stereo levels, hold, clip reset, dimming and spoken readings agree with signal. Updates stop while hidden. |
| chain | Output, input and System chevrons → Chain → search → add two slots → reorder → editor → remove | One drawer plus independent app disclosure. Verify AU and VST3, editor returns to same drawer, keyboard reorder, failure, block and unblock. |
| bypass | Empty chain → add slot → slot power → Chain icon → footer Bypass all → clear last slot | Separate effects on signal and state. One named icon below Chain only while populated. Empty clears chain bypass. |
| route | Independent output → Gain… → Matrix → + → drag → arrow → slider → Mute → Disconnect → reconnect → Rack | Correct output selected. Start at 0 dB. Verify 1 dB steps, −60 dB floor, mute retains route, disconnect removes it, reconnect at unity. Other destinations unchanged. |
| monitor | Rack → output drawer → listening mode → Matrix → switch output and return | Stereo, Mono, Left, Right and Side agree across views and affect the intended output. Verify the approved DSP equations with independent channel signals. |
| picker | Either footer → preset name → saved preset → Default | Picker dismisses. Protected Default empties only Main FX and clears its chain bypass. Routing, gains, other chains, device, levels and modes survive. |
| manage | Either footer → Manage presets → type draft → select several presets → save as → modify → save → duplicate → delete | Manager stays open during recall. Checkmark, footer, plug-in state and modified marker update. Draft and focus survive. Test empty list, name collisions and restart. |
| keys | Matrix → select output → ⌘K → search → arrows → Return. Repeat with Escape | Correct Rack drawer opens. Guard invalid selection. Escape closes innermost layer first. Test tab order, focus return and keyboard alternatives for drag. |
| settings | Gear → Settings → return via Rack or Matrix | Buffer restrictions, login, driver status, consent, diagnostics, recovery, uninstall choices and quit remain reachable. No Done or I/O & FX shortcuts. Exercise destructive flows in isolation only. |
| recovery | First run → decline or consent in fixture → unplug → sleep/wake → relaunch | No silent consent. Check safe fallback, restoration, migration of legacy routes to unity, saved state and actionable errors. Verify preset and bypass Shortcuts. |

## Extend szctl for repeatable verification

Keep the existing command name, scripts and owner-only socket compatible. Preserve the zero-audio CLI boundary. Implement queries and mutations through the same validated commands and published state used by the app. Keep UI navigation in the native accessibility runner. Do not expose a general test backdoor in the shipping app.

1. Provide discoverable help and machine-readable capabilities, build identity and versioned JSON state. Include stable IDs, available pairs, volume capability, app levels, chains and slots, bypass scopes, presets, routes, gains, mute, mirror, listening modes, meters and errors. Distinguish unavailable, disconnected, muted and unity. Bound telemetry collection.
2. Fill control gaps for the map. Support explicit set operations, enumeration and readback for each mutable audio feature, including individual connections and preset management. Preserve existing commands. Use stable IDs for ambiguous names. Reject invalid ranges, locked routes and stale targets with actionable errors, nonzero exits and no partial changes.
3. Give agents a bounded way to wait for applied state or a revision, with timeout diagnostics. Exercise the actual CLI against a disposable control endpoint in tests. Cover compatibility, unavailable app, invalid data and permission failures. Document exact runnable commands, example JSON and cleanup for each journey once implemented.
4. Provide one documented command to list journeys, run one by ID or run all safe journeys with a deterministic fixture. Emit structured per-ID results, expected and actual state, failed step, build, fixture, reproduction command and local artifact paths. Redact personal app/device data in shared reports. Have the gate detect missing, duplicate or unbound journeys. Update the map and command help with each UI change.

## What counts as evidence

- **Interaction.** Drive visible controls through AX or native UI tests and assert both the visible result and independent CLI readback. Reverse direction for external changes. Verify navigation, selected and disabled states, focus, spoken values and recovery. A CLI-only pass cannot establish that a button works.
- **Audio.** Test the reducer, persistence, socket, graph and render output at the lowest relevant layers. For example, send a known signal to two independent unity outputs with no FX. Set one route to −6 dB, wait for smoothing and measure its amplitude ratio near 0.5012 while the other stays at 1. Mute and disconnect should both silence that contribution but differ in state. Test asymmetric L/R signals, mirror tap order, clipping, rapid edits and restart.
- **Appearance.** Match all seven captures with stable fonts, scale, fixture, time and meter values. Review the initial native baselines against the approved design. Compare future native renders on a pinned environment, save actual, expected and diff images on failure, and require explicit review for baseline updates. Also check long names, constrained height, scrolling, reduced motion and keyboard focus. Never mask entire controls to quiet a diff.
- **Completion.** Run deterministic regression checks in `./tools/gate.sh`. Keep separate, documented runs for unlocked desktop and real hardware coverage. Demonstrate that representative regressions fail the appropriate test. Report pass, fail or blocked per journey with evidence. Missing permissions, hardware or fixtures must never produce a pass. Keep the gate fully green and disclose outstanding live checks.

## Running the safe verification suite

All safe regression checks use disposable settings (`SZ_DATA_DIR`), isolated sockets (`SZ_CONTROL_SOCK`), and deterministic fixtures so they never alter your daily audio setup:

- **One command to run all 15 safe journeys:** `./tools/verify/run_journeys.py` (add `--json` for structured output; `--list` to inspect IDs and bound `AccessibilityID`s; `--check-map` to validate docs/AX/baseline/CLI sync).
- **Reproduce one failing journey:** `./tools/verify/run_journeys.py --id <id>` (for example `./tools/verify/run_journeys.py --id route`).
- **Full verification gate (Layers 2–7):** `./tools/gate.sh`.
- **Native visual regression (7 reference screens + 2 edge cases):** `./tools/verify/test_ui_visual.sh` (diff artifacts land in `build/ui-visual-diffs/<screen>/`; update baselines only after explicit visual review via `./tools/verify/test_ui_visual.sh --update-baselines`).
- **Bidirectional native Swift UI Store ↔ `szctl` CLI check:** `./tools/verify/test_ui_cli_bidirectional.sh`.
- **Unlocked desktop Accessibility audit (separate live check):** `swift tools/verify/ax_audit.swift` (requires an unlocked desktop, Accessibility permission, and a running build of `Sound Zero.app`).

## Runnable `szctl` examples (isolated socket)

Point `szctl` at an isolated or running socket via `--socket <path>` (or `SZ_CONTROL_SOCK`):

```bash
# Discover capabilities, protocol version and build identity
szctl --socket "$SOCK" --json capabilities

# Read versioned state + normalized route matrix (unity | attenuated | muted | disconnected | mirrored)
szctl --socket "$SOCK" --json state
szctl --socket "$SOCK" --json routes

# Explicit controls (each returns updated state or exits nonzero with actionable error)
szctl --socket "$SOCK" input add in-synth 2 "Synth"
szctl --socket "$SOCK" output add out-phones 2 "Phones"           # starts mirrored
szctl --socket "$SOCK" output mirror out-phones off               # unlocks independent routes
szctl --socket "$SOCK" route connect out-phones in-synth          # connects at 0 dB
szctl --socket "$SOCK" route gain out-phones in-synth -6          # -6 dB attenuation
szctl --socket "$SOCK" route gain out-phones in-synth mute        # retains connection at 0.0
szctl --socket "$SOCK" route disconnect out-phones in-synth       # removes connection
szctl --socket "$SOCK" output monitor primary side                # stereo|mono|left|right|side
szctl --socket "$SOCK" preset save "Nearfield"
szctl --socket "$SOCK" preset duplicate "Nearfield" "Nearfield copy"
szctl --socket "$SOCK" preset default                             # protected empty Main chain

# Bounded wait (exit 0 on match, exit 3 with diagnostics on timeout)
szctl --socket "$SOCK" --json wait --field state.global_bypass --equals false --timeout-ms 2000

# Cleanup (restores initial state in disposable test fixture)
szctl --socket "$SOCK" output remove out-phones
szctl --socket "$SOCK" input remove in-synth
```

Example `capabilities --json` excerpt:
```json
{
  "product": "Sound Zero",
  "control_protocol_version": 2,
  "schema_version": 1,
  "monitor_modes": ["stereo", "mono", "left", "right", "side"],
  "route_gain": { "min_db": -60, "max_db": 0, "supports_mute": true, "unity_db": 0 },
  "max_hardware_inputs": 4
}
```

Example `routes --json` entry:
```json
{
  "output_id": "out-phones",
  "input_id": "in-synth",
  "status": "attenuated",
  "connected": true,
  "mirrored": false,
  "gain_db": -6
}
```

On macOS 15 with a 2× main screen the native renderer uses the separate
`baselines-macos15-2x` set reviewed from clean commit `cdb1026` on 15.7.9.
The choice uses the OS and screen before rendering. Resizing the images would
change text rasterization. Both environments use the same strict pixel test.
