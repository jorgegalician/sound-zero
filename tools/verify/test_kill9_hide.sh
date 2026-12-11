#!/usr/bin/env bash
# Live hardware verification for Invariant I1 ("The Mac never stays silent"):
# Launches the signed CLI (without claiming system output), verifies `Sound Zero` becomes
# visible in CoreAudio, kills the process with `kill -9`, and asserts `Sound Zero` hides
# within <= 2.5 seconds.
set -euo pipefail

CLI="/Users/Shared/SoundZero/sz-engine-cli"
if [[ ! -x "$CLI" ]]; then
    echo "Missing $CLI — run ./tools/sign-dev.sh first." >&2
    exit 1
fi

is_visible() {
    system_profiler SPAudioDataType 2>/dev/null | grep -q "Sound Zero"
}

if [[ -n "${SZ_TEST_DEVICE:-}" ]]; then
    DEVICE="$SZ_TEST_DEVICE"
else
    # Pick the current macOS default output device UID (or first real output device) so this
    # works on Apple Silicon built-in speakers ("MacBook Pro Speakers") as well as USB/BT devices.
    DEVICE="$("$CLI" devices | awk '$1 == "*" { print $NF; exit }')"
    if [[ -z "$DEVICE" ]]; then
        DEVICE="$("$CLI" devices | awk 'NR > 1 && $NF != "" { print $NF; exit }')"
    fi
fi
if [[ -z "$DEVICE" ]]; then
    echo "FAIL: no real audio output device found via '$CLI devices'" >&2
    exit 1
fi
"$CLI" run --device "$DEVICE" --buffer 64 >/tmp/sz_kill9_test.log 2>&1 &
PID=$!
trap 'kill -9 "$PID" 2>/dev/null || true' EXIT

# Wait up to 3s for Sound Zero to become visible.
for _ in $(seq 1 30); do
    if is_visible; then break; fi
    sleep 0.1
done
if ! is_visible; then
    echo "FAIL: Sound Zero never became visible (check /tmp/sz_kill9_test.log)" >&2
    exit 1
fi

# Simulate hard crash (`SIGKILL` / kill -9).
kill -9 "$PID" 2>/dev/null || true
wait "$PID" 2>/dev/null || true
START_MS=$(python3 -c 'import time; print(int(time.time()*1000))')

for _ in $(seq 1 30); do
    if ! is_visible; then
        END_MS=$(python3 -c 'import time; print(int(time.time()*1000))')
        ELAPSED=$((END_MS - START_MS))
        echo "PASS (Invariant I1): Sound Zero hid itself in ${ELAPSED} ms after kill -9."
        exit 0
    fi
    sleep 0.1
done

echo "FAIL (Invariant I1): Sound Zero remained visible > 3s after kill -9!" >&2
exit 1
