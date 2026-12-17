#!/usr/bin/env python3
"""Seeds of a differential test run in parallel.

The test binary is the one tools/rust_difftest.sh builds
($BUILD_DIR/difftest/<module>/run, built by a run with 0 rounds); each seed
runs as its own process (a GTK test: its two sides, its own X servers), at
most --jobs at once. Prints one line per seed; exits 1 when a seed found a
difference or failed. The log of each seed is kept in --logs.

usage: tools/rust_seeds.py [--jobs N] [--logs DIR] <run binary> <rounds> <seed> [seed...]
       tools/rust_seeds.py ... <run binary> <rounds> 1-9     (seeds 1 to 9)
"""
import argparse
import concurrent.futures
import os
import subprocess
import sys
import time


def seeds_of(args):
    out = []
    for a in args:
        lo, _, hi = a.partition("-")
        out += list(range(int(lo), int(hi or lo) + 1))
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--jobs", type=int, default=9)
    ap.add_argument("--logs", default=None, help="where each seed's log goes (default: next to the binary)")
    ap.add_argument("--timeout", type=int, default=3600)
    ap.add_argument("run")
    ap.add_argument("rounds")
    ap.add_argument("seeds", nargs="+")
    a = ap.parse_args()
    logs = a.logs or os.path.dirname(os.path.abspath(a.run))
    os.makedirs(logs, exist_ok=True)

    def one(seed):
        t0 = time.time()
        log = os.path.join(logs, f"seed{seed}.txt")
        with open(log, "w") as f:
            try:
                r = subprocess.run([os.path.abspath(a.run), a.rounds, str(seed)], stdout=f,
                                   stderr=subprocess.STDOUT, timeout=a.timeout)
                rc = r.returncode
            except subprocess.TimeoutExpired:
                rc = "timeout"
        text = open(log, errors="replace").read().splitlines()
        last = ([line for line in text if "rounds," in line] or ["no result"])[-1][:150]
        reruns = sum("differences with both sides at once" in line for line in text)
        note = " (a difference with both sides at once, gone one after the other)" if reruns and rc == 0 else ""
        return seed, rc, f"seed {seed}: {last}{note} {time.time() - t0:.0f}s"

    bad = False
    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        for seed, rc, line in pool.map(one, seeds_of(a.seeds)):
            print(line, flush=True)
            bad |= rc != 0
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
