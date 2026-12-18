#!/usr/bin/env bash
#
# Samples the braidpool node's resident memory and its established stratum
# connection count at a fixed interval, writing a CSV. Run it alongside a
# load-gen run to capture server-side RAM-per-connection, the number the RAM
# scaling argument turns on.
#
# Usage:
#   ./monitor.sh <output_csv> [interval_s]
#
# Env overrides:
#   NODE_MATCH  pgrep pattern for the node   (default 'target/release/node')
#   PORT        stratum port to count        (default 3333)
#
set -euo pipefail

CSV="${1:?usage: monitor.sh <output_csv> [interval_s]}"
INTERVAL="${2:-2}"
NODE_MATCH="${NODE_MATCH:-target/release/node}"
PORT="${PORT:-3333}"

pid="$(pgrep -f "$NODE_MATCH" | head -1 || true)"
if [[ -z "$pid" ]]; then
  echo "monitor: no node process matching '$NODE_MATCH'" >&2
  exit 1
fi

echo "ts_epoch_s,rss_kb,established" >"$CSV"
trap 'exit 0' INT TERM
while kill -0 "$pid" 2>/dev/null; do
  rss="$(awk '/VmRSS/{print $2}' "/proc/$pid/status" 2>/dev/null || echo 0)"
  # Each loopback connection shows twice (both ends); divide by 2 for a LAN run
  # it would be one line per connection — report the raw match count.
  est="$(ss -tn 2>/dev/null | grep -c ":$PORT" || true)"
  echo "$(date +%s),${rss:-0},${est:-0}" >>"$CSV"
  sleep "$INTERVAL"
done
