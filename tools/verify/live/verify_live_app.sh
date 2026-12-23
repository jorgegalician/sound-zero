#!/usr/bin/env bash
# Layer 5 live post-build verification against the installed Sound Zero.app via `szctl`.
# Cleanly restarts Sound Zero.app, verifies live CoreAudio health, wireless/wired safety floor,
# zero error state, and live `bypass` round-trip over the 0600 control.sock.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
SZCTL="${SZCTL_BIN:-/usr/local/bin/szctl}"
if [[ ! -x "$SZCTL" ]]; then
    SZCTL="/Applications/Sound Zero.app/Contents/MacOS/szctl"
fi
if [[ ! -x "$SZCTL" ]]; then
    SZCTL="$ROOT/target/release/szctl"
fi
if [[ ! -x "$SZCTL" ]]; then
    echo "ERROR: szctl binary not found. Run ./tools/build/build-app.sh --install first." >&2
    exit 1
fi

echo "==> Restarting Sound Zero.app via szctl..."
"$SZCTL" restart

# Give the real-time audio loop a short window to pump callbacks so telemetry is non-zero.
sleep 0.6

STATUS_JSON="$("$SZCTL" status --json)"
ORIG_BYPASS="$(python3 - "$STATUS_JSON" << 'PY'
import json, sys

d = json.loads(sys.argv[1])
t = d.get("telemetry", {})
state = d.get("state", {})
err = d.get("last_error")

assert d.get("driver_installed") is True, f"driver_installed != true: {d.get('driver_installed')}"
assert err is None, f"last_error is not null: {err}"

consent = state.get("consent")
if consent == "Granted":
    assert t.get("driver_holding") is True, "driver_holding is false while consent=Granted"
    sr = float(t.get("sample_rate", 0))
    buf = int(t.get("buffer_frames", 0))
    safety = int(t.get("applied_safety_frames", 0))
    cb = int(t.get("callbacks", 0))
    wireless = bool(t.get("is_wireless", False))

    assert 8000 <= sr <= 192000, f"unexpected sample_rate: {sr}"
    assert buf >= 16, f"unexpected buffer_frames: {buf}"
    assert cb > 0, f"expected live audio callbacks > 0, got {cb}"

    assert abs(t["driver_sample_rate"]-sr)<1, "driver rate mismatch"
    if wireless:
        min_safe = buf + (int(sr)*1024+47999)//48000
        assert safety >= min_safe, (
            f"wireless safety floor regression: safety={safety} < {min_safe}"
        )
    elif buf <= 64:
        assert safety <= 192, (
            f"wired low-latency safety floor too high: safety={safety} for buf={buf}"
        )

print("on" if state.get("global_bypass") else "off")
PY
)"

echo "==> Verifying live bypass control round-trip..."
TOGGLE_TARGET="on"
if [[ "$ORIG_BYPASS" == "on" ]]; then
    TOGGLE_TARGET="off"
fi

"$SZCTL" bypass "$TOGGLE_TARGET" >/dev/null
AFTER_TOGGLE="$("$SZCTL" status --json)"
python3 - "$AFTER_TOGGLE" "$TOGGLE_TARGET" << 'PY'
import json, sys
d = json.loads(sys.argv[1])
want = sys.argv[2] == "on"
got = bool(d.get("state", {}).get("global_bypass", False))
assert got == want, f"bypass round-trip failed: want={want}, got={got}"
PY

"$SZCTL" bypass "$ORIG_BYPASS" >/dev/null
AFTER_RESTORE="$("$SZCTL" status --json)"
python3 - "$AFTER_RESTORE" "$ORIG_BYPASS" << 'PY'
import json, sys
d = json.loads(sys.argv[1])
want = sys.argv[2] == "on"
got = bool(d.get("state", {}).get("global_bypass", False))
assert got == want, f"bypass restore failed: want={want}, got={got}"
t = d["telemetry"]
kind = "wireless" if t.get("is_wireless") else "wired"
print(
    f"PASS: live Sound Zero.app verified ({kind}, {t['sample_rate']:.0f} Hz, "
    f"buf={t['buffer_frames']}, safety={t['applied_safety_frames']} frames, "
    f"cb={t['callbacks']}, missing blocks={t['total_invalid_blocks']})."
)
PY
