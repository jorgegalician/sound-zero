#!/usr/bin/env bash
# Long fuzz run of the driver's shared-memory decoding (Invariant I3), outside the gate.
#   tools/fuzz-driver.sh [seconds]   (default 300)
# With a clang that ships libFuzzer (Homebrew `llvm`), runs coverage-guided and keeps a corpus in
# build/fuzz-corpus; otherwise runs the built-in seeded generator on fresh random seeds until the
# time is up. Any crash or failed check stops the run with the failing input or seed.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SECS="${1:-300}"
OUT="$ROOT/build/fuzz"
mkdir -p "$OUT"
SRCS=(driver/src/driver_clock.c driver/src/driver_volume.c driver/tests/fuzz_shared_block.c)
FLAGS=(-std=c11 -O1 -g -fno-omit-frame-pointer -I driver/include -I driver/src
       -framework CoreFoundation -lm)
cd "$ROOT"

LLVM_CLANG="$(brew --prefix llvm 2>/dev/null || true)/bin/clang"
if [[ -x "$LLVM_CLANG" ]]; then
    echo "==> libFuzzer (coverage-guided) for ${SECS}s"
    mkdir -p "$ROOT/build/fuzz-corpus"
    "$LLVM_CLANG" "${FLAGS[@]}" -DSZ_LIBFUZZER -fsanitize=fuzzer,address,undefined \
        -fno-sanitize-recover=all "${SRCS[@]}" -o "$OUT/fuzz_shared_block_lf"
    exec "$OUT/fuzz_shared_block_lf" -max_total_time="$SECS" -artifact_prefix="$OUT/" \
        "$ROOT/build/fuzz-corpus"
fi

echo "==> built-in generator for ${SECS}s (install Homebrew llvm for coverage-guided libFuzzer)"
clang "${FLAGS[@]}" -fsanitize=address,undefined -fno-sanitize-recover=all "${SRCS[@]}" \
    -o "$OUT/fuzz_shared_block"
END=$((SECONDS + SECS))
RUNS=0
while (( SECONDS < END )); do
    SEED="$(od -An -N8 -tu8 /dev/urandom | tr -d ' ')"
    SZ_FUZZ_ITERS=200000 SZ_FUZZ_SEED="$SEED" "$OUT/fuzz_shared_block" >/dev/null ||
        { echo "FAILED: reproduce with SZ_FUZZ_ITERS=200000 SZ_FUZZ_SEED=$SEED $OUT/fuzz_shared_block" >&2; exit 1; }
    RUNS=$((RUNS + 1))
done
echo "OK: $((RUNS * 200000)) hostile shared blocks, no crash or failed check"
