#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$ROOT/.tools"

if [[ ! -f "$ROOT/.tools/tla2tools.jar" ]]; then
    echo "Downloading tla2tools.jar..."
    curl -fsSL -o "$ROOT/.tools/tla2tools.jar" \
        https://github.com/tlaplus/tlaplus/releases/latest/download/tla2tools.jar
fi

export PATH="$HOME/.cargo/bin:$PATH"
if ! cargo kani --version >/dev/null 2>&1; then
    echo "Installing the Kani verifier (Layer 4 proofs)..."
    cargo install --locked kani-verifier
    cargo kani setup
fi

echo "Setup complete. Run ./tools/gate.sh to verify all layers."
