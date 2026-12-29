#!/usr/bin/env bash
# Builds and signs `Sound Zero.app` (native macOS 15+ SwiftUI + Rust core + embedded SoundZero.driver).
# Keeps `/Applications/Sound Zero.app` as the sole installed app bundle on disk (never leaves
# duplicate staged copies in `/Users/Shared/SoundZero` or `build/`).
#
# Usage: ./tools/build/build-app.sh [identity] [--install] [--restart] [--no-stage] [--out <app-path>]
#   identity is a name or SHA-1, or `-` for ad-hoc. tools/build/identity.sh chooses the default. A
#   Developer ID identity also gets a secure timestamp, which notarization requires (package.sh).
#   `--out <path>` writes the signed bundle only to `<path>` (used by tools/build/package.sh inside a
#   temporary directory that is cleaned up after packaging).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"

INSTALL_APPLICATIONS="${SZ_INSTALL_APPLICATIONS:-1}"
RESTART_APP=0
OUT_PATH=""
SIGN_ARG=""
while [[ $# -gt 0 ]]; do
    case "$1" in
        --install)
            INSTALL_APPLICATIONS=1
            shift
            ;;
        --restart)
            RESTART_APP=1
            shift
            ;;
        --no-stage)
            INSTALL_APPLICATIONS=0
            shift
            ;;
        --out)
            OUT_PATH="${2:?--out requires a path}"
            INSTALL_APPLICATIONS=0
            shift 2
            ;;
        *)
            if [[ -z "$SIGN_ARG" ]]; then
                SIGN_ARG="$1"
            fi
            shift
            ;;
    esac
done

LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
purge_stray_bundle() {
    local p="$1"
    if [[ -d "$p" ]]; then
        [[ -x "$LSREG" ]] && "$LSREG" -u "$p" >/dev/null 2>&1 || true
        rm -rf "$p"
    fi
}

VERSION_AND_BUILD="$("$ROOT/tools/build/version.sh")"
read -r VERSION BUILD_NUMBER <<<"$VERSION_AND_BUILD"

"$ROOT/tools/build/build-driver.sh"
REVISION="$(git -C "$ROOT" describe --always --dirty --abbrev=12 --match '' 2>/dev/null || echo unknown)"
SZ_VERSION="$VERSION" SZ_BUILD_NUMBER="$BUILD_NUMBER" SZ_REVISION="$REVISION" \
cargo build --manifest-path "$ROOT/Cargo.toml" --release -p sz-ffi -p sz-ctl -p sz-host
rm -f "$ROOT/app/.build/release/SoundZero" "$ROOT/app/.build/arm64-apple-macosx/release/SoundZero"
(cd "$ROOT/app" && swift build -c release)

TMP_BUILD=""
if [[ -n "$OUT_PATH" ]]; then
    APP="$OUT_PATH"
else
    TMP_BUILD="$(mktemp -d)"
    trap 'rm -rf "$TMP_BUILD"' EXIT
    APP="$TMP_BUILD/Sound Zero.app"
fi
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/Frameworks"
cp "$ROOT/app/.build/release/SoundZero" "$APP/Contents/MacOS/SoundZero"
cp "$ROOT/target/release/szctl" "$APP/Contents/MacOS/szctl"
cp "$ROOT/target/release/sz-vst3-scanner" "$APP/Contents/MacOS/sz-vst3-scanner"
cp -R "$ROOT/driver/build/SoundZero.driver" "$APP/Contents/Resources/SoundZero.driver"
"$ROOT/tools/build/app-intents-metadata.sh" "$APP/Contents/Resources"
# Michroma + Schibsted Grotesk (SIL OFL 1.1, licence texts ship alongside), loaded through
# ATSApplicationFontsPath.
cp -R "$ROOT/app/Resources/Fonts" "$APP/Contents/Resources/Fonts"
# Sparkle installs updates (D48). Its XPC services are only for sandboxed apps.
SPARKLE="$APP/Contents/Frameworks/Sparkle.framework"
ditto "$ROOT/app/.build/release/Sparkle.framework" "$SPARKLE"
rm -rf "$SPARKLE/XPCServices" "$SPARKLE/Versions/B/XPCServices"
cp "$ROOT/app/.build/artifacts/sparkle/Sparkle/LICENSE" "$APP/Contents/Resources/Sparkle-LICENSE.txt"
# The same script `Settings › Uninstall…` runs with administrator privileges.
cp "$ROOT/tools/install/uninstall.sh" "$APP/Contents/Resources/uninstall.sh"
chmod 755 "$APP/Contents/Resources/uninstall.sh"

