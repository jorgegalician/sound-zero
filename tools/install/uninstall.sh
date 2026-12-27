#!/bin/bash
# Removes Sound Zero from this Mac: the app, SoundZero.driver (then restarts coreaudiod), the
# szctl link, the dev staging copy and the installer receipts. Settings and chains in
# ~/Library/Application Support/SoundZero are kept unless --purge is given.
#
# Ships inside the app (Contents/Resources/uninstall.sh); `Settings › Uninstall…` runs it with
# administrator privileges and `--no-quit`, after releasing the output and the login item itself.
#
# Usage:
#   sudo ./tools/install/uninstall.sh [--purge] [--user-home DIR] [--no-quit]
#   ./tools/install/uninstall.sh --dry-run [--purge] [--user-home DIR]   # list only, changes nothing
#
# Only these fixed paths are touched; nothing is globbed and no other HAL driver is affected.
set -euo pipefail

PURGE=0
DRY_RUN=0
QUIT_APP=1
USER_HOME=""
while [[ $# -gt 0 ]]; do
    case "$1" in
        --purge) PURGE=1 ;;
        --dry-run) DRY_RUN=1 ;;
        --no-quit) QUIT_APP=0 ;;
        --user-home) USER_HOME="${2:-}"; shift ;;
        *) echo "Unknown argument: $1" >&2; exit 2 ;;
    esac
    shift
done

if [[ -z "$USER_HOME" ]]; then
    if [[ -n "${SUDO_USER:-}" ]]; then
        USER_HOME="$(dscl . -read "/Users/$SUDO_USER" NFSHomeDirectory | sed 's/^NFSHomeDirectory: //')"
    else
        USER_HOME="$HOME"
    fi
fi
if [[ "$USER_HOME" != /* || "$USER_HOME" == "/" || ! -d "$USER_HOME" ]]; then
    echo "Refusing to use '$USER_HOME' as the user's home directory." >&2
    exit 2
fi

if [[ "$DRY_RUN" == "0" && "$(id -u)" != "0" ]]; then
    echo "Run with sudo (the app and driver are owned by root), or pass --dry-run." >&2
    exit 1
fi

APP="/Applications/Sound Zero.app"
DRIVER="/Library/Audio/Plug-Ins/HAL/SoundZero.driver"
STAGING="/Users/Shared/SoundZero"
USER_DATA="$USER_HOME/Library/Application Support/SoundZero"
# What Sparkle keeps: downloaded updates, and the answer about automatic checks.
UPDATE_DATA=("$USER_HOME/Library/Caches/com.soundzero.app" "$USER_HOME/Library/Preferences/com.soundzero.app.plist")
LINKS=("/usr/local/bin/szctl" "$USER_HOME/.local/bin/szctl")
RECEIPTS=("com.soundzero.app.pkg" "com.soundzero.driver.pkg")

remove() {
    local path="$1"
    if [[ ! -e "$path" && ! -L "$path" ]]; then
        echo "absent:  $path"
    elif [[ "$DRY_RUN" == "1" ]]; then
        echo "remove:  $path"
    else
        rm -rf "$path"
        echo "removed: $path"
    fi
}

if [[ "$QUIT_APP" == "1" ]] && pgrep -x SoundZero >/dev/null 2>&1; then
    if [[ "$DRY_RUN" == "1" ]]; then
        echo "quit:    Sound Zero (running)"
    else
        # SIGTERM; even a hard exit hands the output back within 2 s (hide-on-crash, I1).
        pkill -x SoundZero || true
        for _ in 1 2 3 4 5 6 7 8 9 10; do
            pgrep -x SoundZero >/dev/null 2>&1 || break
            sleep 0.5
        done
        echo "quit:    Sound Zero"
    fi
fi

remove "$APP"
remove "$STAGING"
for link in "${LINKS[@]}"; do
    # Only our own link: never a szctl that something else put there.
    target="$(readlink "$link" 2>/dev/null || true)"
    if [[ -L "$link" && ( "$target" == *SoundZero* || "$target" == *"Sound Zero.app"* ) ]]; then
        remove "$link"
    else
        echo "absent:  $link"
    fi
done

DRIVER_PRESENT=0
[[ -e "$DRIVER" ]] && DRIVER_PRESENT=1
remove "$DRIVER"
if [[ "$DRIVER_PRESENT" == "1" ]]; then
    if [[ "$DRY_RUN" == "1" ]]; then
        echo "restart: coreaudiod"
    else
        killall coreaudiod 2>/dev/null || true
        echo "restart: coreaudiod"
    fi
fi

for receipt in "${RECEIPTS[@]}"; do
    if pkgutil --pkg-info "$receipt" >/dev/null 2>&1; then
        if [[ "$DRY_RUN" == "1" ]]; then
            echo "forget:  $receipt"
        else
            pkgutil --forget "$receipt" >/dev/null
            echo "forgot:  $receipt"
        fi
    else
        echo "absent:  receipt $receipt"
    fi
done

if [[ "$PURGE" == "1" ]]; then
    remove "$USER_DATA"
    for path in "${UPDATE_DATA[@]}"; do remove "$path"; done
else
    echo "kept:    $USER_DATA (pass --purge to delete settings and chains)"
fi
