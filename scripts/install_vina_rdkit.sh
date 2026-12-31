#!/usr/bin/env bash
# Optional, 100% transparent installer for local AutoDock Vina + RDKit scientific certification.
# Inspect every line before running. Not required to run a CuraHash full node, pool, or wallet.
set -euo pipefail

VENV_DIR="${1:-.venv_vina}"
echo "Creating local Python venv in: $VENV_DIR"
python3 -m venv "$VENV_DIR"
"$VENV_DIR/bin/pip" install --upgrade pip
"$VENV_DIR/bin/pip" install rdkit vina meeko scipy numpy
echo "Done. You can now run cura-node with --enable-local-vina (uses plain-text scripts/vina_certifier.py)."
