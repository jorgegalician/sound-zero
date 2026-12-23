#!/usr/bin/env bash
# Live per-app volume proof (D14, D18) against the running Sound Zero.app, through the real
# driver and the system default output (NOT part of the gate: it plays a quiet tone and restarts
# the app once).
#
# Plays a 1 kHz tone at -60 dBFS with `afplay` and checks, over `szctl`:
#   1. the app that plays it is listed and playing, with its meter at the tone's level
#   2. its volume attenuates both its meter and the mixed system input (50% = -12 dB)
#   3. at volume 0 it stays listed and playing (its own level is measured before its volume)
#   4. after it stops it stays listed for 10 s (dimmed after 2 s), then leaves the list
#   5. a favourite stays listed while silent, also after an app restart; unstarring removes it
# The owner's volume and favourite for that app are restored on exit.
#
# Usage: ./tools/verify/live/test_apps_live.sh [--no-restart]
set -euo pipefail

SZCTL="${SZCTL_BIN:-szctl}"
RESTART=1
[[ "${1:-}" == "--no-restart" ]] && RESTART=0
TMP="$(mktemp -d)"
TONE="$TMP/tone.wav"
AFPLAY_PID=""
APP_ID=""
ORIG_VOLUME=""
ORIG_FAV=""

fail() { echo "FAIL: $*" >&2; exit 1; }
ok() { echo "  ok: $*"; }
step() { printf '\n==> %s\n' "$*"; }

status() { "$SZCTL" status --json; }
# app_field <id> <field>: the field of the listed app, or "absent".
app_field() {
    status | python3 -c '
import json, sys
apps = json.load(sys.stdin).get("apps", [])
a = next((a for a in apps if a["id"] == sys.argv[1]), None)
print("absent" if a is None else json.dumps(a.get(sys.argv[2])))' "$1" "$2"
}
app_peak() {
    status | python3 -c '
import json, sys
apps = json.load(sys.stdin).get("apps", [])
a = next((a for a in apps if a["id"] == sys.argv[1]), None)
print("absent" if a is None else max(a["peak_left_dbfs"], a["peak_right_dbfs"]))' "$1"
}
system_peak() {
    status | python3 -c '
import json, sys
m = [m for m in json.load(sys.stdin).get("meters", []) if m["id"] == "system"]
print(m[0]["peak_dbfs"] if m else "absent")'
}
in_range() { python3 -c 'import sys; v=sys.argv[1]; sys.exit(0 if v not in ("absent","null") and float(sys.argv[2]) <= float(v) <= float(sys.argv[3]) else 1)' "$@"; }
# max_peak <fn> <id>: the highest of 6 readings 0.3 s apart (peaks are per tick).
max_peak() {
    local best=-200 v
    for _ in 1 2 3 4 5 6; do
        v="$("$@")"
        [[ "$v" == "absent" || "$v" == "null" ]] && v=-200
        best="$(python3 -c 'import sys; print(max(float(sys.argv[1]), float(sys.argv[2])))' "$best" "$v")"
        sleep 0.3
    done
    echo "$best"
}

start_tone() {
    afplay "$TONE" &
    AFPLAY_PID=$!
}
stop_tone() {
    [[ -n "$AFPLAY_PID" ]] && kill "$AFPLAY_PID" 2>/dev/null || true
    [[ -n "$AFPLAY_PID" ]] && wait "$AFPLAY_PID" 2>/dev/null || true
    AFPLAY_PID=""
}

cleanup() {
    stop_tone
    if [[ -n "$APP_ID" ]]; then
        "$SZCTL" app-volume "$APP_ID" "${ORIG_VOLUME:-100}" >/dev/null 2>&1 || true
        [[ "$ORIG_MUTED" == "true" ]] && "$SZCTL" app-mute "$APP_ID" on >/dev/null 2>&1 || true
        "$SZCTL" app-fav "$APP_ID" "$([[ "$ORIG_FAV" == "true" ]] && echo on || echo off)" >/dev/null 2>&1 || true
    fi
    rm -rf "$TMP"
}
trap cleanup EXIT

