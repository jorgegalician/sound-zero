#!/usr/bin/env bash
# Prints "<version> <build>": the one version of the app, the package and szctl.
# A release passes SZ_VERSION. Any other build takes the latest release tag it contains, or the
# Cargo.toml version before the first release. The build number is the commit count, so a local build
# is newer than the release it contains and older than the next one, and Sparkle compares them so.
set -euo pipefail
cd "$(dirname "$0")/../.."

VERSION="${SZ_VERSION:-}"
if [[ -z "$VERSION" ]]; then
    TAGS="$(git tag --merged HEAD --sort=-v:refname 'v[0-9]*' 2>/dev/null || true)"
    VERSION="${TAGS%%$'\n'*}"
    VERSION="${VERSION#v}"
fi
[[ -n "$VERSION" ]] || VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Expected a version like 1.2.3, got '$VERSION'" >&2; exit 1; }
echo "$VERSION $(git rev-list --count HEAD 2>/dev/null || echo 1)"
