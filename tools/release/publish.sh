#!/usr/bin/env bash
# Publishes the pushed main commit as the next release. See docs/RELEASING.md.
#
# Usage: ./tools/release/publish.sh [--dry-run] <patch|minor|major|X.Y.Z>
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
source tools/release/channel.sh
export RELEASES_URL SPARKLE_ACCOUNT SPARKLE_BIN
exec python3 -u tools/release/publish.py "$@"
