#!/usr/bin/env bash
#
# Regtest block ticker.
#
# Generates one regtest block every INTERVAL seconds. Each new block makes the
# braidpool node produce a fresh template and broadcast `mining.notify` to every
# connected miner, which is the fan-out path the sweep measures. Run this
# alongside a load-gen run; without it, miners receive only the initial job and
# `job_interval` is never sampled.
#
# Usage:
#   ./gen-blocks.sh            # block every 3s until killed
#   INTERVAL=5 ./gen-blocks.sh
#
# Env overrides:
#   INTERVAL   seconds between blocks        (default 3)
#   DATADIR    bitcoin regtest datadir       (default /tmp/braidpool-regtest)
#   RPCPORT    regtest rpc port              (default 18443)
#   CLI        bitcoin-cli path              (default ~/bitcoin/build/bin/bitcoin-cli)
#
set -euo pipefail

INTERVAL="${INTERVAL:-3}"
DATADIR="${DATADIR:-/tmp/braidpool-regtest}"
RPCPORT="${RPCPORT:-18443}"
CLI="${CLI:-$HOME/bitcoin/build/bin/bitcoin-cli} -datadir=$DATADIR -regtest -rpcport=$RPCPORT"

ADDR="$($CLI getnewaddress)"
echo "block ticker: one block every ${INTERVAL}s to $ADDR (ctrl-c to stop)"
trap 'echo "block ticker stopped"; exit 0' INT TERM
while true; do
  $CLI generatetoaddress 1 "$ADDR" >/dev/null
  sleep "$INTERVAL"
done
