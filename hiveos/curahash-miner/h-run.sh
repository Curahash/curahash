#!/usr/bin/env bash
# HiveOS Custom Miner Runner — CuraHash (CURA) MolHash-V2
set -o pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "${SCRIPT_DIR}/h-manifest.conf"

[[ -z $CUSTOM_LOG_BASENAME ]] && echo "No CUSTOM_LOG_BASENAME is set" && exit 1
[[ -z $CUSTOM_CONFIG_FILENAME ]] && echo "No CUSTOM_CONFIG_FILENAME is set" && exit 1
[[ ! -f $CUSTOM_CONFIG_FILENAME ]] && echo "Config file ${CUSTOM_CONFIG_FILENAME} not found" && exit 1

source "$CUSTOM_CONFIG_FILENAME"

mkdir -p "$(dirname "$CUSTOM_LOG_BASENAME")"
LOG_FILE="${CUSTOM_LOG_BASENAME}.log"

export CUDA_DEVICE_ORDER=PCI_BUS_ID
export GPU_FORCE_64BIT_PTR=1
export GPU_MAX_HEAP_SIZE=100
export GPU_USE_SYNC_OBJECTS=1
export GPU_MAX_ALLOC_PERCENT=100

echo "[curahash-hiveos] Starting cura-miner -> node=${CURA_NODE} address=${CURA_ADDRESS} worker=${CURA_WORKER} extra=${CURA_EXTRA}" | tee -a "$LOG_FILE"

# shellcheck disable=SC2086
exec stdbuf -oL "${SCRIPT_DIR}/cura-miner" \
  --node "$CURA_NODE" \
  --address "$CURA_ADDRESS" \
  --worker "$CURA_WORKER" \
  $CURA_EXTRA 2>&1 | tee --append "$LOG_FILE"
