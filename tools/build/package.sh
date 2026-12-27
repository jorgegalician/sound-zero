#!/usr/bin/env bash
# Builds the installer: build/SoundZero-<version>.pkg.
#
# The package holds two components, installed in this order:
#   com.soundzero.driver.pkg  /Library/Audio/Plug-Ins/HAL/SoundZero.driver  (postinstall restarts coreaudiod)
#   com.soundzero.app.pkg     /Applications/Sound Zero.app                  (preinstall quits a running app;
#                                                                            postinstall links /usr/local/bin/szctl
#                                                                            and relaunches the app if it was running)
# The driver is the exact signed copy embedded in the app, so its AppRequirement.txt (I8) matches.
#
# Signing tiers (D17):
#   - code: `tools/build/identity.sh` rules (Developer ID Application > our own "Sound Zero" certificate >
#     Apple Development > ad-hoc with SZ_ALLOW_ADHOC=1). Pass an identity as the first argument or set SZ_SIGN_ID.
#   - package: SZ_INSTALLER_ID, else the first "Developer ID Installer" identity, else unsigned.
#   - notarization: only when SZ_NOTARY_PROFILE names a `xcrun notarytool store-credentials` profile; it
#     needs Developer ID on both the code and the package, then the ticket is stapled.
#
# Usage: ./tools/build/package.sh [identity] [--skip-build]
#   --skip-build reuses build/Sound Zero.app as it is.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"

SKIP_BUILD=0
SIGN_ARG=()
for arg in "$@"; do
    if [[ "$arg" == "--skip-build" ]]; then
        SKIP_BUILD=1
    else
        SIGN_ARG=("$arg")
    fi
done

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

if [[ "$SKIP_BUILD" == "0" ]]; then
    APP="$WORK/Sound Zero.app"
    "$ROOT/tools/build/build-app.sh" --out "$APP" ${SIGN_ARG[@]+"${SIGN_ARG[@]}"}
else
    APP="/Applications/Sound Zero.app"
fi
[[ -d "$APP" ]] || { echo "Missing $APP. Run without --skip-build." >&2; exit 1; }
codesign --verify --strict --deep "$APP"

VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist")"
mkdir -p "$ROOT/build"
OUT="$ROOT/build/SoundZero-$VERSION.pkg"
rm -rf "$ROOT/build/pkg" "$ROOT/build/Sound Zero.app" "$OUT"
mkdir -p "$WORK/app-root/Applications" "$WORK/driver-root/Library/Audio/Plug-Ins/HAL" \
    "$WORK/app-scripts" "$WORK/driver-scripts"

ditto "$APP" "$WORK/app-root/Applications/Sound Zero.app"
ditto "$APP/Contents/Resources/SoundZero.driver" "$WORK/driver-root/Library/Audio/Plug-Ins/HAL/SoundZero.driver"

# Installer scripts run as root. Each one exits 0 on its own failures so a stuck coreaudiod or a
# missing console user never rolls back an otherwise good install.
cat > "$WORK/driver-scripts/postinstall" << 'EOF'
#!/bin/bash
# coreaudiod loads HAL plug-ins only at start. If the previous driver helper was still exiting,
# give it a moment and restart coreaudiod once more so the fresh helper claims com.soundzero.driver.
/usr/bin/killall coreaudiod 2>/dev/null || true
sleep 2
if ! /bin/launchctl print system 2>/dev/null | /usr/bin/grep -q '"com.soundzero.driver"'; then
    /usr/bin/killall coreaudiod 2>/dev/null || true
    sleep 2
fi
exit 0
EOF

cat > "$WORK/app-scripts/preinstall" << 'EOF'
#!/bin/bash
# Quit a running Sound Zero so its files are replaced while nothing holds them; even a hard exit
# hands the system output back within 2 s (hide-on-crash, I1).
MARKER=/private/tmp/com.soundzero.relaunch
rm -f "$MARKER"
if /usr/bin/pgrep -x SoundZero >/dev/null 2>&1; then
    /usr/bin/stat -f %Su /dev/console > "$MARKER" 2>/dev/null || true
    /usr/bin/pkill -x SoundZero || true
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        /usr/bin/pgrep -x SoundZero >/dev/null 2>&1 || break
        sleep 0.5
    done
fi
exit 0
EOF

cat > "$WORK/app-scripts/postinstall" << 'EOF'
#!/bin/bash
APP="/Applications/Sound Zero.app"
# Keep /Applications/Sound Zero.app as the sole installed bundle.
if [[ -d "/Users/Shared/SoundZero/Sound Zero.app" ]]; then
    /bin/rm -rf "/Users/Shared/SoundZero/Sound Zero.app" || true
