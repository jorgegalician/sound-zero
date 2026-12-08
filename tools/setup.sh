#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$ROOT/.tools"

if [[ ! -f "$ROOT/.tools/tla2tools.jar" ]]; then
    echo "Downloading tla2tools.jar..."
    curl -fsSL -o "$ROOT/.tools/tla2tools.jar" \
        https://github.com/tlaplus/tlaplus/releases/latest/download/tla2tools.jar
fi

echo "Setup complete. Run ./tools/gate.sh to verify all layers."