step "Preconditions: Sound Zero.app is routing and is the system output"
status | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["state"]["consent"] == "Granted", "consent not granted: run szctl start <device>"
assert d["telemetry"]["driver_holding"], "driver not holding"
assert d["last_error"] is None, d["last_error"]' || fail "Sound Zero.app is not routing"
ok "routing"

# 60 s of a 1 kHz sine at -60 dBFS (amplitude 0.001), 48 kHz stereo 16-bit.
python3 - "$TONE" <<'PY'
import math, struct, sys, wave
w = wave.open(sys.argv[1], "wb")
w.setnchannels(2); w.setsampwidth(2); w.setframerate(48000)
amp = 0.001 * 32767
frames = b"".join(struct.pack("<hh", s, s) for s in
                  (int(round(amp * math.sin(2 * math.pi * 1000 * n / 48000))) for n in range(48000)))
w.writeframes(frames * 60)
w.close()
PY

step "1. The playing app is listed and playing at the tone's level"
BEFORE="$(status | python3 -c 'import json,sys; print(" ".join(a["id"] for a in json.load(sys.stdin).get("apps", []) if a["playing"]))')"
start_tone
APP_ID=""
for _ in $(seq 1 20); do
    sleep 0.25
    APP_ID="$(status | python3 -c '
import json, sys
before = set(sys.argv[1].split())
apps = json.load(sys.stdin).get("apps", [])
hits = [a["id"] for a in apps if a["playing"] and -63 <= max(a["peak_left_dbfs"], a["peak_right_dbfs"]) <= -57]
new = [h for h in hits if h not in before]
print((new or hits or [""])[0])' "$BEFORE")"
    [[ -n "$APP_ID" ]] && break
done
[[ -n "$APP_ID" ]] || fail "no app listed playing at -60 dBFS: $("$SZCTL" apps)"
ORIG_VOLUME="$(app_field "$APP_ID" volume | python3 -c 'import sys; print(round(float(sys.stdin.read())*100))')"
ORIG_FAV="$(app_field "$APP_ID" favorite)"
ORIG_MUTED="$(app_field "$APP_ID" muted)"
"$SZCTL" app-volume "$APP_ID" 100 >/dev/null
"$SZCTL" app-fav "$APP_ID" off >/dev/null
ok "$APP_ID listed (owner settings: volume ${ORIG_VOLUME}%, favourite $ORIG_FAV; restored on exit)"
P="$(max_peak app_peak "$APP_ID")"
in_range "$P" -61.5 -58.5 || fail "app meter $P dBFS, expected about -60"
S="$(max_peak system_peak)"
in_range "$S" -61.5 -58.5 || fail "system input $S dBFS, expected about -60 (other audio playing?)"
ok "app meter $P dBFS, system input $S dBFS"

step "2. Volume 50% attenuates the app by 12 dB, in its meter and in the mix"
"$SZCTL" app-volume "$APP_ID" 50 >/dev/null
sleep 1.2 # the next UI tick (<= 0.5 s) writes the gain; the one after clears the old peak
P="$(max_peak app_peak "$APP_ID")"
in_range "$P" -73.5 -70.5 || fail "app meter $P dBFS at 50%, expected about -72"
S="$(max_peak system_peak)"
in_range "$S" -73.5 -70.5 || fail "system input $S dBFS at 50%, expected about -72"
ok "app meter $P dBFS, system input $S dBFS"

step "2b. The mute button silences the app, keeps its 50% volume, and unmute restores it"
"$SZCTL" app-mute "$APP_ID" on >/dev/null
sleep 1.2
S="$(max_peak system_peak)"
python3 -c 'import sys; sys.exit(0 if float(sys.argv[1]) < -100 else 1)' "$S" \
    || fail "system input $S dBFS with the app muted, expected silence"