ICONSET="$(mktemp -d)/AppIcon.iconset"
swift "$ROOT/tools/build/gen-icon.swift" "$ICONSET"
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
rm -rf "$(dirname "$ICONSET")"

source "$ROOT/tools/release/channel.sh"
cat > "$APP/Contents/Info.plist" << EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleExecutable</key><string>SoundZero</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>CFBundleIdentifier</key><string>com.soundzero.app</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleName</key><string>Sound Zero</string>
    <key>CFBundleDisplayName</key><string>Sound Zero</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>CFBundleVersion</key><string>$BUILD_NUMBER</string>
    <key>LSMinimumSystemVersion</key><string>15.0</string>
    <key>LSUIElement</key><true/>
    <key>SUFeedURL</key><string>$FEED_URL</string>
    <key>SUPublicEDKey</key><string>$SPARKLE_PUBLIC_KEY</string>
    <key>SUVerifyUpdateBeforeExtraction</key><true/>
    <key>SURequireSignedFeed</key><true/>
    <key>SURequireFeedBundleIdentifier</key><true/>
    <key>SUAllowsAutomaticUpdates</key><false/>
    <key>ATSApplicationFontsPath</key><string>Fonts</string>
    <key>NSMicrophoneUsageDescription</key><string>Sound Zero uses the microphones and interface inputs you add, so you can process them and send them to other apps.</string>
    <key>NSBluetoothAlwaysUsageDescription</key><string>Sound Zero lists paired Bluetooth audio devices such as AirPods so you can connect and select them as your output.</string>
</dict>
</plist>
EOF

source "$ROOT/tools/build/identity.sh"
choose_identity "$SIGN_ARG"
# Notarization rejects Developer ID signatures without a secure timestamp.
TS=()
[[ "$ID_NAME" == "Developer ID Application"* ]] && TS=(--timestamp)
DRIVER="$APP/Contents/Resources/SoundZero.driver"
REQ="$DRIVER/Contents/Resources/AppRequirement.txt"
ENTITLEMENTS="$ROOT/app/SoundZero.entitlements"
SCANNER_ENTITLEMENTS="$ROOT/app/Vst3Scanner.entitlements"

# Inside out. Sparkle runs a package update only when its helpers and the app have the same Team ID,
# or the installed helpers belong to root. Our own certificate has no Team ID, so only a copy that the
# package installed can update itself.
sign_sparkle() {
    local part
    for part in "$SPARKLE/Versions/B/Autoupdate" "$SPARKLE/Versions/B/Updater.app" "$SPARKLE"; do
        codesign --force --options runtime "$@" "$part"
    done
}

if [[ -n "$ID_SHA1" ]]; then
    printf '(identifier "com.soundzero.app" or identifier "com.soundzero.cli") and certificate leaf = H"%s"\n' "$ID_SHA1" > "$REQ"
    sign_sparkle ${TS[@]+"${TS[@]}"} --sign "$ID_SHA1"
    codesign --force ${TS[@]+"${TS[@]}"} --sign "$ID_SHA1" --identifier "com.soundzero.driver" "$DRIVER"
    codesign --force ${TS[@]+"${TS[@]}"} --options runtime --sign "$ID_SHA1" --identifier "com.soundzero.ctl" "$APP/Contents/MacOS/szctl"
    codesign --force ${TS[@]+"${TS[@]}"} --options runtime --entitlements "$SCANNER_ENTITLEMENTS" --sign "$ID_SHA1" --identifier "com.soundzero.vst3-scanner" "$APP/Contents/MacOS/sz-vst3-scanner"
    codesign --force ${TS[@]+"${TS[@]}"} --options runtime --entitlements "$ENTITLEMENTS" --sign "$ID_SHA1" --identifier "com.soundzero.app" "$APP"
    echo "Signed Sound Zero.app with '$ID_NAME' (Hardened Runtime)"
