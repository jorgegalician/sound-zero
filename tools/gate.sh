#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"

FULL_MODE=0
if [[ "${1:-}" == "--full" ]]; then
    FULL_MODE=1
fi

step() {
    printf "\n==> %s\n" "$1"
}

cd "$ROOT"

step "Layer 2: Rust formatting check"
cargo fmt --all -- --check

step "Layer 2: Strict Clippy lints"
cargo clippy --workspace --all-targets -- -D warnings

step "Layer 2: Architecture, DAG, RT-ban & file-size/driver-budget checks"
python3 tools/verify/check_boundaries.py

step "Layer 2: Dependency, license & ban audit (cargo-deny)"
if [[ "${CI:-}" == "true" || ! -d "$HOME/.cargo/advisory-dbs" ]]; then
    cargo deny check
else
    cargo deny --offline check
fi

step "Layer 2 & 3: C11 ABI parity, SoundZero.driver build & driver logic C tests"
clang -std=c11 -Wall -Wextra -Werror \
    -I driver/include -I crates/sz-ffi/include \
    tools/verify/check_c_abi.c \
    -o /tmp/sound_zero_abi_check
/tmp/sound_zero_abi_check
rm -f /tmp/sound_zero_abi_check

clang -std=c11 -Wall -Wextra -Werror \
    -I driver/include -I driver/src \
    driver/src/driver_clock.c driver/tests/test_driver_logic.c \
    -lm -o /tmp/sound_zero_driver_tests
/tmp/sound_zero_driver_tests
rm -f /tmp/sound_zero_driver_tests

./tools/build-driver.sh

step "Layer 3 & 5: Rust tests (integration, proptest, differential, snapshot, RT alloc trap, DST simulation)"
cargo test --workspace

step "Layer 4: Z3 SMT formal invariant proofs"
Z3_OUT="$(z3 formal/smt/verify_invariants.smt2)"
printf "%s\n" "$Z3_OUT"
if echo "$Z3_OUT" | grep -qv "^unsat$"; then
    echo "ERROR: Z3 found a counterexample or error!" >&2
    exit 1
fi

step "Layer 4: TLA+ TLC model checking (DriverLifecycle.tla — Invariant I1)"
TLA_JAR="$ROOT/.tools/tla2tools.jar"
if [[ ! -f "$TLA_JAR" ]]; then
    echo "ERROR: Missing $TLA_JAR. Run ./tools/setup.sh to download tla2tools.jar." >&2
    exit 1
fi
java -XX:+UseParallelGC -cp "$TLA_JAR" tlc2.TLC \
    -deadlock -cleanup \
    -metadir "$ROOT/formal/tla/states" \
    -config "$ROOT/formal/tla/DriverLifecycle.cfg" \
    "$ROOT/formal/tla/DriverLifecycle.tla"

step "Layer 6: Build Rust FFI staticlib and native SwiftUI app"
cargo build --release -p sz-ffi
rm -f "$ROOT/app/.build/debug/SoundZero" "$ROOT/app/.build/arm64-apple-macosx/debug/SoundZero"
(cd "$ROOT/app" && swift build)

step "Layer 7: Validate agent rule eval suite"
python3 evals/run_evals.py

if [[ "$FULL_MODE" -eq 1 ]]; then
    step "Layer 3 (Full): Mutation testing (cargo-mutants)"
    cargo mutants --config .config/mutants.toml --no-times
fi

printf "\nALL SOUND-ZERO GATES PASSED.\n"
