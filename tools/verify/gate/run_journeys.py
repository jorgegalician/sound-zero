#!/usr/bin/env python3
"""
Deterministic 15-journey verification runner for Sound Zero Rack + Matrix (`docs/UI-VERIFICATION.md`).

Usage:
  ./tools/verify/gate/run_journeys.py --list [--json]          # Discover all 15 journeys
  ./tools/verify/gate/run_journeys.py --check-map              # Verify 1:1 sync with docs/UI-VERIFICATION.md, AX IDs & CLI help
  ./tools/verify/gate/run_journeys.py --id <journey> [--json]  # Run one journey in isolation
  ./tools/verify/gate/run_journeys.py [--all-safe] [--json]    # Run all 15 safe deterministic journeys

All journeys run with disposable fixtures/sockets and never touch the owner's daily audio setup.
Personal paths (HOME) are redacted in structured reports.
"""

from __future__ import annotations

import argparse
import json
import os
import pathlib
import re
import subprocess
import sys
import time
from dataclasses import dataclass, field

ROOT = pathlib.Path(__file__).resolve().parents[3]
VERIFICATION_DOC = ROOT / "docs" / "UI-VERIFICATION.md"
UI_POLICIES = ROOT / "app" / "Sources" / "SoundZeroApp" / "Policies" / "UIPolicies.swift"
APP_SRC_DIR = ROOT / "app" / "Sources" / "SoundZeroApp"
VISUAL_BASELINES = ROOT / "app" / "Tests" / "VisualSnapshots" / "baselines"


@dataclass(frozen=True)
class JourneySpec:
    id: str
    title: str
    fixture: str
    ax_ids: tuple[str, ...]
    expected: str
    cli_commands: tuple[str, ...]
    checks: tuple[tuple[str, tuple[str, ...]], ...]
    artifacts: tuple[str, ...] = field(default_factory=tuple)


