#!/usr/bin/env bash
# Signs `SoundZero.driver` and `sz-engine-cli` (and writes AppRequirement.txt so
# SoundZero.driver only accepts our signed binary — Invariant I8).
#
# Usage:
#   ./tools/build/sign-dev.sh [identity]
#   SZ_ALLOW_ADHOC=1 ./tools/build/sign-dev.sh   # throwaway local test without Apple Development cert
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"

"$ROOT/tools/build/build-driver.sh"
cargo build --manifest-path "$ROOT/Cargo.toml" --release -p sz-engine-cli

DRIVER="$ROOT/driver/build/SoundZero.driver"
CLI="$ROOT/target/release/sz-engine-cli"
REQ="$DRIVER/Contents/Resources/AppRequirement.txt"
ID="${1:-${SZ_SIGN_ID:-$(security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Apple Development[^"]*\)".*/\1/p' | head -1)}}"

if [[ -n "$ID" && "$ID" != "-" ]]; then
    SHA1="$(security find-certificate -c "$ID" -Z | sed -n 's/^SHA-1 hash: //p' | head -1)"
    [[ -n "$SHA1" ]] || { echo "Cannot resolve SHA-1 for '$ID'" >&2; exit 1; }
    printf '(identifier "com.soundzero.app" or identifier "com.soundzero.cli") and certificate leaf = H"%s"\n' "$SHA1" > "$REQ"
    codesign --force --sign "$ID" --identifier "com.soundzero.driver" "$DRIVER"
    codesign --force --sign "$ID" --identifier "com.soundzero.cli" "$CLI"
    echo "Signed with '$ID'. Driver requirement: $(cat "$REQ")"
elif [[ "${SZ_ALLOW_ADHOC:-0}" == "1" ]]; then
    printf 'identifier "com.soundzero.app" or identifier "com.soundzero.cli"\n' > "$REQ"
    codesign --force --sign - --identifier "com.soundzero.driver" "$DRIVER"
    codesign --force --sign - --identifier "com.soundzero.cli" "$CLI"
    echo "WARNING: Signed ad-hoc (dev test only). Driver requirement: $(cat "$REQ")"
else
    echo "No Apple Development identity found. Pass an identity, set SZ_SIGN_ID, or set SZ_ALLOW_ADHOC=1 for a local test." >&2
    exit 1
fi

codesign --verify --strict "$DRIVER"
codesign --verify --strict "$CLI"

# coreaudiod runs as `_coreaudiod`, which cannot traverse a 0750 $HOME directory to inspect
# the binary's on-disk signature. Stage a world-readable copy in /Users/Shared/SoundZero.
STAGED_DIR="/Users/Shared/SoundZero"
STAGED_CLI="$STAGED_DIR/sz-engine-cli"
mkdir -p "$STAGED_DIR"
chmod 755 "$STAGED_DIR"
# Atomic replace with a fresh inode so Apple Silicon AMFI never serves a stale vnode signature hash.
rm -f "$STAGED_CLI.tmp"
cp "$CLI" "$STAGED_CLI.tmp"
chmod 755 "$STAGED_CLI.tmp"
mv -f "$STAGED_CLI.tmp" "$STAGED_CLI"
codesign --verify --strict "$STAGED_CLI"
echo "Staged _coreaudiod-readable CLI at: $STAGED_CLI"
