# Arca vs Blood Head-to-Head Benchmark Report

- **Arca:** `arca compiler version 0.2027.01 (darwin/arm64)` (`-O3` C99 backend)
- **Blood:** `blood 0.0.23 (#d1b78d0b, store vintage #ce5d0f30)` (release LLVM backend)
- **Methodology:** Identical algorithms for TUI, Desktop UI, and REST API workloads; 5 runs per binary via `/usr/bin/time -l` (median reported).

## Binary Size & Memory (RSS / Footprint)

| App | Arca Size (KB) | Blood Size (KB) | Arca Peak RSS (KB) | Blood Peak RSS (KB) | Arca Footprint (KB) | Blood Footprint (KB) |
|---|---:|---:|---:|---:|---:|---:|
| TUI App (10k 80x24 frames) | 55.6 | 165.4 | 1264.0 | 1392.0 | 928.3 | 928.3 |
| Desktop UI App (10k x 64 widgets) | 56.0 | 181.5 | 1280.0 | 1408.0 | 944.3 | 928.3 |
| REST API App (5M route dispatches) | 55.6 | 165.4 | 1280.0 | 1408.0 | 944.3 | 960.3 |

## Build Time, Runtime Performance & FPS / Throughput

| App | Arca Build (ms) | Blood Build (ms) | Arca Run (ms) | Blood Run (ms) | Arca Throughput | Blood Throughput |
|---|---:|---:|---:|---:|---:|---:|
| TUI App (10k 80x24 frames) | 60.4 | 596.4 | 22.35 | 22.78 | 447,490 FPS | 438,967 FPS |
| Desktop UI App (10k x 64 widgets) | 54.5 | 438.0 | 11.01 | 14.47 | 907,942 FPS | 691,264 FPS |
| REST API App (5M route dispatches) | 50.2 | 428.9 | 11.79 | 18.28 | 424,121,161 req/s | 273,485,574 req/s |

## Output Parity Verification

- **TUI App (10k 80x24 frames)**
  - Arca:  `arca-tui frames=10000 checksum=1516799650`
  - Blood: `blood-tui frames=10000 checksum=1516799650`
- **Desktop UI App (10k x 64 widgets)**
  - Arca:  `arca-desktop frames=10000 acc=3.00017e+08`
  - Blood: `blood-desktop frames=10000 acc=300017413.3554022`
- **REST API App (5M route dispatches)**
  - Arca:  `arca-rest reqs=5000000 checksum=2040000000`
  - Blood: `blood-rest reqs=5000000 checksum=2040000000`
