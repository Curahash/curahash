#!/usr/bin/env bash
# HiveOS Custom Miner Stats Reporter — CuraHash (CURA) MolHash-V2
# Sourced by HiveOS agent: sets `khs` (total kH/s) and `stats` (JSON)

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
_preset_log="${CUSTOM_LOG_BASENAME:-}"
source "${SCRIPT_DIR}/h-manifest.conf"
[[ -n "$_preset_log" ]] && CUSTOM_LOG_BASENAME="$_preset_log"

LOG_FILE="${CUSTOM_LOG_BASENAME}.log"
khs=0
stats=""

if [[ ! -f "$LOG_FILE" ]]; then
  stats=$(jq -n --arg ver "$CUSTOM_VERSION" '{hs:[], hs_units:"khs", temp:[], fan:[], uptime:0, ver:$ver, ar:[0,0], algo:"molhash-v2"}')
  return 0 2>/dev/null || exit 0
fi

tail_log="$(tail -n 200 "$LOG_FILE" 2>/dev/null)"
last_screen="$(echo "$tail_log" | grep -F '[screening]' | tail -n 1)"

hs_json="[]"
if [[ "$last_screen" == *"total="* ]]; then
  total_m="$(echo "$last_screen" | sed -n 's/.*total=\([0-9.]*\)M.*/\1/p')"
  if [[ -n "$total_m" ]]; then
    khs="$(awk -v m="$total_m" 'BEGIN { printf "%.2f", m * 1000.0 }')"
  fi
  per_gpu="$(echo "$last_screen" | grep -oE 'GPU#[0-9]+=[0-9.]+M/s' | awk -F'[=M]' '{ printf "%.2f\n", $2 * 1000.0 }')"
  if [[ -n "$per_gpu" ]]; then
    hs_json="$(echo "$per_gpu" | jq -s '.')"
  fi
elif [[ "$last_screen" == *"ligands/s"* ]]; then
  raw_lps="$(echo "$last_screen" | sed -n 's/.*| *\([0-9.]*\) ligands\/s.*/\1/p')"
  if [[ -n "$raw_lps" ]]; then
    khs="$(awk -v r="$raw_lps" 'BEGIN { printf "%.2f", r / 1000.0 }')"
    hs_json="[$khs]"
  fi
fi

accepted="$(echo "$tail_log" | grep -oE 'shares=[0-9]+' | tail -n 1 | cut -d= -f2)"
[[ -z "$accepted" ]] && accepted=0
rejected="$(grep -cE 'submitshare error|share rejected|submitblock error|block rejected' "$LOG_FILE" 2>/dev/null)" || rejected=0
[[ -z "$rejected" ]] && rejected=0

pid="$(pgrep -x cura-miner | head -n 1)"
if [[ -n "$pid" ]]; then
  uptime="$(ps -o etimes= -p "$pid" 2>/dev/null | tr -d ' ')"
fi
[[ -z "$uptime" ]] && uptime=0

temp_json="[]"
fan_json="[]"
bus_json="[]"
if [[ -n "$gpu_stats" && -f "$gpu_stats" ]]; then
  temp_json="$(jq -c '.temp // [] | map(tonumber? // 0)' "$gpu_stats" 2>/dev/null || echo '[]')"
  fan_json="$(jq -c '.fan // [] | map(tonumber? // 0)' "$gpu_stats" 2>/dev/null || echo '[]')"
  bus_json="$(jq -c '.busids // [] | map(split(":")[0] | tonumber? // 0)' "$gpu_stats" 2>/dev/null || echo '[]')"
elif command -v nvidia-smi >/dev/null 2>&1; then
  temp_json="$(nvidia-smi --query-gpu=temperature.gpu --format=csv,noheader,nounits 2>/dev/null | jq -s 'map(tonumber? // 0)')"
  fan_json="$(nvidia-smi --query-gpu=fan.speed --format=csv,noheader,nounits 2>/dev/null | jq -s 'map(tonumber? // 0)')"
  bus_json="$(nvidia-smi --query-gpu=pci.bus --format=csv,noheader 2>/dev/null | while read -r h; do printf "%d\n" "$h" 2>/dev/null || echo 0; done | jq -s '.')"
fi

[[ -z "$hs_json" ]] && hs_json="[]"
[[ -z "$temp_json" ]] && temp_json="[]"
[[ -z "$fan_json" ]] && fan_json="[]"
[[ -z "$bus_json" ]] && bus_json="[]"
stats="$(jq -n \
  --argjson hs "$hs_json" \
  --argjson temp "$temp_json" \
  --argjson fan "$fan_json" \
  --argjson bus "$bus_json" \
  --argjson uptime "$uptime" \
  --argjson acc "$accepted" \
  --argjson rej "$rejected" \
  --arg ver "$CUSTOM_VERSION" \
  '{
    hs: $hs,
    hs_units: "khs",
    temp: $temp,
    fan: $fan,
    uptime: $uptime,
    ver: $ver,
    ar: [$acc, $rej],
    algo: "molhash-v2",
    bus_numbers: $bus
  }')"

[[ -z "$khs" ]] && khs=0
