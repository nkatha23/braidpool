#!/usr/bin/env python3
"""Aggregate stratum load-gen sweep CSVs into a per-count latency table.

Reads ``bench-<label>-<N>.csv`` files (columns:
``ts_epoch_ms,miner_id,event,value_us``) produced by ``run-sweep.sh`` and prints
p50/p99/max per event per miner count, for one or more build labels, so the
notify fan-out scaling can be compared across builds.

Usage:
    ./summarize.py [output_dir] [label ...]

With no labels, every build found in the directory is included.
"""
import glob
import os
import re
import sys
from collections import defaultdict

FILENAME = re.compile(r"bench-(.+)-(\d+)\.csv$")
# Order events from connection setup through steady-state job delivery.
EVENT_ORDER = ["connect_latency", "subscribe_latency", "job_interval", "submit_rtt"]


def percentile(sorted_vals, q):
    if not sorted_vals:
        return 0
    idx = min(len(sorted_vals) - 1, int(q * len(sorted_vals)))
    return sorted_vals[idx]


def load(path):
    """event -> sorted list of value_us."""
    by_event = defaultdict(list)
    with open(path) as f:
        next(f, None)  # header
        for line in f:
            parts = line.rstrip("\n").split(",")
            if len(parts) != 4:
                continue
            _, _, event, value = parts
            try:
                by_event[event].append(int(value))
            except ValueError:
                continue
    for vals in by_event.values():
        vals.sort()
    return by_event


def main():
    out_dir = sys.argv[1] if len(sys.argv) > 1 else "./bench-results"
    wanted = set(sys.argv[2:]) or None

    rows = []  # (event, N, label, p50, p99, max, count)
    for path in glob.glob(os.path.join(out_dir, "bench-*.csv")):
        m = FILENAME.search(os.path.basename(path))
        if not m:
            continue
        label, n = m.group(1), int(m.group(2))
        if wanted and label not in wanted:
            continue
        for event, vals in load(path).items():
            rows.append(
                (event, n, label, percentile(vals, 0.5), percentile(vals, 0.99),
                 vals[-1] if vals else 0, len(vals))
            )

    def event_key(e):
        return (EVENT_ORDER.index(e), e) if e in EVENT_ORDER else (len(EVENT_ORDER), e)

    rows.sort(key=lambda r: (event_key(r[0]), r[1], r[2]))

    header = f"{'event':18} {'build':18} {'N':>6} {'p50_us':>10} {'p99_us':>10} {'max_us':>10} {'samples':>8}"
    print(header)
    print("-" * len(header))
    for event, n, label, p50, p99, mx, cnt in rows:
        print(f"{event:18} {label:18} {n:>6} {p50:>10} {p99:>10} {mx:>10} {cnt:>8}")


if __name__ == "__main__":
    main()
