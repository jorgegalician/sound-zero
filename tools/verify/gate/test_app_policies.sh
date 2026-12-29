#!/usr/bin/env bash
# Layer 3: compiles the app's pure UI rules (Policies/ + Store/*Models.swift) with the
# Foundation-only test harness and runs it. No SwiftUI/AppKit, no FFI link.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
SRC="$ROOT/app/Sources/SoundZeroApp"
BIN="$(mktemp -d)/sz_app_policy_tests"
swiftc -O "$SRC"/Policies/*.swift "$SRC"/Store/*Models.swift \
    "$ROOT/app/Tests/AppPolicyTests/main.swift" -o "$BIN"
"$BIN"
rm -rf "$(dirname "$BIN")"