[[ "$(app_field "$APP_ID" muted)" == "true" ]] || fail "app not reported as muted"
[[ "$(app_field "$APP_ID" volume)" == "0.5" ]] || fail "mute changed the app's volume"
"$SZCTL" app-mute "$APP_ID" off >/dev/null
sleep 1.2
S="$(max_peak system_peak)"
in_range "$S" -73.5 -70.5 || fail "system input $S dBFS after unmute, expected about -72"
ok "silent while muted, back to $S dBFS at 50% after unmute"

step "3. Volume 0 mutes the app but it stays listed and playing"
"$SZCTL" app-volume "$APP_ID" 0 >/dev/null
sleep 1.2
S="$(max_peak system_peak)"
python3 -c 'import sys; sys.exit(0 if float(sys.argv[1]) < -100 else 1)' "$S" \
    || fail "system input $S dBFS with the app at 0, expected silence"
for _ in 1 2 3 4 5 6 7 8 9 10 11 12; do
    [[ "$(app_field "$APP_ID" playing)" == "true" ]] || fail "muted app not listed as playing"
    sleep 1
done
ok "silent in the mix, still listed and playing 12 s later"
"$SZCTL" app-volume "$APP_ID" 100 >/dev/null

step "4. After it stops it stays listed for 10 s, dimmed after 2 s, then leaves"
sleep 0.5
stop_tone
T0="$(python3 -c 'import time; print(time.monotonic())')"
DIMMED=""
GONE=""
while :; do
    NOW="$(python3 -c 'import sys, time; print(round(time.monotonic() - float(sys.argv[1]), 2))' "$T0")"
    PLAYING="$(app_field "$APP_ID" playing)"
    if [[ "$PLAYING" == "absent" ]]; then GONE="$NOW"; break; fi
    [[ -z "$DIMMED" && "$PLAYING" == "false" ]] && DIMMED="$NOW"
    python3 -c 'import sys; sys.exit(0 if float(sys.argv[1]) < 14 else 1)' "$NOW" || break
    sleep 0.2
done
[[ -n "$GONE" ]] || fail "still listed 14 s after it stopped"
# Bounds: the hold, plus up to two 0.5 s ticks while the panel is closed (the one that sees the
# stream end, the one that applies the expiry), plus polling; never shorter than the hold.
in_range "${DIMMED:-absent}" 1.9 3.4 || fail "dimmed after ${DIMMED:-never} s, expected about 2"
in_range "$GONE" 9.9 11.4 || fail "left the list after $GONE s, expected about 10"
ok "dimmed after $DIMMED s, left the list after $GONE s"

step "5. A favourite stays listed while silent, across a restart, until unstarred"
"$SZCTL" app-fav "$APP_ID" on >/dev/null
sleep 0.6
[[ "$(app_field "$APP_ID" favorite)" == "true" ]] || fail "favourite not listed"
if [[ "$RESTART" == "1" ]]; then
    "$SZCTL" restart >/dev/null
    for _ in $(seq 1 20); do
        [[ "$(app_field "$APP_ID" favorite)" == "true" ]] && break
        sleep 0.25
    done
    [[ "$(app_field "$APP_ID" favorite)" == "true" ]] || fail "favourite not listed after restart"
    NAME="$(app_field "$APP_ID" name)"
    [[ "$NAME" != "\"$APP_ID\"" ]] || fail "favourite listed by id, not name, after restart"
    ok "listed after restart as $NAME, silent"
fi
"$SZCTL" app-fav "$APP_ID" off >/dev/null
sleep 0.6
[[ "$(app_field "$APP_ID" playing)" == "absent" ]] || fail "unstarred silent app still listed"
ok "unstarring removes it"

printf '\nPER-APP VOLUME LIVE TEST PASSED (%s).\n' "$APP_ID"
