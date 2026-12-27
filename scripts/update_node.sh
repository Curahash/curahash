#!/usr/bin/env bash
# CuraHash safe node updater: pulls latest verified main from GitHub, builds & tests before restarting.
set -euo pipefail
cd "$(dirname "$0")/.."
LOCAL=$(git rev-parse HEAD)
git fetch origin main --quiet
REMOTE=$(git rev-parse origin/main)
if [ "$LOCAL" = "$REMOTE" ]; then
  echo "[curahash] Already up to date ($LOCAL)"
  exit 0
fi
echo "[curahash] Updating $LOCAL -> $REMOTE"
git pull --ff-only origin main
cargo test --workspace
cargo build --release --workspace
echo "[curahash] Build succeeded. Restart your cura-node service when ready (e.g. sudo systemctl restart curahash-node-a)."
