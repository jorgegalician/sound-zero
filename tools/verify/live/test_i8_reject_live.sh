#!/usr/bin/env bash
# Live Invariant I8 proof against the installed SoundZero.driver (NOT part of the gate: it needs
# the driver installed in coreaudiod). Needs no root and never disturbs the running app: every
# probe asks for a wrong protocol version, so no probe can attach even if I8 let it through.
#
# Sends attach messages from probe binaries signed with different identities and checks the reply:
#   1. a wrong magic number                          -> BAD_MESSAGE (shape check runs first)
#   2. a linker-signed binary (identifier i8-probe)  -> REFUSED
#   3. ad-hoc signed as com.example.intruder         -> REFUSED
#   4. ad-hoc signed as com.soundzero.app (spoof)    -> REFUSED when the driver's requirement pins a
#      certificate; with an identifier-only requirement (ad-hoc builds, D17) the spoof gets past I8
#      (BUSY or BAD_VERSION). The test reports that as a known gap instead of failing, and fails
#      if a certificate-pinned driver ever lets the spoof through.
#
# Usage: ./tools/verify/live/test_i8_reject_live.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
DRIVER="/Library/Audio/Plug-Ins/HAL/SoundZero.driver"
REQ_FILE="$DRIVER/Contents/Resources/AppRequirement.txt"
# coreaudiod (_coreaudiod) must read each probe's on-disk signature: stage outside $HOME.
STAGE="/Users/Shared/SoundZero/i8-probe.$$"

fail() { echo "FAIL: $*" >&2; exit 1; }
ok() { echo "  ok: $*"; }
step() { printf '\n==> %s\n' "$*"; }
cleanup() { rm -rf "$STAGE"; }
trap cleanup EXIT

[[ -d "$DRIVER" ]] || fail "SoundZero.driver is not installed"
[[ -r "$REQ_FILE" ]] || fail "cannot read $REQ_FILE"
REQ="$(cat "$REQ_FILE")"
PINNED=0
grep -q "certificate" <<<"$REQ" && PINNED=1
echo "Driver requirement: $REQ"

mkdir -p "$STAGE"
chmod 755 "$STAGE"
clang -std=c11 -Wall -Wextra -Werror -O1 -I "$ROOT/driver/include" \
    "$ROOT/tools/verify/live/i8_probe.c" -o "$STAGE/i8-probe"

probe() { # <binary> [mode]
    "$1" "${2:-attach}" || true
}

signed_copy() { # <name> <identifier>
    cp "$STAGE/i8-probe" "$STAGE/$1"
    codesign --force --sign - --identifier "$2" "$STAGE/$1" 2>/dev/null
    chmod 755 "$STAGE/$1"
    echo "$STAGE/$1"
}

step "1. malformed message"
GOT="$(probe "$STAGE/i8-probe" bad-magic)"
[[ "$GOT" == "BAD_MESSAGE" ]] || fail "wrong magic got $GOT, want BAD_MESSAGE"
ok "wrong magic -> $GOT"

step "2. linker-signed binary"
ID="$(codesign -dv "$STAGE/i8-probe" 2>&1 | sed -n 's/^Identifier=//p')"
GOT="$(probe "$STAGE/i8-probe")"
[[ "$GOT" == "REFUSED" ]] || fail "identifier '$ID' got $GOT, want REFUSED"
ok "identifier '$ID' -> $GOT"

step "3. ad-hoc signed with a foreign identifier"
BIN="$(signed_copy intruder com.example.intruder)"
GOT="$(probe "$BIN")"
[[ "$GOT" == "REFUSED" ]] || fail "com.example.intruder got $GOT, want REFUSED"
ok "com.example.intruder -> $GOT"

step "4. ad-hoc signed as com.soundzero.app (identifier spoof)"
BIN="$(signed_copy spoof com.soundzero.app)"
GOT="$(probe "$BIN")"
if [[ "$PINNED" == "1" ]]; then
    [[ "$GOT" == "REFUSED" ]] || fail "certificate-pinned driver let a spoofed identifier through ($GOT)"
    ok "spoofed com.soundzero.app -> $GOT (certificate pinned)"
else
    case "$GOT" in
        BUSY|BAD_VERSION) echo "  KNOWN GAP (D17): spoofed com.soundzero.app passed I8 ($GOT); the" \
                               "identifier-only requirement needs a signing certificate to close" ;;
        REFUSED) ok "spoofed com.soundzero.app -> REFUSED" ;;
        *) fail "spoofed com.soundzero.app got $GOT" ;;
    esac
fi

step "5. the app is unaffected"
if command -v szctl >/dev/null; then
    szctl status | grep -q "^Status: *ACTIVE" || fail "app is not ACTIVE after the probes"
    ok "szctl status: ACTIVE"
else
    echo "  skipped: szctl not on PATH"
fi

printf '\nI8 LIVE CHECKS PASSED.\n'
