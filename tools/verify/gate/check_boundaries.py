#!/usr/bin/env python3
"""
Layer 2 Static Architecture & Import-Boundary Enforcer for Sound Zero.
Checks:
1. Strict downward-only Cargo workspace dependency DAG.
2. `#![no_std]` and `#![forbid(unsafe_code)]` guarantees on pure/RT crates.
3. Zero RT-forbidden blocking/alloc/IO APIs in RT crates.
4. App network access only through Sparkle, in one file (Invariant I9, D48).
5. Soft 400-line ceiling on source files + 1,800-line total budget on `driver/src/` (Invariant I3, D11, D14, D30, D56).
"""

from __future__ import annotations

import pathlib
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[3]

ALLOWED_DEPS: dict[str, set[str]] = {
    "sz-protocol": set(),
    "sz-dsp": {"sz-protocol"},
    "sz-model": {"sz-protocol"},
    "sz-engine": {"sz-protocol", "sz-dsp"},
    "sz-sim": {"sz-protocol", "sz-dsp", "sz-model", "sz-engine"},
    "sz-ffi": {"sz-protocol", "sz-model", "sz-engine", "sz-host", "sz-coreaudio"},
    "sz-host": {"sz-protocol", "sz-engine"},
    "sz-coreaudio": {"sz-protocol", "sz-dsp", "sz-engine", "sz-model", "sz-host"},
    "sz-engine-cli": {"sz-protocol", "sz-model", "sz-engine", "sz-host", "sz-coreaudio"},
    "sz-ctl": set(),
}

NO_STD_CRATES = {"sz-protocol", "sz-dsp"}
FORBID_UNSAFE_CRATES = {
    "sz-protocol",
    "sz-dsp",
    "sz-model",
    "sz-engine",
    "sz-sim",
    "sz-engine-cli",
    "sz-ctl",
}
RT_CRATES = {"sz-protocol", "sz-dsp", "sz-engine"}

RT_FORBIDDEN_TOKENS = [
    "std::sync::Mutex",
    "std::sync::RwLock",
    "std::fs::",
    "std::net::",
    "std::thread::sleep",
    "println!",
    "eprintln!",
]

MAX_SOURCE_LINES = 400
MAX_DRIVER_TOTAL_LINES = 1800


def check_crate_dag(errors: list[str]) -> None:
    crates_dir = ROOT / "crates"
    for crate_dir in sorted(crates_dir.iterdir()):
        manifest_path = crate_dir / "Cargo.toml"
        if not manifest_path.is_file():
            continue
        data = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
        name = data["package"]["name"]
        if name not in ALLOWED_DEPS:
            errors.append(f"Unregistered crate '{name}' in ALLOWED_DEPS ({manifest_path})")
            continue
        deps = set(data.get("dependencies", {}).keys())
        internal_deps = {d for d in deps if d.startswith("sz-")}
        forbidden = internal_deps - ALLOWED_DEPS[name]
        if forbidden:
            errors.append(
                f"DAG violation in '{name}': forbidden internal dependencies {sorted(forbidden)}"
            )


def check_crate_attributes_and_rt(errors: list[str]) -> None:
    for crate in sorted(ALLOWED_DEPS):
        entry = ROOT / "crates" / crate / "src" / "lib.rs"
        if not entry.is_file():
            entry = ROOT / "crates" / crate / "src" / "main.rs"
        if not entry.is_file():
            errors.append(f"Missing src/lib.rs or src/main.rs for crate '{crate}'")
            continue
        text = entry.read_text(encoding="utf-8")
        if crate in NO_STD_CRATES and "#![no_std]" not in text:
            errors.append(f"{entry}: missing required #![no_std]")
        if crate in FORBID_UNSAFE_CRATES and "#![forbid(unsafe_code)]" not in text:
            errors.append(f"{entry}: missing required #![forbid(unsafe_code)]")

        if crate in RT_CRATES:
            for rs in (ROOT / "crates" / crate / "src").rglob("*.rs"):
                src = rs.read_text(encoding="utf-8")
                code_only = src.split("#[cfg(test)]", 1)[0]
                for tok in RT_FORBIDDEN_TOKENS:
                    if tok in code_only:
                        errors.append(f"{rs}: RT-forbidden token '{tok}' found in {crate}")

        # Invariant I9 (Zero Network): no crate may use std::net:: in non-test code.
        for rs in (ROOT / "crates" / crate / "src").rglob("*.rs"):
            src = rs.read_text(encoding="utf-8")
            code_only = src.split("#[cfg(test)]", 1)[0]
            if "std::net::" in code_only:
                errors.append(f"{rs}: Invariant I9 violation — 'std::net::' found in {crate}")


