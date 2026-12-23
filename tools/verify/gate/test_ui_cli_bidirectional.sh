#!/usr/bin/env bash
# Layer 3: Isolated bidirectional native Swift UI Store <-> szctl CLI integration test.
# Uses a disposable SZ_DATA_DIR and SZ_CONTROL_SOCK; never touches daily settings or system audio.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
SRC="$ROOT/app/Sources/SoundZeroApp"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

if [[ ! -f "$ROOT/target/release/libsz_ffi.a" ]]; then
    cargo build --manifest-path "$ROOT/Cargo.toml" --release -p sz-ffi
fi
SZCTL="$ROOT/target/debug/szctl"
if [[ ! -x "$SZCTL" ]]; then
    cargo build --manifest-path "$ROOT/Cargo.toml" -p sz-ctl
fi

BIN="$WORK/SoundZeroBidirectionalTest"
swiftc -O \
    -parse-as-library \
    -I "$ROOT/app/Sources/CSoundZeroFFI" \
    -L "$ROOT/target/release" \
    -lsz_ffi -lc++ \
    -framework AppKit -framework AudioToolbox -framework CoreAudio \
    -framework CoreAudioKit -framework CoreFoundation -framework IOBluetooth -framework Security \
    "$SRC/Platform/InstalledApp.swift" \
    "$SRC/Store/SoundZeroModels.swift" \
    "$SRC/Policies/UIPolicies.swift" \
    "$SRC/Policies/BluetoothPolicies.swift" \
    "$SRC/Platform/BluetoothAudio.swift" \
    "$SRC/Components/Theme.swift" \
    "$SRC/Components/StereoMeter.swift" \
    "$SRC/Store/SoundZeroStore.swift" \
    "$SRC/Store/StoreCommands.swift" \
    "$ROOT/app/Tests/BidirectionalTests/main.swift" \
    -o "$BIN"

DATA_DIR="$WORK/data"
SOCK="$WORK/control.sock"
mkdir -p "$DATA_DIR"
SZ_DATA_DIR="$DATA_DIR" SZ_CONTROL_SOCK="$SOCK" "$BIN" "$SZCTL" "$SOCK"
[[ -f "$DATA_DIR/state.json" ]] || { echo "FAIL: state.json not persisted in isolated data dir" >&2; exit 1; }
grep -q '"monitor_mode": "mono"' "$DATA_DIR/state.json" || { echo "FAIL: persisted state.json missing monitor_mode" >&2; exit 1; }
