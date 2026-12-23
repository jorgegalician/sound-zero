#!/usr/bin/env bash
# Cleanly removes ONLY SoundZero.driver (never touches any other HAL driver).
set -euo pipefail

DST="/Library/Audio/Plug-Ins/HAL/SoundZero.driver"
if [[ -d "$DST" ]]; then
    sudo rm -rf "$DST"
    sudo killall coreaudiod || true
    echo "Removed $DST and restarted coreaudiod."
else
    echo "$DST is not installed."
fi