JOURNEYS: tuple[JourneySpec, ...] = (
    JourneySpec(
        id="shell",
        title="Menu bar panel shell, pin, geometry, status, transient dismissal",
        fixture="deterministic-rack-panel",
        ax_ids=("headerPin", "headerStatus", "viewRack", "viewMatrix", "headerSettings"),
        expected="Rack opens first; top-anchored geometry never depends on content height; transient dismissal & pin work.",
        cli_commands=("capabilities", "status"),
        checks=(
            ("app-policies", ("./tools/verify/gate/test_app_policies.sh",)),
            ("visual-baselines", ("./tools/verify/gate/test_ui_visual.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/rack.png",),
    ),
    JourneySpec(
        id="device",
        title="Main device & pair selection, consumer volume vs interface On device",
        fixture="fireface-and-speakers",
        ax_ids=("rackDevice", "rackPair", "matrixDevice", "mainMute", "matrixMainMute"),
        expected="Speakers expose horizontal hardware volume and mute; interfaces show a disabled mute button, hollow thumb + On device; fallback preserves Main.",
        cli_commands=("devices", "volume", "output"),
        checks=(
            ("coreaudio-volume-policy", ("cargo", "test", "-p", "sz-coreaudio", "volume")),
            ("ffi-tick-volume", ("cargo", "test", "-p", "sz-ffi", "--lib", "tick::tests")),
            ("continuity-fallback", ("cargo", "test", "-p", "sz-engine", "--test", "continuity")),
            ("visual-speakers", ("./tools/verify/gate/test_ui_visual.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/speakers.png",),
    ),
    JourneySpec(
        id="pairs",
        title="Add/remove secondary outputs and hardware inputs, unique pairs, 4-input cap",
        fixture="multichannel-interface-4-pairs",
        ax_ids=("rackAddOutput", "rackAddInput", "rackRemove", "rackSystemToggle", "inputArm", "inputTarget", "inputSendPair"),
        expected="Unique free pairs, 4-hardware-input cap, protected Main & System, no stale routes, System stays last.",
        cli_commands=("outputs", "output", "inputs", "input"),
        checks=(
            ("model-input-limits", ("cargo", "test", "-p", "sz-model", "hardware_input_limits_and_mirror_main")),
            ("model-input-devices", ("cargo", "test", "-p", "sz-model", "mic_tests")),
            ("audio-input-devices", ("cargo", "test", "-p", "sz-coreaudio", "a_bluetooth_microphone_opens_only")),
            ("audio-input-claim", ("cargo", "test", "-p", "sz-coreaudio", "holds_the_input_until")),
            ("audio-input-arm", ("cargo", "test", "-p", "sz-coreaudio", "a_disarmed_input_fades_out")),
            ("audio-input-device", ("cargo", "test", "-p", "sz-engine", "inputs_reach_the_input_device")),
            ("szctl-pairs", ("cargo", "test", "-p", "sz-ffi", "--test", "szctl_cli")),
            ("ui-cli-bidirectional", ("./tools/verify/gate/test_ui_cli_bidirectional.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/long-names.png", "app/Tests/VisualSnapshots/baselines/input.png"),
    ),
    JourneySpec(
        id="mirror",
        title="Mirror main checkbox, locked Matrix cells, preserved independent mix",
        fixture="secondary-phones-mirrored",
        ax_ids=("rackMirror", "matrixCol", "matrixCell"),
        expected="New secondary starts mirrored; Matrix locks mirrored cells; unchecking restores independent routes/gains; secondary FX runs after Main chain.",
        cli_commands=("output", "routes", "route"),
        checks=(
            ("model-mirror-preserve", ("cargo", "test", "-p", "sz-model", "route_gain_mute_disconnect_mirror_monitor_and_default_clear")),
            ("audio-mirror-tap", ("cargo", "test", "-p", "sz-engine", "--test", "mix_and_monitor")),
            ("szctl-mirror-lock", ("cargo", "test", "-p", "sz-ffi", "--test", "szctl_cli")),
            ("ui-cli-bidirectional", ("./tools/verify/gate/test_ui_cli_bidirectional.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/rack.png", "app/Tests/VisualSnapshots/baselines/matrix.png"),
    ),
    JourneySpec(
        id="apps",
        title="System disclosure, per-app volume, mute button, favorites, 2s/10s holds",
        fixture="system-apps-music-safari",
        ax_ids=("rackSystemToggle", "appSlider", "appMute", "appStar"),
        expected="Per-app attenuate-only gain, mute that keeps the volume, 2 s playing indicator, 10 s listing hold, persistent favorites, one System source in Matrix.",
        cli_commands=("apps", "app-volume", "app-mute", "app-fav"),
        checks=(
            ("model-app-list", ("cargo", "test", "-p", "sz-model", "app_list::tests")),
            ("model-app-mute", ("cargo", "test", "-p", "sz-model", "muting_an_app")),
            ("sz-ctl-app-resolve", ("cargo", "test", "-p", "sz-ctl")),
            ("ui-cli-bidirectional", ("./tools/verify/gate/test_ui_cli_bidirectional.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/rack.png",),
    ),
    JourneySpec(
        id="meters",
        title="Vertical stereo peak meters, peak hold, clip, bypass dimming, idle stop",
        fixture="asymmetric-stereo-peaks",
        ax_ids=("meter",),
        expected="Accurate L/R peak, LUFS-S on request, finite on NaN/Inf, >0 dBFS clip rule, dimming on bypass, tick slows when panel hidden.",
        cli_commands=("status",),
        checks=(
            ("dsp-meter-diff", ("cargo", "test", "-p", "sz-dsp", "peak_matches_the_f64_reference")),
            ("engine-loudness", ("cargo", "test", "-p", "sz-engine", "--lib")),
            ("app-meter-tick-policy", ("./tools/verify/gate/test_app_policies.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/rack.png",),
    ),
    JourneySpec(
        id="chain",
        title="Inline Rack drawer chains, AU/VST3 search, reorder, editor, block & unblock",
        fixture="main-two-plugins-and-blocked",
        ax_ids=("rackToggle", "chainAdd", "chainSearch", "chainSlot", "pluginStar", "slotRename"),
        expected="Single signal drawer + independent System disclosure; AU & VST3 hosting, reorder, safe-mode block/unblock, zero RT alloc.",
        cli_commands=("chain",),
        checks=(
            ("host-integration", ("cargo", "test", "-p", "sz-host")),
            ("model-input-chains", ("cargo", "test", "-p", "sz-model", "input_chains_mirror_and_hardware_input_limits")),
            ("visual-main-drawer", ("./tools/verify/gate/test_ui_visual.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/main.png",),
    ),
    JourneySpec(
        id="bypass",
        title="Separate slot power, icon-only Chain bypass, global Bypass all, empty clear",
        fixture="populated-chain-bypass-scopes",
        ax_ids=("chainBypass", "footerBypass", "chainSlot"),
        expected="Slot, chain, and global bypass act independently; icon-only chain bypass shows only while populated; clearing last slot clears chain bypass.",
        cli_commands=("bypass", "output-bypass", "output", "input", "chain"),
        checks=(
            ("model-empty-clears-bypass", ("cargo", "test", "-p", "sz-model", "route_gain_mute_disconnect_mirror_monitor_and_default_clear")),
            ("engine-rt-bypass", ("cargo", "test", "-p", "sz-engine", "--test", "rt_alloc_trap")),
            ("ui-cli-bidirectional", ("./tools/verify/gate/test_ui_cli_bidirectional.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/main.png",),
    ),
    JourneySpec(
        id="route",
        title="Gain… jump, Matrix connect/drag/arrow/slider, -60 dB floor, Mute, Disconnect, reconnect",
        fixture="fanout-two-independent-outputs",
        ax_ids=("rackSource", "rackGainLink", "matrixCell", "matrixGainSlider", "matrixGainDisconnect", "matrixGainConnect"),
        expected="Start at 0 dB; 1 dB steps & 4 px drag; -6 dB renders ~0.5012 smoothly without affecting sibling output; Mute retains route; Disconnect removes; reconnect at unity.",
        cli_commands=("routes", "route"),
        checks=(
            ("protocol-route-gain", ("cargo", "test", "-p", "sz-protocol", "mix::tests")),
            ("audio-route-gain-smoothing", ("cargo", "test", "-p", "sz-engine", "--test", "mix_and_monitor")),
            ("szctl-route-lifecycle", ("cargo", "test", "-p", "sz-ffi", "--test", "szctl_cli")),
            ("app-route-gain-policy", ("./tools/verify/gate/test_app_policies.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/matrix.png",),
    ),
    JourneySpec(
        id="monitor",
        title="Per-output Stereo, Mono, Left, Right, Side monitoring across Rack and Matrix",
        fixture="asymmetric-lr-monitor-check",
        ax_ids=("monitorMode",),
        expected="All 5 modes match D22 DSP equations on (0.8, 0.2), persist per output, agree across Rack & Matrix, and mirror taps pre-monitor.",
        cli_commands=("output", "outputs"),
        checks=(
            ("audio-monitor-dsp", ("cargo", "test", "-p", "sz-engine", "--test", "mix_and_monitor")),
            ("szctl-monitor-mode", ("cargo", "test", "-p", "sz-ffi", "--test", "szctl_cli")),
            ("ui-cli-bidirectional", ("./tools/verify/gate/test_ui_cli_bidirectional.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/matrix.png", "app/Tests/VisualSnapshots/baselines/rack.png"),
    ),
    JourneySpec(
        id="picker",
        title="Footer preset picker menu, saved recall, protected Default clear",
        fixture="nearfield-and-reference-presets",
        ax_ids=("footerPreset", "presetMenuDefault", "presetMenuItem", "presetMenuManage"),
        expected="Choosing a preset dismisses picker; protected Default clears Main chain & bypass only while preserving routes, gains, monitoring, other chains, and legacy presets.",
        cli_commands=("preset",),
        checks=(
            ("model-default-clear", ("cargo", "test", "-p", "sz-model", "route_gain_mute_disconnect_mirror_monitor_and_default_clear")),
            ("model-legacy-default-preset", ("cargo", "test", "-p", "sz-model", "legacy_v1_state_migrates_connected_routes_to_unity_and_preserves_default_named_preset")),
            ("visual-picker", ("./tools/verify/gate/test_ui_visual.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/picker.png",),
    ),
    JourneySpec(
        id="manage",
        title="In-place Manage presets: stay open on recall, draft survival, save/duplicate/delete",
        fixture="manage-presets-in-place",
        ax_ids=("presetsRow", "presetsNewName", "presetsSaveAs", "presetsSaveChanges", "presetsDevice"),
        expected="Selecting presets applies them in place while retaining Manage presets open, draft name, and focus; rejects empty/Default/duplicate names; duplicate/delete persist.",
        cli_commands=("preset", "device-preset"),
        checks=(
            ("model-device-preset", ("cargo", "test", "-p", "sz-model", "device_tests")),
            ("app-preset-validation", ("./tools/verify/gate/test_app_policies.sh",)),
            ("szctl-preset-crud", ("cargo", "test", "-p", "sz-ffi", "--test", "szctl_presets")),
            ("ui-cli-bidirectional", ("./tools/verify/gate/test_ui_cli_bidirectional.sh",)),
            ("visual-presets", ("./tools/verify/gate/test_ui_visual.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/presets.png",),
    ),
    JourneySpec(
        id="keys",
        title="Keyboard navigation: ⌘K target routing, guarded Return, layered Escape, arrow reorder",
        fixture="keyboard-search-and-escape",
        ax_ids=("chainSearch", "footerPreset", "headerSettings"),
        expected="⌘K opens Rack drawer for open chain or selected Matrix output; guarded Return blocks stray inserts; Escape peels menu -> search -> subpanel -> panel/drawer.",
        cli_commands=("status",),
        checks=(
            ("app-keys-escape-search-policy", ("./tools/verify/gate/test_app_policies.sh",)),
            ("visual-constrained-height", ("./tools/verify/gate/test_ui_visual.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/constrained-height.png",),
    ),
    JourneySpec(
        id="settings",
        title="Settings window: buffer, login, driver, updates, diagnostics, unblock, uninstall, quit",
        fixture="settings-window",
        ax_ids=("settingsBuffer", "settingsLogin", "settingsHeadphones", "settingsDriver", "settingsUpdates", "settingsExport", "settingsUnblockAll", "settingsUninstall", "settingsQuit"),
        expected="All native settings controls reachable with no Done or I/O & FX shortcuts; uninstall dry-run & package checks pass in isolation.",
        cli_commands=("buffer", "headphones-hq", "diagnostics", "quit"),
        checks=(
            ("headphone-quality", ("cargo", "test", "-p", "sz-coreaudio", "keeping_quality")),
            ("pkg-and-uninstall-dry-run", ("./tools/verify/gate/test_pkg.sh",)),
            ("visual-settings", ("./tools/verify/gate/test_ui_visual.sh",)),
        ),
        artifacts=("app/Tests/VisualSnapshots/baselines/settings.png",),
    ),
    JourneySpec(
        id="recovery",
        title="First-run consent (I5), unplug fallback, sleep/wake, migration, errors, Shortcuts",
        fixture="unclaimed-and-legacy-v1-migration",
        ax_ids=("headerStatus",),
        expected="No silent consent before user action; legacy v1 routes migrate to unity; unplug/sleep/wake/coreaudiod recovery verified in DST simulation.",
        cli_commands=("start", "wait", "status"),
        checks=(
            ("dst-simulation", ("cargo", "test", "-p", "sz-sim")),
            ("model-migration-and-reconciler", ("cargo", "test", "-p", "sz-model")),
            ("ffi-corrupt-settings-guard", ("cargo", "test", "-p", "sz-ffi", "--lib", "settings_file::tests")),
            ("szctl-wait-and-errors", ("cargo", "test", "-p", "sz-ffi", "--test", "szctl_cli")),
        ),
        artifacts=("crates/sz-model/src/snapshots/sz_model__storage__tests__initial_state_v1.snap",),
    ),
)


def parse_doc_journey_ids() -> list[str]:
    text = VERIFICATION_DOC.read_text(encoding="utf-8")
    in_table = False
    ids: list[str] = []
    for line in text.splitlines():
        if line.strip().startswith("| ID |"):
            in_table = True
            continue
        if in_table:
            if line.strip().startswith("| ---"):
                continue
            if not line.strip().startswith("|"):
                break
            cols = [c.strip() for c in line.strip().strip("|").split("|")]
            if cols and cols[0]:
                ids.append(cols[0])
    return ids


def check_map() -> int:
    errors: list[str] = []
    doc_ids = parse_doc_journey_ids()
    runner_ids = [j.id for j in JOURNEYS]

    if len(doc_ids) != len(set(doc_ids)):
        errors.append(f"Duplicate journey IDs in docs/UI-VERIFICATION.md: {doc_ids}")
    if len(runner_ids) != len(set(runner_ids)):
        errors.append(f"Duplicate journey IDs in run_journeys.py: {runner_ids}")

    missing = [i for i in doc_ids if i not in runner_ids]
    extra = [i for i in runner_ids if i not in doc_ids]
    if missing:
        errors.append(f"Missing journey implementations for docs/UI-VERIFICATION.md IDs: {missing}")
    if extra:
        errors.append(f"Unmapped journey IDs in run_journeys.py not in docs/UI-VERIFICATION.md: {extra}")

    # Verify every bound AccessibilityID exists in UIPolicies.swift and is used in SwiftUI views.
    policies_src = UI_POLICIES.read_text(encoding="utf-8")
    all_swift_src = "\n".join(
        p.read_text(encoding="utf-8")
        for p in sorted(APP_SRC_DIR.rglob("*.swift"))
        if p.name != "UIPolicies.swift"
    )
    for j in JOURNEYS:
        if not j.ax_ids:
            errors.append(f"Journey '{j.id}' has no bound AccessibilityIDs")
        for aid in j.ax_ids:
            if not re.search(rf"\b(let|func)\s+{re.escape(aid)}\b", policies_src):
                errors.append(f"Journey '{j.id}' references missing AccessibilityID.{aid}")
            if f"AccessibilityID.{aid}" not in all_swift_src:
                errors.append(f"Journey '{j.id}' AccessibilityID.{aid} is not bound in any SwiftUI view")

    # Verify all 8 reference screen baselines + 2 edge cases exist.
    for screen in ("rack", "matrix", "input", "microphones", "main", "speakers", "picker", "presets", "settings", "long-names", "constrained-height"):
        if not (VISUAL_BASELINES / f"{screen}.png").is_file():
            errors.append(f"Missing native visual baseline: app/Tests/VisualSnapshots/baselines/{screen}.png")

    # Verify szctl --help documents every CLI subcommand referenced by journeys.
    szctl = ROOT / "target" / "debug" / "szctl"
    if not szctl.is_file():
        szctl = ROOT / "target" / "release" / "szctl"
    if szctl.is_file():
        help_out = subprocess.run([str(szctl), "--help"], capture_output=True, text=True, check=False).stdout
        for j in JOURNEYS:
            for cmd in j.cli_commands:
                if f"  {cmd}" not in help_out:
                    errors.append(f"Journey '{j.id}' CLI command '{cmd}' missing from `szctl --help`")

    # `cargo test` succeeds when its filter matches nothing, so a renamed test would pass unnoticed.
    cargo_tests = {cmd: j.id for j in JOURNEYS for _, cmd in j.checks if cmd[:2] == ("cargo", "test")}
    for cmd, journey_id in cargo_tests.items():
        listed = subprocess.run((*cmd, "--", "--list"), cwd=ROOT, capture_output=True, text=True, check=False)
        if listed.returncode != 0 or not re.search(r": test$", listed.stdout, re.MULTILINE):
            errors.append(f"Journey '{journey_id}' runs no tests: {' '.join(cmd)}")

    if errors:
        print("JOURNEY MAP CHECK FAILED:", file=sys.stderr)
        for e in errors:
            print(f"  - {e}", file=sys.stderr)
        return 1
    print(f"Journey map check passed: all {len(JOURNEYS)} journeys synced with docs, AX IDs, visual baselines, szctl help, and existing tests.")
    return 0


def redact(text: str) -> str:
    home = os.environ.get("HOME", "")
    if home:
        text = text.replace(home, "<HOME>")
    return text


def build_identity() -> dict[str, str]:
    sha = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--short", "HEAD"], capture_output=True, text=True, check=False).stdout.strip() or "unknown"
    branch = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--abbrev-ref", "HEAD"], capture_output=True, text=True, check=False).stdout.strip() or "unknown"
    return {"git_sha": sha, "branch": branch}


def run_journey(j: JourneySpec, build: dict[str, str], cache: dict[tuple[str, ...], tuple[int, str]]) -> dict[str, object]:
    started = time.monotonic()
    failed_step: str | None = None
    actual_lines: list[str] = []
    status = "pass"

    for step_name, cmd in j.checks:
        if cmd in cache:
            rc, summary = cache[cmd]
        else:
            proc = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, check=False)
            out = (proc.stdout + "\n" + proc.stderr).strip()
            tail = "\n".join(out.splitlines()[-8:])
            rc = proc.returncode
            summary = redact(tail)
            cache[cmd] = (rc, summary)
        actual_lines.append(f"[{step_name}] rc={rc}")
        if rc != 0:
            status = "fail"
            failed_step = f"{step_name}: {' '.join(cmd)} -> {summary}"
            break

    elapsed_ms = int((time.monotonic() - started) * 1000)
    return {
        "id": j.id,
        "title": j.title,
        "status": status,
        "elapsed_ms": elapsed_ms,
        "build": build,
        "fixture": j.fixture,
        "ax_ids": list(j.ax_ids),
        "expected": j.expected,
        "actual": "; ".join(actual_lines),
        "failed_step": failed_step,
        "repro_cmd": f"./tools/verify/gate/run_journeys.py --id {j.id}",
        "artifacts": list(j.artifacts),
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Sound Zero Rack + Matrix 15-journey verification runner")
    ap.add_argument("--list", action="store_true", help="List all 15 feature-map journeys")
    ap.add_argument("--check-map", action="store_true", help="Validate 1:1 sync with docs, AX IDs, baselines, and szctl help")
    ap.add_argument("--id", help="Run a single journey by ID")
    ap.add_argument("--all-safe", action="store_true", help="Run all 15 safe deterministic journeys (default)")
    ap.add_argument("--json", action="store_true", help="Emit structured JSON output")
    args = ap.parse_args()

    if args.check_map:
        return check_map()

    if args.list:
        payload = [
            {
                "id": j.id,
                "title": j.title,
                "fixture": j.fixture,
                "ax_ids": list(j.ax_ids),
                "repro_cmd": f"./tools/verify/gate/run_journeys.py --id {j.id}",
            }
            for j in JOURNEYS
        ]
        if args.json:
            print(json.dumps(payload, indent=2))
        else:
            for j in JOURNEYS:
                print(f"{j.id:<10} {j.title}")
        return 0

    selected = JOURNEYS
    if args.id:
        selected = tuple(j for j in JOURNEYS if j.id == args.id)
        if not selected:
            print(f"Unknown journey ID '{args.id}'. Valid IDs: {', '.join(j.id for j in JOURNEYS)}", file=sys.stderr)
            return 2

    build = build_identity()
    cache: dict[tuple[str, ...], tuple[int, str]] = {}
    results = [run_journey(j, build, cache) for j in selected]
    passed = sum(1 for r in results if r["status"] == "pass")
    failed = sum(1 for r in results if r["status"] == "fail")

    if args.json:
        print(json.dumps({"build": build, "passed": passed, "failed": failed, "journeys": results}, indent=2))
    else:
        for r in results:
            mark = "PASS" if r["status"] == "pass" else "FAIL"
            print(f"[{mark}] {r['id']:<10} ({r['elapsed_ms']:>5} ms)  {r['actual']}")
            if r["failed_step"]:
                print(f"       failed: {r['failed_step']}")
                print(f"       repro:  {r['repro_cmd']}")
        print(f"\nJourneys: {passed}/{len(results)} passed, {failed} failed.")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
