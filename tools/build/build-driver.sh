#!/usr/bin/env bash
# Builds `driver/build/SoundZero.driver` (arm64 macOS 15+ AudioServerPlugIn bundle).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BUNDLE="$ROOT/driver/build/SoundZero.driver"

rm -rf "$BUNDLE"
mkdir -p "$BUNDLE/Contents/MacOS" "$BUNDLE/Contents/Resources"
cp "$ROOT/driver/Info.plist" "$BUNDLE/Contents/Info.plist"

clang -std=c11 -O2 -Wall -Wextra -Werror \
    -bundle -arch arm64 -mmacosx-version-min=15.0 \
    -I "$ROOT/driver/include" -I "$ROOT/driver/src" \
    "$ROOT/driver/src/driver_clock.c" \
    "$ROOT/driver/src/driver_security.c" \
    "$ROOT/driver/src/driver_props.c" \
    "$ROOT/driver/src/driver_plugin.c" \
    "$ROOT/driver/src/driver_volume.c" \
    "$ROOT/driver/src/driver_clients.c" \
    -framework CoreAudio -framework CoreFoundation -framework Security \
    -o "$BUNDLE/Contents/MacOS/SoundZero"

echo "Built $BUNDLE"
