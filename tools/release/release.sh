#!/usr/bin/env bash
# Builds one release locally: the installer package and the signed update feed that offers it.
# Never publishes, pushes or installs.
#
# Usage: ./tools/release/release.sh <version> <notes.txt> [output-dir]     (default build/releases/<version>)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
source "$ROOT/tools/release/channel.sh"
[[ $# -ge 2 && $# -le 3 && -f "$2" ]] || { echo "Usage: $0 <version> <notes.txt> [output-dir]" >&2; exit 2; }
export SZ_VERSION="$1"
NOTES="$2"
DEST="${3:-$ROOT/build/releases/$SZ_VERSION}"
[[ ! -e "$DEST" ]] || { echo "Release already exists: $DEST" >&2; exit 1; }
"$ROOT/tools/build/version.sh" >/dev/null

(cd "$ROOT/app" && swift package resolve)
if [[ "$("$SPARKLE_BIN/generate_keys" --account "$SPARKLE_ACCOUNT" -p)" != "$SPARKLE_PUBLIC_KEY" ]]; then
    echo "The Sound Zero update signing key is missing from the Keychain or does not match channel.sh." >&2
    exit 1
fi

# Ad-hoc signing would let any program attach to the driver (I8), so it never ships.
env -u SZ_ALLOW_ADHOC "$ROOT/tools/build/package.sh"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
NAME="SoundZero-$SZ_VERSION.pkg"
PKG="$ROOT/build/$NAME"
XML="$WORK/appcast.xml"
sign() { "$SPARKLE_BIN/sign_update" --account "$SPARKLE_ACCOUNT" "$@"; }

# The feed describes what is inside the package, not what this script meant to build.
pkgutil --expand-full "$PKG" "$WORK/x"
APP="$WORK/x/app.pkg/Payload/Applications/Sound Zero.app"
[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist")" == "$SZ_VERSION" ]] \
    || { echo "The package does not contain version $SZ_VERSION." >&2; exit 1; }
if codesign -dv "$APP" 2>&1 | grep -q '^Signature=adhoc'; then
    echo "The packaged app is signed ad-hoc." >&2
    exit 1
fi
# An Apple Development certificate has its owner's email address in its name, and re-signing a program can
# leave the old name in the file (D49).
if LC_ALL=C grep -raqE 'Apple Development: [^ ]+@' "$WORK/x"; then
    echo "The package contains an Apple Development signature, which shows an email address." >&2
    exit 1
fi
SIGNATURE="$(sign -p "$PKG")"
sign --verify "$PKG" "$SIGNATURE"
python3 "$ROOT/tools/release/appcast.py" "$APP/Contents/Info.plist" "$PKG" "$SIGNATURE" "$NOTES" "$XML"
sign "$XML"
sign --verify "$XML"

mkdir -p "$DEST"
mv "$PKG" "$XML" "$DEST/"
echo "Verified local release v$SZ_VERSION in $DEST"
