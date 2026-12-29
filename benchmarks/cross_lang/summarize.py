#!/usr/bin/env python3
"""Verify CSVs, oracle outputs, and summarize benchmark results."""
import collections
import csv
import itertools
import json
import statistics as stats
import sys
from pathlib import Path

JOBS = dict(sieve=256, heapsort=40, queens=28, collatz=5, matrix=320, mandel=2)
ARMS = ("arca_c", "arca_cl", "rust", "blood", "go")
ROUNDS = 50
MASK = (1 << 64) - 1


def next_seed(x):
    x = (x ^ (x >> 30)) * 0xBF58476D1CE4E5B9 & MASK
    x = (x ^ (x >> 27)) * 0x94D049BB133111EB & MASK
    return x ^ (x >> 31)


def load(d: Path):
    groups = collections.defaultdict(list)
    answers = collections.defaultdict(list)
    for row in csv.DictReader((d / "timing.csv").open()):
        groups[row["task"], int(row["round"])].append(row)
    for row in csv.DictReader((d / "answers.csv").open()):
        answers[row["task"], int(row["round"])].append((int(row["seed"]), int(row["value"])))

    assert set(answers) == set(groups) == set(itertools.product(JOBS, range(ROUNDS)))

    result = {}
    for task, n in JOBS.items():
        times = {a: [] for a in ARMS}
        pos_counts = {a: collections.Counter() for a in ARMS}
        for r in range(ROUNDS):
            key = (task, r)
            rows = groups[key]
            assert [int(x["position"]) for x in rows] == list(range(len(ARMS)))
            base = int(rows[0]["seed_state"])
            assert len(answers[key]) == n
            h = 0
            for i, (seed, value) in enumerate(answers[key], 1):
                assert seed == next_seed((base + i * 0x9E3779B97F4A7C15) & MASK)
                assert 0 < value <= MASK
                h = (((h << 7) & MASK) | (h >> 57)) ^ value
            for row in rows:
                assert int(row["seed_state"]) == base
                assert int(row["digest"]) == h
                assert int(row["n"]) == n and int(row["ns"]) > 0
                arm = row["arm"]
                times[arm].append(int(row["ns"]) / (1000.0 * n))
                pos_counts[arm][int(row["position"])] += 1
        # Verify Latin-square balance: every arm ran in every position 0..4 exactly ROUNDS/5 times.
        expected = ROUNDS // len(ARMS)
        for a in ARMS:
            for p in range(len(ARMS)):
                assert pos_counts[a][p] == expected, f"Imbalance {task} {a} pos {p}: {pos_counts[a][p]}"
        med = {a: stats.median(v) for a, v in times.items()}
        p10 = {a: stats.quantiles(v, n=10)[0] for a, v in times.items()}
        p90 = {a: stats.quantiles(v, n=10)[-1] for a, v in times.items()}
        result[task] = dict(med=med, p10=p10, p90=p90)

    # Geometric mean of (arm_median / rust_median) — <1.0 means faster than Rust, >1.0 means slower than Rust.
    # Also compute speedup = rust_median / arm_median (embly style: >1.0x means faster than Rust).
    geomean_vs_rust = {
        a: stats.geometric_mean(result[t]["med"]["rust"] / result[t]["med"][a] for t in JOBS)
        for a in ARMS
    }
    geomean_vs_blood = {
        a: stats.geometric_mean(result[t]["med"]["blood"] / result[t]["med"][a] for t in JOBS)
        for a in ARMS
    }
    sizes = json.loads((d / "sizes.json").read_text()) if (d / "sizes.json").exists() else None
    return dict(times=result, geomean_vs_rust=geomean_vs_rust, geomean_vs_blood=geomean_vs_blood, sizes=sizes)


def main():
    d = Path(sys.argv[1])
    data = load(d)
    print(f"Median microseconds per call ({ROUNDS} Latin-balanced rounds per workload; lower is faster).")
    print(f"{'workload':<10} {'arca_c':>10} {'arca_cl':>10} {'rust':>10} {'blood':>10} {'go':>10}   {'ac/rust':>8} {'acl/rust':>9} {'bl/rust':>8} {'go/rust':>8}")
    for task in JOBS:
        m = data["times"][task]["med"]
        print(
            f"{task:<10} "
            f"{m['arca_c']:10.3f} {m['arca_cl']:10.3f} {m['rust']:10.3f} {m['blood']:10.3f} {m['go']:10.3f}   "
            f"{m['rust']/m['arca_c']:7.2f}x {m['rust']/m['arca_cl']:8.2f}x {m['rust']/m['blood']:7.2f}x {m['rust']/m['go']:7.2f}x"
        )
    print("\nGeometric mean speedup vs Rust (>1.0x = faster than Rust, <1.0x = slower than Rust):")
    for a in ARMS:
        print(f"  {a:<10} {data['geomean_vs_rust'][a]:.3f}x  (vs Blood: {data['geomean_vs_blood'][a]:.3f}x)")

    if data["sizes"]:
        print("\nStandalone macOS arm64 Mach-O binary sizes in bytes (stripped via `strip`):")
        print(f"{'workload':<10} {'arca_c':>10} {'arca_cl':>10} {'rust':>10} {'blood':>10} {'go':>10}")
        for task in JOBS:
            row = [data["sizes"][a][task]["stripped"] for a in ARMS]
            print(f"{task:<10} " + " ".join(f"{x:10,}" for x in row))


if __name__ == "__main__":
    main()
