#!/usr/bin/env bash
# Installs ONLY SoundZero.driver into /Library/Audio/Plug-Ins/HAL/ (never touches other drivers).
# Requires sudo and restarts coreaudiod (brief 1-2 s audio pause).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
SRC="${1:-$ROOT/driver/build/SoundZero.driver}"
DST="/Library/Audio/Plug-Ins/HAL/SoundZero.driver"

[[ -d "$SRC" ]] || { echo "Missing $SRC. Run ./tools/build/sign-dev.sh first." >&2; exit 1; }
[[ -f "$SRC/Contents/Resources/AppRequirement.txt" ]] || { echo "Missing AppRequirement.txt. Run ./tools/build/sign-dev.sh first." >&2; exit 1; }
codesign --verify --strict "$SRC"

TMP="$(sudo mktemp -d /private/var/tmp/soundzero.XXXXXX)"
trap 'sudo rm -rf "$TMP"' EXIT
sudo ditto "$SRC" "$TMP/SoundZero.driver"
sudo mkdir -p /Library/Audio/Plug-Ins/HAL
sudo rm -rf "$DST"
sudo mv "$TMP/SoundZero.driver" "$DST"
sudo chown -R root:wheel "$DST"
sudo chmod -R go-w "$DST"
sudo killall coreaudiod || true
sleep 3

if ! launchctl print system 2>/dev/null | grep -q '"com.soundzero.driver"'; then
    sudo killall coreaudiod || true
    sleep 3
fi

if launchctl print system 2>/dev/null | grep -q '"com.soundzero.driver"'; then
    echo "SoundZero.driver installed and com.soundzero.driver Mach service is registered."
else
    echo "Installed $DST, but Mach service not yet visible. Check: log show --last 2m --predicate 'process == \"coreaudiod\"' | grep -i 'Sound Zero'" >&2
    exit 1
fi
