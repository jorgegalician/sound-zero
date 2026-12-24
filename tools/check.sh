#!/usr/bin/env bash
# The quick part of the gate: about 10 s once built. `tools/gate.sh` starts with it, and the
# Claude Code Stop hook (.claude/hooks/on-stop.sh) runs it whenever Claude ends a turn.
# Runs every check even after one fails, then lists the failures.
set -uo pipefail

cd "$(dirname "$0")/.." || exit 1
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"

FAILED=()
check() {
    local name="$1"
    shift
    printf "\n==> %s\n" "$name"
    "$@" || FAILED+=("$name")
}

check "Layer 2: Rust formatting check" cargo fmt --all -- --check
check "Layer 2: Strict Clippy lints" cargo clippy --workspace --all-targets -- -D warnings
check "Layer 2: Architecture, DAG, RT-ban & file-size/driver-budget checks" \
    python3 tools/verify/gate/check_boundaries.py
# The host and CLI tests start these two binaries.
check "Layer 3: Build the VST3 scanner" cargo build -p sz-host --bin sz-vst3-scanner
check "Layer 3: Build szctl" cargo build -p sz-ctl
check "Layer 3 & 5: Rust tests (integration, proptest, differential, snapshot, RT alloc trap, DST simulation)" \
    cargo test --workspace
check "Layer 3: App UI policy tests (search Return rule, ranking, tick rate, panel geometry, Rack+Matrix rules)" \
    ./tools/verify/gate/test_app_policies.sh
check "Layer 3: Feature-map journey sync check (docs, AX IDs, baselines, szctl help)" \
    python3 tools/verify/gate/run_journeys.py --check-map

build_app() {
    cargo build --release -p sz-ffi || return 1
    # SwiftPM does not see that the Rust library changed, so make it link again.
    rm -f app/.build/debug/SoundZero app/.build/arm64-apple-macosx/debug/SoundZero
    (cd app && swift build)
}
check "Layer 6: Build Rust FFI staticlib and native SwiftUI app" build_app

if [[ ${#FAILED[@]} -gt 0 ]]; then
    printf "\nFAILED:\n" >&2
    printf "  - %s\n" "${FAILED[@]}" >&2
    exit 1
fi
printf "\nQuick checks passed.\n"
