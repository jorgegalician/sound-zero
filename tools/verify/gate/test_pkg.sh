#!/usr/bin/env bash
# Layer 3/6: builds the installer (ad-hoc code, unsigned package) and checks what it would install,
# without installing it: component order, install paths, relocation off, root:wheel ownership,
# signatures, the driver being the app's embedded copy (I8 requirement intact), script syntax, and
# the uninstaller's dry run against a scratch home.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }

SZ_ALLOW_ADHOC=1 "$ROOT/tools/build/package.sh" - >"$WORK/package.log" 2>&1 || { cat "$WORK/package.log"; fail "package.sh"; }
VERSION_AND_BUILD="$("$ROOT/tools/build/version.sh")"
read -r VERSION BUILD_NUMBER <<<"$VERSION_AND_BUILD"
PKG="$ROOT/build/SoundZero-$VERSION.pkg"
[[ -f "$PKG" ]] || fail "missing $PKG"

X="$WORK/x"
pkgutil --expand-full "$PKG" "$X"

# Distribution: driver before app (coreaudiod must restart before the app relaunches), macOS 15+, arm64.
DIST="$X/Distribution"
order="$(sed -n 's/.*<pkg-ref id="\(com\.soundzero\.[a-z]*\.pkg\)"\/>.*/\1/p' "$DIST" | tr '\n' ' ')"
[[ "$order" == "com.soundzero.driver.pkg com.soundzero.app.pkg " ]] || fail "component order: '$order'"
grep -q '<os-version min="15.0"/>' "$DIST" || fail "minimum macOS"
grep -q 'hostArchitectures="arm64"' "$DIST" || fail "host architecture"

for comp in app driver; do
    info="$X/$comp.pkg/PackageInfo"
    grep -q "identifier=\"com.soundzero.$comp.pkg\"" "$info" || fail "$comp identifier"
    grep -q "version=\"$VERSION\"" "$info" || fail "$comp version"
    grep -q 'install-location="/"' "$info" || fail "$comp install location"
    ! grep -q '<relocate>' "$info" || fail "$comp is relocatable"
    grep -q '<bundle-version/>' "$info" || fail "$comp skips files when the installed build is newer"
    owners="$(lsbom -p ug "$X/$comp.pkg/Bom" 2>/dev/null | tr '\t' / | sort -u | tr '\n' ' ')"
    [[ "$owners" == "0/0 " ]] || fail "$comp payload ownership: '$owners'"
    for s in "$X/$comp.pkg/Scripts/"*; do
        [[ -x "$s" ]] || fail "$s not executable"
        bash -n "$s" || fail "$s syntax"
    done
done
[[ -x "$X/driver.pkg/Scripts/postinstall" ]] || fail "driver postinstall"
grep -q 'killall coreaudiod' "$X/driver.pkg/Scripts/postinstall" || fail "driver postinstall restarts coreaudiod"
[[ -x "$X/app.pkg/Scripts/preinstall" && -x "$X/app.pkg/Scripts/postinstall" ]] || fail "app scripts"

APP="$X/app.pkg/Payload/Applications/Sound Zero.app"
DRV="$X/driver.pkg/Payload/Library/Audio/Plug-Ins/HAL/SoundZero.driver"
[[ -d "$APP" ]] || fail "app payload path"
[[ -d "$DRV" ]] || fail "driver payload path"
codesign --verify --strict --deep "$APP" || fail "app signature"
codesign --verify --strict "$DRV" || fail "driver signature"
diff -r "$APP/Contents/Resources/SoundZero.driver" "$DRV" >/dev/null || fail "driver differs from the app's embedded copy"
[[ -s "$DRV/Contents/Resources/AppRequirement.txt" ]] || fail "driver AppRequirement.txt (I8)"
plist() { /usr/libexec/PlistBuddy -c "Print :$1" "$APP/Contents/Info.plist"; }
[[ "$(plist CFBundleShortVersionString) $(plist CFBundleVersion)" == "$VERSION $BUILD_NUMBER" ]] || fail "app version"
# An update runs as root, so the app must refuse a feed or package that our key did not sign (D48).
source "$ROOT/tools/release/channel.sh"
[[ "$(plist SUFeedURL)" == "$FEED_URL" && "$FEED_URL" == https://* ]] || fail "update feed address"
[[ "$(plist SUPublicEDKey)" == "$SPARKLE_PUBLIC_KEY" ]] || fail "update signing key"
for key in SUVerifyUpdateBeforeExtraction SURequireSignedFeed SURequireFeedBundleIdentifier; do
    [[ "$(plist "$key")" == "true" ]] || fail "$key"
done
[[ "$(plist SUAllowsAutomaticUpdates)" == "false" ]] || fail "updates install without asking"
[[ -x "$APP/Contents/Frameworks/Sparkle.framework/Versions/B/Autoupdate" ]] || fail "bundled Sparkle"
otool -l "$APP/Contents/MacOS/SoundZero" | grep -q '@executable_path/../Frameworks' || fail "Sparkle search path"
[[ -x "$APP/Contents/Resources/uninstall.sh" ]] || fail "bundled uninstall.sh"
[[ -x "$APP/Contents/MacOS/szctl" ]] || fail "bundled szctl"

# Uninstaller: the dry run names every path it owns and nothing it does not, and refuses bad homes.
HOME_DIR="$WORK/home"
mkdir -p "$HOME_DIR/Library/Application Support/SoundZero"
out="$("$ROOT/tools/install/uninstall.sh" --dry-run --user-home "$HOME_DIR")"
for p in "/Applications/Sound Zero.app" "/Library/Audio/Plug-Ins/HAL/SoundZero.driver" \
    "/Users/Shared/SoundZero" "/usr/local/bin/szctl" "$HOME_DIR/.local/bin/szctl" \
    "receipt com.soundzero.app.pkg" "receipt com.soundzero.driver.pkg"; do
    grep -qF "$p" <<<"$out" || grep -qF "forget:  ${p#receipt }" <<<"$out" || fail "uninstall dry run misses $p"
done
grep -qF "kept:    $HOME_DIR/Library/Application Support/SoundZero" <<<"$out" || fail "uninstall keeps settings by default"
out="$("$ROOT/tools/install/uninstall.sh" --dry-run --purge --user-home "$HOME_DIR")"
grep -qF "remove:  $HOME_DIR/Library/Application Support/SoundZero" <<<"$out" || fail "--purge removes settings"
grep -qF "$HOME_DIR/Library/Caches/com.soundzero.app" <<<"$out" || fail "--purge removes downloaded updates"
[[ -d "$HOME_DIR/Library/Application Support/SoundZero" ]] || fail "dry run deleted something"
! "$ROOT/tools/install/uninstall.sh" --dry-run --user-home / >/dev/null 2>&1 || fail "uninstall accepted / as home"
! "$ROOT/tools/install/uninstall.sh" --dry-run --user-home relative >/dev/null 2>&1 || fail "uninstall accepted a relative home"
if [[ "$(id -u)" != "0" ]]; then
    ! "$ROOT/tools/install/uninstall.sh" --user-home "$HOME_DIR" >/dev/null 2>&1 || fail "uninstall ran without root"
fi

echo "Installer package OK: $PKG"
