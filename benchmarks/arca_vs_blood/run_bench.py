#!/usr/bin/env python3
"""Arca vs Blood Head-to-Head Benchmark Runner (TUI, Desktop UI, REST API)."""

import os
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
    ("TUI App (10k 80x24 frames)", "tui_app", "blood_tui_bench.main"),
    ("Desktop UI App (10k x 64 widgets)", "desktop_app", "blood_desktop_bench.main"),
    ("REST API App (5M route dispatches)", "rest_api", "blood_rest_bench.main"),
]

def run_timed(cmd, cwd=None):
    t0 = time.perf_counter()
    res = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    dt_ms = (time.perf_counter() - t0) * 1000.0
    if res.returncode != 0:
        print(f"COMMAND FAILED: {' '.join(map(str, cmd))}\nSTDOUT:\n{res.stdout}\nSTDERR:\n{res.stderr}", file=sys.stderr)
        sys.exit(1)
    return dt_ms, res.stdout.strip()

def main():
    arca_ver = subprocess.check_output([str(ARCA), "--version"], text=True).splitlines()[0].strip()
    blood_ver = subprocess.check_output([str(BLOOD), "--version"], text=True).strip()

    rows = []
    for label, folder, blood_entry in APPS:
        arca_src = ROOT / folder / "arca" / "main.arca"
        arca_bin = OUT_DIR / f"{folder}_arca"
        blood_dir = ROOT / folder / "blood"
        blood_bin = OUT_DIR / f"{folder}_blood"

        # 1. Build Arca (-O3) — outputs to `build/main` in cwd
        arca_build_ms, build_out = run_timed([str(ARCA), "build", "-O3", str(arca_src)], cwd=REPO)
        default_bin = REPO / "build" / "output"
        if default_bin.exists():
            default_bin.replace(arca_bin)
        arca_kb = arca_bin.stat().st_size / 1024.0

        # 2. Build Blood (release)
        blood_build_ms, _ = run_timed([str(BLOOD), "build", "-o", str(blood_bin)], cwd=blood_dir)
        blood_kb = blood_bin.stat().st_size / 1024.0

        # 3. Run 5x each, take median
        arca_times, arca_out = [], ""
        for _ in range(5):
            ms, arca_out = run_timed([str(arca_bin)])
            arca_times.append(ms)
        blood_times, blood_out = [], ""
        for _ in range(5):
            ms, blood_out = run_timed([str(blood_bin)])
            blood_times.append(ms)

        arca_run_ms = statistics.median(arca_times)
        blood_run_ms = statistics.median(blood_times)

        rows.append({
            "label": label,
            "arca_build_ms": arca_build_ms,
            "blood_build_ms": blood_build_ms,
            "arca_kb": arca_kb,
            "blood_kb": blood_kb,
            "arca_run_ms": arca_run_ms,
            "blood_run_ms": blood_run_ms,
            "arca_out": arca_out,
            "blood_out": blood_out,
        })

    lines = [
        "# Arca vs Blood Head-to-Head Benchmark Report",
        "",
        f"- **Arca:** `{arca_ver}` (`-O3` C99 backend)",
        f"- **Blood:** `{blood_ver}` (release LLVM backend)",
        "- **Methodology:** Identical algorithms for TUI, Desktop UI, and REST API workloads; 5 runs per binary (median reported).",
        "",
        "| App | Arca Build (ms) | Blood Build (ms) | Arca Size (KB) | Blood Size (KB) | Arca Run (ms) | Blood Run (ms) |",
        "|---|---:|---:|---:|---:|---:|---:|",
    ]
    for r in rows:
        lines.append(
            f"| {r['label']} | {r['arca_build_ms']:.1f} | {r['blood_build_ms']:.1f} | "
            f"{r['arca_kb']:.1f} | {r['blood_kb']:.1f} | {r['arca_run_ms']:.2f} | {r['blood_run_ms']:.2f} |"
        )
    lines.append("")
    lines.append("## Output Parity Verification")
    lines.append("")
    for r in rows:
        lines.append(f"- **{r['label']}**")
        lines.append(f"  - Arca:  `{r['arca_out']}`")
        lines.append(f"  - Blood: `{r['blood_out']}`")

    report = "\n".join(lines) + "\n"
    (ROOT / "REPORT.md").write_text(report)
    print(report)

if __name__ == "__main__":
    main()
