#!/usr/bin/env python3
"""Arca vs Blood Head-to-Head Benchmark Runner (TUI, Desktop UI, REST API).

Measures:
- Build time (ms)
- Binary size (KB)
- Peak Memory RSS (KB) & Peak Memory Footprint (KB) via `/usr/bin/time -l`
- Runtime latency (ms) & Throughput (FPS / req/s)
"""

import re
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent
REPO = ROOT.parent.parent
ARCA = REPO / "target" / "release" / "arca-cli"
BLOOD = Path.home() / ".blood" / "bin" / "blood"
OUT_DIR = ROOT / "out"
OUT_DIR.mkdir(exist_ok=True)

APPS = [
    ("TUI App (10k 80x24 frames)", "tui_app", 10_000, "FPS"),
    ("Desktop UI App (10k x 64 widgets)", "desktop_app", 10_000, "FPS"),
    ("REST API App (5M route dispatches)", "rest_api", 5_000_000, "req/s"),
]

RSS_RE = re.compile(r"(\d+)\s+maximum resident set size")
FOOTPRINT_RE = re.compile(r"(\d+)\s+peak memory footprint")


def run_timed(cmd, cwd=None):
    t0 = time.perf_counter()
    res = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    dt_ms = (time.perf_counter() - t0) * 1000.0
    if res.returncode != 0:
        print(
            f"COMMAND FAILED: {' '.join(map(str, cmd))}\nSTDOUT:\n{res.stdout}\nSTDERR:\n{res.stderr}",
            file=sys.stderr,
        )
        sys.exit(1)
    return dt_ms, res.stdout.strip()


def run_with_mem(bin_path):
    t0 = time.perf_counter()
    res = subprocess.run(["/usr/bin/time", "-l", str(bin_path)], capture_output=True, text=True)
    dt_ms = (time.perf_counter() - t0) * 1000.0
    if res.returncode != 0:
        print(f"RUN FAILED: {bin_path}\n{res.stderr}", file=sys.stderr)
        sys.exit(1)
    rss_m = RSS_RE.search(res.stderr)
    fp_m = FOOTPRINT_RE.search(res.stderr)
    # On macOS, `/usr/bin/time -l` reports both values in bytes.
    rss_kb = (int(rss_m.group(1)) / 1024.0) if rss_m else 0.0
    fp_kb = (int(fp_m.group(1)) / 1024.0) if fp_m else 0.0
    return dt_ms, rss_kb, fp_kb, res.stdout.strip()


def main():
    arca_ver = subprocess.check_output([str(ARCA), "--version"], text=True).splitlines()[0].strip()
    blood_ver = subprocess.check_output([str(BLOOD), "--version"], text=True).strip()

    rows = []
    for label, folder, work_units, unit_label in APPS:
        arca_src = ROOT / folder / "arca" / "main.arca"
        arca_bin = OUT_DIR / f"{folder}_arca"
        blood_dir = ROOT / folder / "blood"
        blood_bin = OUT_DIR / f"{folder}_blood"

        # 1. Build Arca (-O3)
        arca_build_ms, _ = run_timed([str(ARCA), "build", "-O3", str(arca_src)], cwd=REPO)
        default_bin = REPO / "build" / "output"
        if default_bin.exists():
            default_bin.replace(arca_bin)
        arca_kb = arca_bin.stat().st_size / 1024.0

        # 2. Build Blood (release)
        blood_build_ms, _ = run_timed([str(BLOOD), "build", "-o", str(blood_bin)], cwd=blood_dir)
        blood_kb = blood_bin.stat().st_size / 1024.0

        # 3. Run 5x each with `/usr/bin/time -l`, take medians
        arca_times, arca_rss, arca_fp, arca_out = [], [], [], ""
        for _ in range(5):
            ms, rss, fp, arca_out = run_with_mem(arca_bin)
            arca_times.append(ms)
            arca_rss.append(rss)
            arca_fp.append(fp)

        blood_times, blood_rss, blood_fp, blood_out = [], [], [], ""
        for _ in range(5):
            ms, rss, fp, blood_out = run_with_mem(blood_bin)
            blood_times.append(ms)
            blood_rss.append(rss)
            blood_fp.append(fp)

        arca_run_ms = statistics.median(arca_times)
        blood_run_ms = statistics.median(blood_times)
        arca_rate = work_units / (arca_run_ms / 1000.0)
        blood_rate = work_units / (blood_run_ms / 1000.0)

        rows.append({
            "label": label,
            "unit_label": unit_label,
            "arca_build_ms": arca_build_ms,
            "blood_build_ms": blood_build_ms,
            "arca_kb": arca_kb,
            "blood_kb": blood_kb,
            "arca_rss_kb": statistics.median(arca_rss),
            "blood_rss_kb": statistics.median(blood_rss),
            "arca_fp_kb": statistics.median(arca_fp),
            "blood_fp_kb": statistics.median(blood_fp),
            "arca_run_ms": arca_run_ms,
            "blood_run_ms": blood_run_ms,
            "arca_rate": arca_rate,
            "blood_rate": blood_rate,
            "arca_out": arca_out,
            "blood_out": blood_out,
        })

    lines = [
        "# Arca vs Blood Head-to-Head Benchmark Report",
        "",
        f"- **Arca:** `{arca_ver}` (`-O3` C99 backend)",
        f"- **Blood:** `{blood_ver}` (release LLVM backend)",
        "- **Methodology:** Identical algorithms for TUI, Desktop UI, and REST API workloads; 5 runs per binary via `/usr/bin/time -l` (median reported).",
        "",
        "## Binary Size & Memory (RSS / Footprint)",
        "",
        "| App | Arca Size (KB) | Blood Size (KB) | Arca Peak RSS (KB) | Blood Peak RSS (KB) | Arca Footprint (KB) | Blood Footprint (KB) |",
        "|---|---:|---:|---:|---:|---:|---:|",
    ]
    for r in rows:
        lines.append(
            f"| {r['label']} | {r['arca_kb']:.1f} | {r['blood_kb']:.1f} | "
            f"{r['arca_rss_kb']:.1f} | {r['blood_rss_kb']:.1f} | "
            f"{r['arca_fp_kb']:.1f} | {r['blood_fp_kb']:.1f} |"
        )

    lines.extend([
        "",
        "## Build Time, Runtime Performance & FPS / Throughput",
        "",
        "| App | Arca Build (ms) | Blood Build (ms) | Arca Run (ms) | Blood Run (ms) | Arca Throughput | Blood Throughput |",
        "|---|---:|---:|---:|---:|---:|---:|",
    ])
    for r in rows:
        lines.append(
            f"| {r['label']} | {r['arca_build_ms']:.1f} | {r['blood_build_ms']:.1f} | "
            f"{r['arca_run_ms']:.2f} | {r['blood_run_ms']:.2f} | "
            f"{r['arca_rate']:,.0f} {r['unit_label']} | {r['blood_rate']:,.0f} {r['unit_label']} |"
        )

    lines.extend(["", "## Output Parity Verification", ""])
    for r in rows:
        lines.append(f"- **{r['label']}**")
        lines.append(f"  - Arca:  `{r['arca_out']}`")
        lines.append(f"  - Blood: `{r['blood_out']}`")

    report = "\n".join(lines) + "\n"
    (ROOT / "REPORT.md").write_text(report)
    print(report)


if __name__ == "__main__":
    main()
