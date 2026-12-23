#!/usr/bin/env bash
# Stage 5 clean-install proof on this Mac (live, root, NOT part of the gate: it restarts coreaudiod
# three times and replaces /Applications/Sound Zero.app).
#
#   1. uninstall whatever is there (settings kept) and check the Mac is clean
#   2. `installer -pkg` the built package and check every installed path, owner, receipt and signature,
#      that coreaudiod registered the driver, and that the app launches and reports a healthy state
#   3. uninstall with the uninstaller *shipped inside the app* and check the Mac is clean again,
#      with no process left and the system output not on Sound Zero
#   4. reinstall (unless --no-reinstall) so the Mac ends on the packaged build
#
# Usage: ./tools/build/package.sh && sudo ./tools/verify/live/test_install_live.sh [--no-reinstall] [pkg]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
REINSTALL=1
PKG=""
for arg in "$@"; do
    case "$arg" in
        --no-reinstall) REINSTALL=0 ;;
        *) PKG="$arg" ;;
    esac
done
if [[ -z "$PKG" ]]; then
    VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml")"
    PKG="$ROOT/build/SoundZero-$VERSION.pkg"
fi
[[ -f "$PKG" ]] || { echo "Missing $PKG. Run ./tools/build/package.sh first." >&2; exit 1; }
[[ "$(id -u)" == "0" && -n "${SUDO_USER:-}" && "$SUDO_USER" != "root" ]] \
    || { echo "Run with sudo from the logged-in user's shell." >&2; exit 1; }

USER_NAME="$SUDO_USER"
USER_UID="$(id -u "$USER_NAME")"
USER_HOME="$(dscl . -read "/Users/$USER_NAME" NFSHomeDirectory | sed 's/^NFSHomeDirectory: //')"
APP="/Applications/Sound Zero.app"
DRIVER="/Library/Audio/Plug-Ins/HAL/SoundZero.driver"
SZCTL_LINK="/usr/local/bin/szctl"
STAGING="/Users/Shared/SoundZero"
RECEIPTS=(com.soundzero.app.pkg com.soundzero.driver.pkg)

step() { printf '\n==> %s\n' "$*"; }
ok() { echo "  ok: $*"; }
fail() { echo "FAIL: $*" >&2; exit 1; }
as_user() { launchctl asuser "$USER_UID" sudo -u "$USER_NAME" "$@"; }

mach_registered() { launchctl print system 2>/dev/null | grep -q '"com.soundzero.driver"'; }
wait_coreaudiod() {
    for _ in $(seq 1 40); do pgrep -x coreaudiod >/dev/null && return 0; sleep 0.25; done
    fail "coreaudiod did not come back"
}
default_output() {
    system_profiler SPAudioDataType -json 2>/dev/null | python3 -c '
import json, sys
for group in json.load(sys.stdin).get("SPAudioDataType", []):
    for dev in group.get("_items", []):
        if dev.get("coreaudio_default_audio_output_device") == "spaudio_yes":
            print(dev.get("_name", "")); sys.exit()'
}

assert_clean() {
    local label="$1"
    for p in "$APP" "$DRIVER" "$SZCTL_LINK" "$STAGING" "$USER_HOME/.local/bin/szctl"; do
        [[ ! -e "$p" && ! -L "$p" ]] || fail "$label: $p still present"
    done
    for r in "${RECEIPTS[@]}"; do
        ! pkgutil --pkg-info "$r" >/dev/null 2>&1 || fail "$label: receipt $r still present"
    done
    ! pgrep -x SoundZero >/dev/null || fail "$label: SoundZero still running"
    wait_coreaudiod
    sleep 2
    ! mach_registered || fail "$label: com.soundzero.driver still registered with launchd"
    local out
    out="$(default_output)"
    [[ "$out" != "Sound Zero" ]] || fail "$label: system output left on Sound Zero"
    ok "$label: no files, receipts, process or Mach service; system output is '${out:-unknown}'"
}

assert_owner() {
    local owner
    owner="$(stat -f %Su:%Sg "$1")"
    [[ "$owner" == "root:wheel" || "$owner" == "root:admin" ]] || fail "$1 owned by $owner"
    if find "$1" ! -user root -print -quit | grep -q .; then fail "$1 has files not owned by root"; fi
    if find "$1" -perm -o+w ! -type l -print -quit | grep -q .; then fail "$1 has world-writable files"; fi
}

