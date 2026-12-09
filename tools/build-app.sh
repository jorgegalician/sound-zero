#!/usr/bin/env bash
# Builds and signs `Sound Zero.app` (native macOS 15+ SwiftUI + Rust core + embedded SoundZero.driver)
# and stages a `_coreaudiod`-readable copy at `/Users/Shared/SoundZero/Sound Zero.app`.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"

"$ROOT/tools/build-driver.sh"
cargo build --manifest-path "$ROOT/Cargo.toml" --release -p sz-ffi
rm -f "$ROOT/app/.build/release/SoundZero" "$ROOT/app/.build/arm64-apple-macosx/release/SoundZero"
(cd "$ROOT/app" && swift build -c release)

APP="$ROOT/build/Sound Zero.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$ROOT/app/.build/release/SoundZero" "$APP/Contents/MacOS/SoundZero"
cp -R "$ROOT/driver/build/SoundZero.driver" "$APP/Contents/Resources/SoundZero.driver"

cat > "$APP/Contents/Info.plist" << 'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleExecutable</key><string>SoundZero</string>
    <key>CFBundleIdentifier</key><string>com.soundzero.app</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleName</key><string>Sound Zero</string>
    <key>CFBundleDisplayName</key><string>Sound Zero</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>0.1.0</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>LSMinimumSystemVersion</key><string>15.0</string>
    <key>NSMicrophoneUsageDescription</key><string>Sound Zero captures audio from your hardware audio interface inputs so you can route and process them.</string>
</dict>
</plist>
EOF

ID="${1:-${SZ_SIGN_ID:-$(security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Apple Development[^"]*\)".*/\1/p' | head -1)}}"
DRIVER="$APP/Contents/Resources/SoundZero.driver"
REQ="$DRIVER/Contents/Resources/AppRequirement.txt"

if [[ -n "$ID" && "$ID" != "-" ]]; then
    SHA1="$(security find-certificate -c "$ID" -Z | sed -n 's/^SHA-1 hash: //p' | head -1)"
    printf '(identifier "com.soundzero.app" or identifier "com.soundzero.cli") and certificate leaf = H"%s"\n' "$SHA1" > "$REQ"
    codesign --force --sign "$ID" --identifier "com.soundzero.driver" "$DRIVER"
    codesign --force --sign "$ID" --identifier "com.soundzero.app" "$APP"
    echo "Signed Sound Zero.app with '$ID'"
elif [[ "${SZ_ALLOW_ADHOC:-0}" == "1" ]]; then
    printf 'identifier "com.soundzero.app" or identifier "com.soundzero.cli"\n' > "$REQ"
    codesign --force --sign - --identifier "com.soundzero.driver" "$DRIVER"
    codesign --force --sign - --identifier "com.soundzero.app" "$APP"
    echo "WARNING: Signed Sound Zero.app ad-hoc"
else
    echo "No Apple Development identity found. Pass an identity or set SZ_ALLOW_ADHOC=1." >&2
    exit 1
fi

codesign --verify --strict --deep "$APP"

STAGED_DIR="/Users/Shared/SoundZero"
STAGED_APP="$STAGED_DIR/Sound Zero.app"
mkdir -p "$STAGED_DIR"
chmod 755 "$STAGED_DIR"
rm -rf "$STAGED_APP.tmp"
ditto "$APP" "$STAGED_APP.tmp"
chmod -R a+rX "$STAGED_APP.tmp"
rm -rf "$STAGED_APP"
mv "$STAGED_APP.tmp" "$STAGED_APP"
codesign --verify --strict --deep "$STAGED_APP"
echo "Staged Sound Zero.app at: $STAGED_APP"
