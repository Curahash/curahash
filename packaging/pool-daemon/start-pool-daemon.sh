#!/usr/bin/env bash
set -euo pipefail

# CuraHash Pure Pool Daemon Launcher (--no-pool)
# For independent mining pools (2Miners, HeroMiners, MiningCore, private pools) & exchanges.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DATADIR="${CURA_DATADIR:-$HOME/.curahash-pool-daemon}"
P2P_PORT="${CURA_P2P_PORT:-8350}"
RPC_LISTEN="${CURA_RPC_LISTEN:-127.0.0.1}"
RPC_PORT="${CURA_RPC_PORT:-8352}"
SEED_PEER="${CURA_SEED_PEER:-94.104.195.130:8350}"

mkdir -p "$DATADIR"

echo "Starting CuraHash Pool Daemon (--no-pool)..."
echo "  Datadir : $DATADIR"
echo "  P2P     : 0.0.0.0:$P2P_PORT (seed: $SEED_PEER)"
echo "  RPC     : http://$RPC_LISTEN:$RPC_PORT/rpc"

exec "$SCRIPT_DIR/cura-node" \
  --no-pool \
  --datadir "$DATADIR" \
  --listen 0.0.0.0 --port "$P2P_PORT" \
  --connect "$SEED_PEER" \
  --rpc-listen "$RPC_LISTEN" --rpc-port "$RPC_PORT" \
  "$@"