uninstall_with() {
    "$@" --user-home "$USER_HOME" | sed 's/^/    /'
}

# ---------------------------------------------------------------------------------------------------
step "Package: $PKG"
pkgutil --check-signature "$PKG" | sed 's/^/    /' || true

step "1. Uninstall the current copy (settings kept)"
if pgrep -x SoundZero >/dev/null; then
    as_user "$STAGING/szctl" quit 2>/dev/null || as_user "$SZCTL_LINK" quit 2>/dev/null || true
fi
uninstall_with "$ROOT/tools/install/uninstall.sh"
assert_clean "before install"

step "2. installer -pkg"
START=$(date +%s)
installer -pkg "$PKG" -target / | sed 's/^/    /'
wait_coreaudiod
for r in "${RECEIPTS[@]}"; do
    pkgutil --pkg-info "$r" >/dev/null || fail "receipt $r missing"
done
ok "receipts ${RECEIPTS[*]}"
[[ -d "$APP" && -d "$DRIVER" ]] || fail "app or driver not installed"
assert_owner "$APP"
assert_owner "$DRIVER"
ok "app and driver owned by root, nothing world-writable"
[[ "$(readlink "$SZCTL_LINK")" == "$APP/Contents/MacOS/szctl" ]] || fail "szctl link: $(readlink "$SZCTL_LINK" || true)"
ok "szctl -> $(readlink "$SZCTL_LINK")"
codesign --verify --strict --deep "$APP" || fail "installed app signature"
codesign --verify --strict "$DRIVER" || fail "installed driver signature"
diff -r "$APP/Contents/Resources/SoundZero.driver" "$DRIVER" >/dev/null || fail "driver differs from app's copy (I8)"
ok "signatures valid; driver is the app's embedded copy"
[[ ! -e "$STAGING" ]] || fail "package created the dev staging copy"
for _ in $(seq 1 20); do mach_registered && break; sleep 0.5; done
mach_registered || fail "coreaudiod did not register com.soundzero.driver"
ok "coreaudiod registered com.soundzero.driver ($(( $(date +%s) - START )) s after install start)"

step "3. Launch the installed app as $USER_NAME"
as_user "$SZCTL_LINK" restart | sed 's/^/    /'
sleep 1
STATUS="$(as_user "$SZCTL_LINK" status --json)"
APP_PATH="$(ps -axo comm= | grep -m1 '/SoundZero$' || true)"
[[ "$APP_PATH" == "$APP/Contents/MacOS/SoundZero" ]] || fail "running app is '$APP_PATH', not the installed one"
ok "running $APP_PATH"
python3 - "$STATUS" << 'PY' || fail "status after install"
import json, sys
d = json.loads(sys.argv[1])
assert d.get("driver_installed") is True, "driver_installed is not true"
assert d.get("last_error") is None, f"last_error: {d.get('last_error')}"
state, t = d.get("state", {}), d.get("telemetry", {})
consent = state.get("consent")
if consent == "Granted":
    assert t.get("driver_holding") is True, "consent Granted but the driver is not holding (I8 attach?)"
    assert int(t.get("callbacks", 0)) > 0, "no audio callbacks"
    print(f"  ok: attached to the driver, {t.get('sample_rate')} Hz / {t.get('buffer_frames')} frames, "
          f"{t.get('callbacks')} callbacks, safety {t.get('applied_safety_frames')} frames")
else:
    print(f"  ok: driver installed, no error (consent {consent}: audio path not exercised)")
PY

step "4. Uninstall with the uninstaller shipped in the app"
uninstall_with "$APP/Contents/Resources/uninstall.sh"
[[ -d "$USER_HOME/Library/Application Support/SoundZero" ]] || fail "uninstall removed settings without --purge"
ok "settings kept"
assert_clean "after uninstall"

if [[ "$REINSTALL" == "1" ]]; then
    step "5. Reinstall for daily use"
    installer -pkg "$PKG" -target / | sed 's/^/    /'
    wait_coreaudiod
    for _ in $(seq 1 20); do mach_registered && break; sleep 0.5; done
    mach_registered || fail "reinstall: driver not registered"
    as_user "$SZCTL_LINK" restart | sed 's/^/    /'
    ok "reinstalled and running"
fi

printf '\nClean install test PASSED\n'