fi
/bin/mkdir -p /usr/local/bin
/bin/ln -sfn "$APP/Contents/MacOS/szctl" /usr/local/bin/szctl
MARKER=/private/tmp/com.soundzero.relaunch
if [[ -f "$MARKER" ]]; then
    CONSOLE_USER="$(/bin/cat "$MARKER")"
    /bin/rm -f "$MARKER"
    CONSOLE_UID="$(/usr/bin/id -u "$CONSOLE_USER" 2>/dev/null || true)"
    if [[ -n "$CONSOLE_UID" && "$CONSOLE_USER" != "root" ]]; then
        /bin/launchctl asuser "$CONSOLE_UID" /usr/bin/sudo -u "$CONSOLE_USER" /usr/bin/open "$APP" || true
    fi
fi
exit 0
EOF
chmod 755 "$WORK"/app-scripts/* "$WORK"/driver-scripts/*

# Pin relocation off explicitly (pkgbuild's default has varied across macOS releases): a relocatable
# bundle makes Installer "upgrade" any copy with the same bundle id it finds elsewhere (a dev build in
# build/ or /Users/Shared) instead of writing /Applications. test_pkg.sh checks the result.
for comp in app driver; do
    pkgbuild --analyze --root "$WORK/$comp-root" "$WORK/$comp.plist" >/dev/null
    i=0
    while plutil -extract "$i" xml1 -o /dev/null "$WORK/$comp.plist" 2>/dev/null; do
        plutil -replace "$i.BundleIsRelocatable" -bool NO "$WORK/$comp.plist"
        # Reinstalling the same or an older build must still write the files (a rollback is a reinstall).
        plutil -replace "$i.BundleIsVersionChecked" -bool NO "$WORK/$comp.plist"
        i=$((i + 1))
    done
    [[ "$i" -gt 0 ]] || { echo "pkgbuild found no bundle under $WORK/$comp-root" >&2; exit 1; }
    pkgbuild --root "$WORK/$comp-root" --component-plist "$WORK/$comp.plist" \
        --scripts "$WORK/$comp-scripts" --identifier "com.soundzero.$comp.pkg" \
        --version "$VERSION" --install-location / "$WORK/$comp.pkg" >/dev/null
done

cat > "$WORK/distribution.xml" << EOF
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <title>Sound Zero $VERSION</title>
    <options customize="never" require-scripts="true" hostArchitectures="arm64"/>
    <domains enable_anywhere="false" enable_currentUserHome="false" enable_localSystem="true"/>
    <volume-check>
        <allowed-os-versions><os-version min="15.0"/></allowed-os-versions>
    </volume-check>
    <choices-outline>
        <line choice="default"/>
    </choices-outline>
    <choice id="default" title="Sound Zero">
        <pkg-ref id="com.soundzero.driver.pkg"/>
        <pkg-ref id="com.soundzero.app.pkg"/>
    </choice>
    <pkg-ref id="com.soundzero.driver.pkg" version="$VERSION" onConclusion="none">driver.pkg</pkg-ref>
    <pkg-ref id="com.soundzero.app.pkg" version="$VERSION" onConclusion="none">app.pkg</pkg-ref>
</installer-gui-script>
EOF

INSTALLER_ID="${SZ_INSTALLER_ID:-$(security find-identity -v 2>/dev/null | sed -n 's/.*"\(Developer ID Installer[^"]*\)".*/\1/p' | head -1)}"
PRODUCT_SIGN=()
[[ -n "$INSTALLER_ID" ]] && PRODUCT_SIGN=(--sign "$INSTALLER_ID" --timestamp)
productbuild --distribution "$WORK/distribution.xml" --package-path "$WORK" \
    ${PRODUCT_SIGN[@]+"${PRODUCT_SIGN[@]}"} "$OUT" >/dev/null

APP_AUTHORITY="$(codesign -dvv "$APP" 2>&1 | sed -n 's/^Authority=//p' | head -1)"
echo "Built $OUT"
echo "  app signed by:     ${APP_AUTHORITY:-ad-hoc}"
echo "  package signed by: ${INSTALLER_ID:-unsigned}"

if [[ -n "${SZ_NOTARY_PROFILE:-}" ]]; then
    if [[ "$APP_AUTHORITY" != "Developer ID Application"* || -z "$INSTALLER_ID" ]]; then
        echo "Notarization needs a Developer ID Application identity for the code and a Developer ID Installer identity for the package." >&2
        exit 1
    fi
    xcrun notarytool submit "$OUT" --keychain-profile "$SZ_NOTARY_PROFILE" --wait
    xcrun stapler staple "$OUT"
    spctl --assess --type install --verbose "$OUT"
    echo "  notarized and stapled"
else
    echo "  not notarized (set SZ_NOTARY_PROFILE to notarize; fine for installing on this Mac)"
fi
