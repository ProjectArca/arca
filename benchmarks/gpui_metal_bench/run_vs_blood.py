#!/usr/bin/env python3
"""Arca vs Blood Real Apple Metal 1080p 1,024-Quad SDF GPUI Benchmark."""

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
OUT = ROOT / "out"
OUT.mkdir(exist_ok=True)

RSS_RE = re.compile(r"(\d+)\s+maximum resident set size")
FP_RE = re.compile(r"(\d+)\s+peak memory footprint")
FPS_RE = re.compile(r"Real Metal FPS\s*:\s*([0-9.]+)\s*FPS")
MS_RE = re.compile(r"Avg Frame Time\s*:\s*([0-9.]+)\s*ms/frame")
DEV_RE = re.compile(r"Metal GPU Device\s*:\s*(.+)")


def run_timed(cmd, cwd=None):
    t0 = time.perf_counter()
    res = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    dt_ms = (time.perf_counter() - t0) * 1000.0
    if res.returncode != 0:
        print(f"FAILED: {' '.join(map(str, cmd))}\n{res.stdout}\n{res.stderr}", file=sys.stderr)
        sys.exit(1)
    return dt_ms, res.stdout


def run_gpu_bench(bin_path):
    res = subprocess.run(["/usr/bin/time", "-l", str(bin_path)], capture_output=True, text=True)
    if res.returncode != 0:
        print(f"RUN FAILED: {bin_path}\n{res.stdout}\n{res.stderr}", file=sys.stderr)
        sys.exit(1)
    rss_mb = int(RSS_RE.search(res.stderr).group(1)) / (1024.0 * 1024.0)
    fp_mb = int(FP_RE.search(res.stderr).group(1)) / (1024.0 * 1024.0)
    fps = float(FPS_RE.search(res.stdout).group(1))
    ms_frame = float(MS_RE.search(res.stdout).group(1))
    dev = DEV_RE.search(res.stdout).group(1).strip()
    return fps, ms_frame, rss_mb, fp_mb, dev


def main():
    arca_bin = OUT / "gpui_arca"
    blood_bin = OUT / "gpui_blood"

    # Build Arca (-O3)
    arca_build_ms, _ = run_timed([str(ARCA), "build", "-O3", "src/main.arca"], cwd=ROOT)
    (ROOT / "build" / "output").replace(arca_bin)
    arca_kb = arca_bin.stat().st_size / 1024.0

    # Build Blood (release)
    blood_build_ms, _ = run_timed([str(BLOOD), "build", "-o", str(blood_bin)], cwd=ROOT / "blood")
    blood_kb = blood_bin.stat().st_size / 1024.0

    # Run 3x each on real Metal GPU, take medians
    a_fps, a_ms, a_rss, a_fp, dev = [], [], [], [], "Apple Metal"
    for _ in range(3):
        fps, ms, rss, fp, dev = run_gpu_bench(arca_bin)
        a_fps.append(fps); a_ms.append(ms); a_rss.append(rss); a_fp.append(fp)

    b_fps, b_ms, b_rss, b_fp = [], [], [], []
    for _ in range(3):
        fps, ms, rss, fp, _ = run_gpu_bench(blood_bin)
        b_fps.append(fps); b_ms.append(ms); b_rss.append(rss); b_fp.append(fp)

    report = f"""# Arca vs Blood — Real Production Apple Metal GPUI Benchmark

- **GPU Hardware:** `{dev}` (`MTLCreateSystemDefaultDevice`)
- **Workload:** 240 frames × 1,024 animated anti-aliased SDF rounded-rectangle UI quads at **1920×1080** (`BGRA8Unorm`, alpha-blended, full GPU sync via `[cmd waitUntilCompleted]`, 3-run median).
- **Fairness:** Both Arca (`-O3` C99 + Obj-C/Metal) and Blood (release LLVM + Obj-C/Metal) link the exact same `csrc/gpui_metal_bench.m` Metal pipeline.

| Metric | Arca (`0.2027.01`) | Blood (`0.0.23`) |
|---|---:|---:|
| **Native Binary Size** | **{arca_kb:.1f} KB** | {blood_kb:.1f} KB |
| **Build Time** | **{arca_build_ms:.1f} ms** | {blood_build_ms:.1f} ms |
| **Real Metal GPU FPS** | **{statistics.median(a_fps):.1f} FPS** | {statistics.median(b_fps):.1f} FPS |
| **Avg GPU Frame Time** | **{statistics.median(a_ms):.3f} ms/frame** | {statistics.median(b_ms):.3f} ms/frame |
| **Peak Memory RSS** | **{statistics.median(a_rss):.1f} MB** | {statistics.median(b_rss):.1f} MB |
| **Peak Memory Footprint** | **{statistics.median(a_fp):.1f} MB** | {statistics.median(b_fp):.1f} MB |
"""
    (ROOT / "REPORT.md").write_text(report)
    print(report)


if __name__ == "__main__":
    main()
