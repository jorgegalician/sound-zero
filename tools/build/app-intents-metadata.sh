#!/usr/bin/env bash
# Writes `Metadata.appintents` into <resources-dir>. macOS reads it to list the app's Shortcuts
# actions; Xcode makes it for its own projects and `swift build` does not (D54). Run after
# `swift build -c release`, and before signing.
#
# Usage: ./tools/build/app-intents-metadata.sh <resources-dir>
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
OUT="${1:?Usage: app-intents-metadata.sh <resources-dir>}"
SRC="$ROOT/app/Sources/SoundZeroApp"
TARGET="arm64-apple-macos15.0"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

echo '["AppIntent","AppEnum","AppShortcutsProvider","DynamicOptionsProvider"]' > "$WORK/protocols.json"
find "$SRC" -name '*.swift' | sort > "$WORK/sources.txt"
echo "$WORK/app.swiftconstvalues" > "$WORK/values.txt"
swiftc -typecheck -swift-version 6 -parse-as-library -whole-module-optimization \
    -module-name SoundZeroApp -target "$TARGET" \
    -I "$ROOT/app/Sources/CSoundZeroFFI" -F "$ROOT/app/.build/release" \
    -emit-const-values-path "$WORK/app.swiftconstvalues" \
    -Xfrontend -const-gather-protocols-file -Xfrontend "$WORK/protocols.json" \
    "@$WORK/sources.txt"
xcrun appintentsmetadataprocessor --output "$OUT" --module-name SoundZeroApp \
    --toolchain-dir "$(xcode-select -p)/Toolchains/XcodeDefault.xctoolchain" \
    --sdk-root "$(xcrun --show-sdk-path)" \
    --xcode-version "$(xcodebuild -version | awk '/^Build version/ {print $3}')" \
    --platform-family macOS --deployment-target 15.0 --target-triple "$TARGET" \
    --source-file-list "$WORK/sources.txt" --swift-const-vals-list "$WORK/values.txt" \
    --force --no-app-shortcuts-localization > "$WORK/log" 2>&1 || { cat "$WORK/log" >&2; exit 1; }

# The processor reports success when it finds nothing.
python3 - "$OUT/Metadata.appintents/extract.actionsdata" "$SRC/App/ShortcutsIntents.swift" <<'PY'
import json, pathlib, re, sys
listed = set(json.loads(pathlib.Path(sys.argv[1]).read_text())["actions"])
declared = set(re.findall(r"struct (\w+): AppIntent \{", pathlib.Path(sys.argv[2]).read_text()))
if listed != declared or not declared:
    sys.exit(f"Shortcuts metadata lists {sorted(listed)}, but the app declares {sorted(declared)}")
print(f"Shortcuts metadata: {len(listed)} actions")
PY
