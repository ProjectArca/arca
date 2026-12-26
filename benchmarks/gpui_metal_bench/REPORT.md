# Arca Native GPUI — Real Production Apple Metal Benchmark

- **Compiler:** `arca 0.2027.01 (darwin/arm64)` (`-O3` C99 + Objective-C/Metal `[c_sources]`)
- **GPU Hardware:** Apple M3 (`MTLCreateSystemDefaultDevice`)
- **Workload:** 240 frames × 1,024 animated anti-aliased SDF rounded-rectangle UI quads at **1920×1080** (`BGRA8Unorm`, alpha-blended, synchronized per frame via `[cmd waitUntilCompleted]`).

| Metric | Measured Result |
|---|---:|
| **Native Binary Size** | **58 KB** |
| **Real Metal GPU FPS** | **220.6 FPS** |
| **Avg GPU Frame Time** | **4.533 ms / frame** (1.8× faster than 120Hz ProMotion budget) |
| **SDF Quad Throughput** | **0.23 M quads/sec** (245,760 quads in 1,087.97 ms) |
| **Peak Memory RSS** | **16.9 MB** (`17,727,488` bytes) |
| **Peak Memory Footprint** | **69.2 MB** (`72,548,832` bytes) |

## Re-run

```sh
cd benchmarks/gpui_metal_bench
../../target/release/arca-cli build -O3 src/main.arca
/usr/bin/time -l ./build/output
```
