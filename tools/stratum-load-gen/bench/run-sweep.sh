#!/usr/bin/env bash
#
# Stratum fan-out scaling sweep.
#
# Runs the load generator against a live braidpool node at increasing miner
# counts, capturing one raw-event CSV and one latency summary per count. Run it
# once per server build (e.g. the per-miner-serialize build and the
# serialize-once build) to compare how the notify fan-out scales.
#
# The braidpool node must already be running and serving stratum on $TARGET.
# This script only drives the client side.
#
# Usage:
#   ./run-sweep.sh <build_label> [output_dir]
#
# Env overrides:
#   TARGET   stratum endpoint          (default 127.0.0.1:3333)
#   DURATION per-run seconds           (default 60)
#   RAMP     ramp-up seconds           (default 15)
#   RATE     submit probability/job    (default 0.05)
#   MINERS   space-separated counts    (default "100 500 1000 2000 5000 10000")
#   LG       load-gen binary path      (default release build in this worktree)
#
set -euo pipefail

LABEL="${1:?usage: run-sweep.sh <build_label> [output_dir]}"
OUT="${2:-./bench-results}"
TARGET="${TARGET:-127.0.0.1:3333}"
DURATION="${DURATION:-60}"
RAMP="${RAMP:-15}"
RATE="${RATE:-0.05}"
read -r -a MINERS <<<"${MINERS:-100 500 1000 2000 5000 10000}"
LG="${LG:-$(cd "$(dirname "$0")/../../.." && pwd)/target/release/stratum-load-gen}"

if [[ ! -x "$LG" ]]; then
  echo "load-gen binary not found at $LG — build it first:" >&2
  echo "  cargo build -p stratum-load-gen --release" >&2
  exit 1
fi

# Each simulated miner holds a socket; a 10k run needs a high fd limit.
ulimit -n 65536 2>/dev/null || echo "warn: could not raise fd limit (try: sudo)" >&2
mkdir -p "$OUT"

echo "sweep: build=$LABEL target=$TARGET duration=${DURATION}s ramp=${RAMP}s rate=$RATE"
echo "counts: ${MINERS[*]}"
echo "output: $OUT"
echo

HERE="$(cd "$(dirname "$0")" && pwd)"

for N in "${MINERS[@]}"; do
  echo "=== N=$N ==="
  csv="$OUT/bench-$LABEL-$N.csv"
  log="$OUT/summary-$LABEL-$N.log"
  # Drive repeated notify broadcasts: each new regtest block triggers a fresh
  # template and a SendToAll fan-out. Without this, miners get only the initial
  # job and job_interval is never sampled.
  INTERVAL="${BLOCK_INTERVAL:-3}" "$HERE/gen-blocks.sh" &
  ticker=$!
  # Sample server RAM + connection count so RAM-per-connection can be derived.
  "$HERE/monitor.sh" "$OUT/resource-$LABEL-$N.csv" 2 &
  monitor=$!
  # The load-gen prints its p50/p95/p99/max summary on exit; capture it too.
  "$LG" --target "$TARGET" --miners "$N" --submit-rate "$RATE" \
        --duration "$DURATION" --ramp-up "$RAMP" --output "$csv" 2>&1 | tee "$log"
  kill "$ticker" "$monitor" 2>/dev/null || true
  echo "  -> $csv"
  sleep 5   # let the server drain connections between runs
done

echo
echo "sweep complete. raw CSVs and summaries in $OUT"
echo "next: aggregate with ./summarize.py "$OUT""
