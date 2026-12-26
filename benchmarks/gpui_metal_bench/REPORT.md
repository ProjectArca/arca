# Arca vs Blood — Real Production Apple Metal GPUI Benchmark

- **GPU Hardware:** `Apple M3` (`MTLCreateSystemDefaultDevice`)
- **Workload:** 240 frames × 1,024 animated anti-aliased SDF rounded-rectangle UI quads at **1920×1080** (`BGRA8Unorm`, alpha-blended, full GPU sync via `[cmd waitUntilCompleted]`, 3-run median).
- **Fairness:** Both Arca (`-O3` C99 + Obj-C/Metal) and Blood (release LLVM + Obj-C/Metal) link the exact same `csrc/gpui_metal_bench.m` Metal pipeline.

| Metric | Arca (`0.2027.01`) | Blood (`0.0.23`) |
|---|---:|---:|
| **Native Binary Size** | **58.2 KB** | 166.9 KB |
| **Build Time** | **163.4 ms** | 14223.5 ms |
| **Real Metal GPU FPS** | **111.0 FPS** | 110.5 FPS |
| **Avg GPU Frame Time** | **9.007 ms/frame** | 9.049 ms/frame |
| **Peak Memory RSS** | **16.8 MB** | 17.0 MB |
| **Peak Memory Footprint** | **69.3 MB** | 69.5 MB |
