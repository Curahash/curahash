#!/usr/bin/env bash
# HiveOS Custom Miner Config Generator — CuraHash (CURA)

[[ -z $CUSTOM_TEMPLATE ]] && echo -e "${YELLOW}CUSTOM_TEMPLATE is empty${NOCOLOR}" && return 1
[[ -z $CUSTOM_CONFIG_FILENAME ]] && echo -e "${RED}No CUSTOM_CONFIG_FILENAME is set${NOCOLOR}" && return 1

# Parse ADDRESS or ADDRESS.WORKER from HiveOS %WAL%.%WORKER_NAME% template
local_tpl="${CUSTOM_TEMPLATE// /}"
if [[ "$local_tpl" == *.* ]]; then
  CURA_ADDRESS="${local_tpl%%.*}"
  CURA_WORKER="${local_tpl#*.}"
else
  CURA_ADDRESS="$local_tpl"
  CURA_WORKER="${WORKER_NAME:-$(hostname)}"
fi
[[ -z "$CURA_WORKER" ]] && CURA_WORKER="$(hostname)"

# Default to official CuraHash pool if Pool URL is blank
CURA_NODE="${CUSTOM_URL:-https://curahash.be}"
CURA_NODE="${CURA_NODE%/}"
if [[ "$CURA_NODE" != http://* && "$CURA_NODE" != https://* ]]; then
  CURA_NODE="http://${CURA_NODE}"
fi

# Extra user arguments (e.g. --solo, --devices 0,1, --batch-size 131072, --backend opencl)
CURA_EXTRA=""
if [[ -n "$CUSTOM_USER_CONFIG" ]]; then
  CURA_EXTRA="$(echo "$CUSTOM_USER_CONFIG" | tr '\r\n' '  ' | xargs)"
fi

cat > "$CUSTOM_CONFIG_FILENAME" <<CONFEOF
CURA_NODE='${CURA_NODE}'
CURA_ADDRESS='${CURA_ADDRESS}'
CURA_WORKER='${CURA_WORKER}'
CURA_EXTRA='${CURA_EXTRA}'
CONFEOF
