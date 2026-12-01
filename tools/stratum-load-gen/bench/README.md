# Stratum fan-out scaling measurement

This harness measures how a single braidpool node's `mining.notify` fan-out scales
with the number of connected miners, and whether serializing the notify payload once
per broadcast (instead of once per miner) changes that scaling.

## The question

When a new job is produced, the node sends an identical `mining.notify` to every
connected miner. Two costs grow with the miner count N: encoding the message, and
writing it to each socket. This harness answers:

1. Does per-miner serialization measurably hurt as N grows (i.e. is the serialize-once
   change worth keeping)?
2. At what N does a single node's fan-out degrade enough that an upstream fan-out tier
   (e.g. an SV2 translator aggregating a farm) becomes necessary?

It does **not** decide whether to add multicast — multicast belongs to the aggregation
tier, which this harness does not exercise.

## Architecture

Three processes, all local:

```
bitcoin-node (regtest, IPC socket) ──IPC──► braidpool node ──stratum/TCP──► load generator
      block templates                     mining.notify fan-out            N simulated miners
```

Regtest is used because it needs no sync and the mempool content is irrelevant here —
the measurement is about fan-out, not block assembly. The empty-mempool template is a
valid, representative notify payload.

## Setup

### 1. Regtest bitcoin-node with an IPC socket

```sh
mkdir -p /tmp/braidpool-regtest
printf 'regtest=1\nserver=1\nfallbackfee=0.0001\n[regtest]\nrpcport=18443\n' \
  > /tmp/braidpool-regtest/bitcoin.conf
bitcoin-node -datadir=/tmp/braidpool-regtest \
  -ipcbind=unix:/tmp/bitcoin-regtest.sock -printtoconsole
```

Generate a mature tip so templates build on a real chain:

```sh
CLI="bitcoin-cli -datadir=/tmp/braidpool-regtest -regtest -rpcport=18443"
$CLI -named createwallet wallet_name=lg load_on_startup=true
$CLI generatetoaddress 101 "$($CLI getnewaddress)"
```

### 2. braidpool node (release build — required)

A debug server has latency unrepresentative of production and will skew every number.
Build with `--release`:

```sh
cd node && cargo build --release
./target/release/node \
  --network regtest \
  --ipc-socket /tmp/bitcoin-regtest.sock \
  --stratum-port 3333 \
  --max-downstream-connections 20000 \
  --datadir /tmp/braidpool-bp-data
```

`--max-downstream-connections` must exceed the largest N in the sweep (the default is
10000, which would cap a 10k run).

### 3. Load generator

```sh
cargo build -p stratum-load-gen --release
```

## Running a sweep

Run `run-sweep.sh` once per server build, against the running node:

```sh
# build 1: per-miner serialize (dev)
./bench/run-sweep.sh dev ./bench-results
# ... rebuild the node on the serialize-once branch, restart it ...
# build 2: serialize-once
./bench/run-sweep.sh serialize-once ./bench-results

./bench/summarize.py ./bench-results
```

The sweep defaults to N = 100, 500, 1000, 2000, 5000, 10000; override with the `MINERS`
env var. Each run writes a raw-event CSV and a latency summary.

## Metrics and how to read them

Each simulated miner records (microseconds):

| Event | Meaning |
|-------|---------|
| `connect_latency` | TCP connect time |
| `subscribe_latency` | subscribe → response |
| `job_interval` | gap between consecutive `mining.notify` at a miner |
| `submit_rtt` | share submit round trip |

`summarize.py` prints p50/p99/max per event per N per build.

**Read the comparison, not any single absolute.** The method is a matched-N A/B between
two server builds (per-miner serialize vs serialize-once); everything except the
serialization is held constant, so a divergence between builds at the same N is the
signal. Interpreting each metric:

- `job_interval` **p50 tracks the block cadence** (the ticker interval), not fan-out cost
  — every miner gets roughly one job per block regardless. What matters is its **tail**
  (`max`, and the p99−p50 spread): a slow fan-out delays the miners served late in the
  loop, widening the tail. So compare `job_interval` **max/p99**, not p50.
- `submit_rtt` **p99** and `connect_latency` / `subscribe_latency` climb when the server
  is CPU-bound on the broadcast loop (the notifier task is blocked serializing N copies
  before it can do anything else). These are the practical fan-out-pressure signals.
- `connect_failures` appearing at a given N is the hard ceiling.

**Serialize-once effect:** at each N, if the serialize-once build shows a lower
`submit_rtt` p99 / handshake latency / `job_interval` tail than `dev`, and the gap widens
with N, the change helps at that scale.

**N\* (when an aggregation tier is needed):** the N where, even on the better build, those
signals degrade sharply or `connect_failures` appear.

**Metric gap (honest note):** the cleanest fan-out metric — time from block-mined to
`mining.notify` received, per miner, which directly measures delivery skew across the
fan-out loop — is **not** captured by the current load generator (it records inter-job
gaps, not block-to-notify latency). Adding it is the highest-value load-gen enhancement
for this question; until then, the signals above are indirect but sufficient for the A/B.

## Results (reference run, single co-located 8 GB host)

Single async (Tokio) braidpool node on regtest, load generator on the same host.

**Memory per connection ≈ 7 kB.** 0 → 1,000 held connections moved server RSS from ~49 MB
to ~56 MB. Extrapolated: **~300 MB at 40k connections** (≤~1.5 GB pessimistically including
retained allocations) — not hundreds of GB. The hundreds-of-GB figure fits
thread-per-connection pools; an async runtime is far leaner.

**Fan-out latency degrades at a few thousand miners.** `submit_rtt` p99 climbs roughly
linearly and crosses the ~100 ms stale-job threshold around **3,000 miners on a single
node** (single-build sweep: 24 ms @500 → 44 ms @1k → 69 ms @2k → 101 ms @3k). So a single
fan-out point has a real ceiling at a few thousand miners — which is the scale at which an
aggregation tier (an SV2 translator per region) distributes the load.

**Serialize-once A/B: inconclusive on this hardware.** The serialize-once change is a
server-CPU saving (N encodings → 1, on the order of milliseconds of notifier-task time).
On a co-located 8 GB host the latency noise (hundreds of ms to seconds under memory
pressure) swamps that signal, and run-ordering confounds the comparison. Quantifying the
delta needs server-side CPU profiling (a flamegraph of the broadcast loop) or a `criterion`
microbenchmark of the fan-out, on a dedicated host — not client-side latency here.

## Caveats (read before trusting the numbers)

- **Client latency is a proxy for server cost.** The harness measures what miners
  perceive, not server CPU directly. For an attributable server-side number, run a
  flamegraph/`perf` on the node during a run alongside this.
- **Co-location confounds.** Running the load generator and the node on the same host
  makes them contend for CPU, which inflates latencies and understates the true ceiling.
  For a clean ceiling, run the generator on a separate machine from the node.
- **File-descriptor limits.** A 10k-miner run needs ~10k+ sockets per side; the sweep
  raises the soft limit to 65536, which may require privileges.
- **Regtest, empty mempool.** Representative for fan-out, not for block-assembly cost;
  the notify payload is a coinbase-only template.
- **No proof-of-work is done.** Simulated miners submit fixed fake shares at
  `--submit-rate`; this exercises the submit path's plumbing, not share validation.