def check_file_sizes(errors: list[str]) -> None:
    scan_dirs = [ROOT / "crates", ROOT / "driver", ROOT / "app" / "Sources"]
    driver_total_lines = 0
    for base in scan_dirs:
        if not base.exists():
            continue
        for path in base.rglob("*"):
            if "build" in path.parts or path.suffix not in {
                ".rs",
                ".c",
                ".h",
                ".cpp",
                ".hpp",
                ".mm",
                ".swift",
            }:
                continue
            lines = path.read_text(encoding="utf-8").splitlines()
            if len(lines) > MAX_SOURCE_LINES:
                errors.append(
                    f"{path.relative_to(ROOT)}: {len(lines)} lines exceeds {MAX_SOURCE_LINES}-line ceiling"
                )
            if (ROOT / "driver" / "src") in path.parents:
                driver_total_lines += len(lines)
    if driver_total_lines > MAX_DRIVER_TOTAL_LINES:
        errors.append(
            f"driver/src total {driver_total_lines} lines exceeds Invariant I3 budget ({MAX_DRIVER_TOTAL_LINES})"
        )


def read_required(path: pathlib.Path, errors: list[str]) -> str:
    """A moved file must fail the check that reads it, not switch it off."""
    if not path.is_file():
        errors.append(f"{path.relative_to(ROOT)}: missing, so its rules cannot be checked")
        return ""
    return path.read_text(encoding="utf-8")


def check_app_network(errors: list[str]) -> None:
    """Invariant I9: the app reaches the network only to update itself, through Sparkle."""
    updates = ROOT / "app" / "Sources" / "SoundZeroApp" / "Platform" / "AppUpdates.swift"
    read_required(updates, errors)
    for path in (ROOT / "app" / "Sources").rglob("*.swift"):
        text = path.read_text(encoding="utf-8")
        for tok in ("import Sparkle", "import Network", "URLSession", "NWConnection", "NWListener"):
            if tok in text and (tok, path) != ("import Sparkle", updates):
                errors.append(f"{path.relative_to(ROOT)}: Invariant I9 violation — '{tok}' outside AppUpdates.swift")


def check_app_ui_invariants(errors: list[str]) -> None:
    app_entry = ROOT / "app" / "Sources" / "SoundZeroApp" / "App" / "SoundZeroApp.swift"
    if text := read_required(app_entry, errors):
        if "WindowGroup(" in text:
            errors.append(
                "app/Sources/SoundZeroApp/App/SoundZeroApp.swift: use single-instance Window(...), not WindowGroup(...)"
            )
        if "hasLiveHandle" not in text:
            errors.append(
                "app/Sources/SoundZeroApp/App/SoundZeroApp.swift: must exit duplicate launches when sz_app_new() returns null (D27)"
            )
    store_file = ROOT / "app" / "Sources" / "SoundZeroApp" / "Store" / "SoundZeroStore.swift"
    if text := read_required(store_file, errors):
        if "try? JSONDecoder().decode(TickPayloadModel" in text:
            errors.append(
                "app/Sources/SoundZeroApp/Store/SoundZeroStore.swift: never silently swallow TickPayloadModel decode errors"
            )
    ffi_file = ROOT / "crates" / "sz-ffi" / "src" / "lib.rs"
    if text := read_required(ffi_file, errors):
        if "list_vst3_bundle_paths" in text:
            errors.append(
                "crates/sz-ffi/src/lib.rs: never scan all VST3 bundles in-process; use list_vst3_plugins_safe() (I7)"
            )
        code_only = text.split("#[cfg(test)]", 1)[0]
        if (
            "ErrorKind::AddrInUse" not in code_only
            or "acquire_startup_lock(" not in code_only
        ):
            errors.append(
                "crates/sz-ffi/src/lib.rs: sz_app_new() must acquire control.sock.lock and return null on AddrInUse (D27)"
            )
        for line in code_only.splitlines():
            if ("ControlServer::start_" in line or "acquire_startup_lock(" in line) and ".ok()" in line:
                errors.append(
                    "crates/sz-ffi/src/lib.rs: never swallow startup lock / ControlServer AddrInUse with .ok() (D27)"
                )


def main() -> int:
    errors: list[str] = []
    check_crate_dag(errors)
    check_crate_attributes_and_rt(errors)
    check_file_sizes(errors)
    check_app_ui_invariants(errors)
    check_app_network(errors)

    if errors:
        print("BOUNDARY CHECK FAILED:", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    print("Boundary & architecture checks passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