elif [[ "${SZ_ALLOW_ADHOC:-0}" == "1" ]]; then
    printf 'identifier "com.soundzero.app" or identifier "com.soundzero.cli"\n' > "$REQ"
    sign_sparkle --sign -
    codesign --force --sign - --identifier "com.soundzero.driver" "$DRIVER"
    codesign --force --options runtime --sign - --identifier "com.soundzero.ctl" "$APP/Contents/MacOS/szctl"
    codesign --force --options runtime --entitlements "$SCANNER_ENTITLEMENTS" --sign - --identifier "com.soundzero.vst3-scanner" "$APP/Contents/MacOS/sz-vst3-scanner"
    codesign --force --options runtime --entitlements "$ENTITLEMENTS" --sign - --identifier "com.soundzero.app" "$APP"
    echo "WARNING: Signed Sound Zero.app ad-hoc (Hardened Runtime)"
else
    echo "No signing identity found. Run ./tools/build/create-certificate.sh, pass an identity or set SZ_ALLOW_ADHOC=1." >&2
    exit 1
fi

codesign --verify --strict --deep "$APP"

if [[ "$INSTALL_APPLICATIONS" == "0" ]]; then
    echo "Built $APP ($VERSION, build $BUILD_NUMBER)"
    exit 0
fi

DEST_APP="/Applications/Sound Zero.app"
DEST_CTL="$DEST_APP/Contents/MacOS/szctl"

# The package installs the app as root, so replacing that copy needs an administrator once. Ask before
# quitting the running app: after a cancelled prompt it keeps playing.
if [[ -d "$DEST_APP/Contents" && ! -w "$DEST_APP/Contents" ]]; then
    echo "$DEST_APP came from the installer package. macOS asks for an administrator password to replace it."
    if ! osascript -e "do shell script \"/usr/sbin/chown -R $(id -u):$(id -g) '$DEST_APP'\" with prompt \"Sound Zero: replace the installed app with a development build.\" with administrator privileges" >/dev/null; then
        echo "Not installed. The app in /Applications is unchanged." >&2
        exit 1
    fi
fi

if [[ "$RESTART_APP" == "1" ]]; then
    if [[ -x "$DEST_CTL" ]]; then
        "$DEST_CTL" quit >/dev/null 2>&1 || true
    fi
    if pgrep -x SoundZero >/dev/null 2>&1; then
        osascript -e 'tell application "Sound Zero" to quit' >/dev/null 2>&1 || true
        for _ in 1 2 3 4; do
            pgrep -x SoundZero >/dev/null 2>&1 || break
            sleep 0.25
        done
    fi
    if pgrep -x SoundZero >/dev/null 2>&1; then
        pkill -x SoundZero >/dev/null 2>&1 || true
        for _ in 1 2 3 4 5 6; do
            pgrep -x SoundZero >/dev/null 2>&1 || break
            sleep 0.25
        done
    fi
fi

rm -rf "$DEST_APP.tmp"
ditto "$APP" "$DEST_APP.tmp"
chmod -R a+rX "$DEST_APP.tmp"
rm -rf "$DEST_APP"
mv "$DEST_APP.tmp" "$DEST_APP"
codesign --verify --strict --deep "$DEST_APP"
purge_stray_bundle "/Users/Shared/SoundZero/Sound Zero.app"
purge_stray_bundle "$ROOT/build/Sound Zero.app"
echo "Installed Sound Zero.app at: $DEST_APP"

if [[ -d "/usr/local/bin" && -w "/usr/local/bin" ]]; then
    ln -sfn "$DEST_CTL" /usr/local/bin/szctl
    echo "Linked /usr/local/bin/szctl -> $DEST_CTL"
elif [[ -d "$HOME/.local/bin" && -w "$HOME/.local/bin" ]]; then
    ln -sfn "$DEST_CTL" "$HOME/.local/bin/szctl"
    echo "Linked $HOME/.local/bin/szctl -> $DEST_CTL"
fi

if [[ "$RESTART_APP" == "1" ]]; then
    "$DEST_CTL" restart
fi
