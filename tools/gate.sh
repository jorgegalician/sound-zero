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

step "Layer 2 & 3: C11 ABI parity, SoundZero.driver build, driver logic C tests & shared-block fuzz"
clang -std=c11 -Wall -Wextra -Werror \
    -I driver/include -I crates/sz-ffi/include \
    tools/verify/check_c_abi.c \
    -o /tmp/sound_zero_abi_check
/tmp/sound_zero_abi_check
rm -f /tmp/sound_zero_abi_check

clang -std=c11 -Wall -Wextra -Werror -fsanitize=address,undefined -fno-omit-frame-pointer \
    -I driver/include -I driver/src \
    driver/src/driver_clock.c driver/tests/test_driver_logic.c \
    -lm -o /tmp/sound_zero_driver_tests
/tmp/sound_zero_driver_tests
rm -f /tmp/sound_zero_driver_tests

step "Layer 3: Production ring continuity, anchor races, corrupt plug-in audio and soak counters"
clang -std=c11 -Wall -Wextra -Werror -fsanitize=address,undefined -fno-sanitize-recover=all \
    -I driver/include -I driver/src -I crates/sz-coreaudio/csrc -I crates/sz-host/csrc \
    driver/src/driver_clock.c driver/tests/test_audio_continuity.c -o /tmp/sound_zero_continuity
/tmp/sound_zero_continuity
rm -f /tmp/sound_zero_continuity
clang -std=gnu11 -Wall -Wextra -Werror -fsanitize=address,undefined -fno-sanitize-recover=all -Wno-unused-function \
    -I driver/include -I driver/src -I crates/sz-coreaudio/csrc \
    driver/src/driver_clock.c driver/tests/test_mute_race.c \
    -framework CoreAudio -framework CoreFoundation -o /tmp/sound_zero_mute_race
/tmp/sound_zero_mute_race
rm -f /tmp/sound_zero_mute_race
for san in address,undefined thread; do
    clang++ -std=c++17 -Wall -Wextra -Werror -Wno-unused-parameter -fsanitize="$san" -fno-sanitize-recover=all \
        -I crates/sz-host/csrc -isystem third_party/vst3 tools/verify/test_vst3_params.cpp \
        third_party/vst3/pluginterfaces/base/funknown.cpp third_party/vst3/pluginterfaces/base/coreiids.cpp \
        -framework CoreFoundation -o /tmp/sound_zero_vst3_params
    /tmp/sound_zero_vst3_params
    rm -f /tmp/sound_zero_vst3_params
done
tools/verify/fake_vst3/run.sh
python3 -B tools/verify/test_soak_counters.py
python3 -B tools/verify/test_crackle.py
clang -std=gnu11 -Wall -Wextra -Werror -fsanitize=address,undefined -fno-sanitize-recover=all \
    tools/verify/test_rme.c -framework CoreAudio -framework CoreFoundation -o /tmp/sound_zero_rme
/tmp/sound_zero_rme
rm -f /tmp/sound_zero_rme

clang -std=c11 -Wall -Wextra -Werror -fsanitize=address,undefined -fno-omit-frame-pointer \
    -I driver/include -I driver/src \
    driver/src/driver_clock.c driver/src/driver_volume.c \
    driver/src/driver_props.c driver/src/driver_security.c driver/src/driver_clients.c \
    driver/tests/test_driver_units.c \
    -framework CoreFoundation -framework Security -lm \
    -o /tmp/sound_zero_driver_unit_tests
/tmp/sound_zero_driver_unit_tests
rm -f /tmp/sound_zero_driver_unit_tests

clang -std=c11 -Wall -Wextra -Werror -O1 -fsanitize=address,undefined -fno-sanitize-recover=all \
    -fno-omit-frame-pointer -I driver/include -I driver/src \
    driver/src/driver_clock.c driver/src/driver_volume.c driver/tests/fuzz_shared_block.c \
    -framework CoreFoundation -lm -o /tmp/sound_zero_driver_fuzz
/tmp/sound_zero_driver_fuzz # seeded, 20k hostile shared blocks (I3); tools/fuzz-driver.sh for long runs
rm -f /tmp/sound_zero_driver_fuzz

./tools/build-driver.sh

step "Layer 3 & 5: Rust tests (integration, proptest, differential, snapshot, RT alloc trap, DST simulation)"
cargo build -p sz-host --bin sz-vst3-scanner
cargo build -p sz-ctl
cargo test --workspace

step "Layer 3: App UI policy tests (search Return rule, ranking, tick rate, panel geometry, Rack+Matrix rules)"
./tools/verify/test_app_policies.sh

step "Layer 3: Feature-map journey sync check (docs, AX IDs, baselines, szctl help)"
python3 tools/verify/run_journeys.py --check-map

step "Layer 3 & 6: Installer package (payload paths, ownership, signatures, scripts, uninstall dry run)"
./tools/verify/test_pkg.sh

step "Layer 4: Z3 SMT formal invariant proofs"
SMT_FILE="formal/smt/verify_invariants.smt2"
Z3_EXPECTED="$(grep -c '^(check-sat)' "$SMT_FILE" || true)"
if ! Z3_OUT="$(z3 "$SMT_FILE" 2>&1)"; then
    printf "%s\n" "$Z3_OUT"
    echo "ERROR: z3 exited with an error!" >&2
    exit 1
fi
printf "%s\n" "$Z3_OUT"
Z3_UNSAT="$(printf "%s\n" "$Z3_OUT" | grep -cx 'unsat' || true)"
if [[ "$Z3_EXPECTED" -lt 1 || "$Z3_UNSAT" -ne "$Z3_EXPECTED" ]] || printf "%s\n" "$Z3_OUT" | grep -qvx 'unsat'; then
    echo "ERROR: Z3 expected $Z3_EXPECTED x unsat, got $Z3_UNSAT (counterexample, error, or missing output)!" >&2
    exit 1
fi

step "Layer 4: Kani bounded model checking (sz-protocol decoding & refined types, sz-dsp ring/tuner/meter)"
if ! cargo kani --version >/dev/null 2>&1; then
    echo "ERROR: Kani is not installed. Run ./tools/setup.sh." >&2
    exit 1
fi
KANI_OUT="$(cargo kani -p sz-protocol -p sz-dsp 2>&1)" || { printf "%s\n" "$KANI_OUT" | grep -E "Status: FAILURE|Description|Location|^error" >&2; exit 1; }
printf "%s\n" "$KANI_OUT" | grep -E "^Complete -"
printf "%s\n" "$KANI_OUT" | grep -q "0 failures" || { echo "ERROR: Kani reported failures!" >&2; exit 1; }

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

step "Layer 3 & 6: Native visual regression (all 7 reference screens + edge cases) & bidirectional UI <-> szctl"
./tools/verify/test_ui_visual.sh
./tools/verify/test_ui_cli_bidirectional.sh

step "Layer 7: Validate agent rule eval suite"
python3 evals/run_evals.py

if [[ "$FULL_MODE" -eq 1 ]]; then
    step "Layer 3 (Full): Mutation testing (cargo-mutants)"
    cargo mutants --config .config/mutants.toml --no-times
fi

printf "\nALL SOUND-ZERO GATES PASSED.\n"
