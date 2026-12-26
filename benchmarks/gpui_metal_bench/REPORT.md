# Arca vs Blood — Real Production Apple Metal GPUI Benchmark

- **GPU Hardware:** `Apple M3` (`MTLCreateSystemDefaultDevice`)
- **Workload:** 240 frames × 1,024 animated anti-aliased SDF rounded-rectangle UI quads at **1920×1080** (`BGRA8Unorm`, alpha-blended, full GPU sync via `[cmd waitUntilCompleted]`, 3-run median).
- **Fairness:** Both Arca (`-O3` C99 + Obj-C/Metal) and Blood (release LLVM + Obj-C/Metal) link the exact same `csrc/gpui_metal_bench.m` Metal pipeline.

| Metric | Arca (`0.2027.01`) | Blood (`0.0.23`) |
|---|---:|---:|
| **Native Binary Size** | **58.7 KB** | 199.1 KB |
| **Build Time** | **16198.1 ms** | 15511.7 ms |
| **Real Metal GPU FPS** | **97.2 FPS** | 90.9 FPS |
| **Avg GPU Frame Time** | **10.287 ms/frame** | 11.006 ms/frame |
| **Peak Memory RSS** | **16.8 MB** | 17.1 MB |
| **Peak Memory Footprint** | **69.4 MB** | 69.5 MB |
