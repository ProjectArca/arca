# Arca vs Blood Head-to-Head Benchmark Report

- **Arca:** `arca compiler version 0.2027.01 (darwin/arm64)` (`-O3` C99 backend)
- **Blood:** `blood 0.0.23 (#d1b78d0b, store vintage #ce5d0f30)` (release LLVM backend)
- **Methodology:** Identical algorithms for TUI, Desktop UI, and REST API workloads; 5 runs per binary (median reported).

| App | Arca Build (ms) | Blood Build (ms) | Arca Size (KB) | Blood Size (KB) | Arca Run (ms) | Blood Run (ms) |
|---|---:|---:|---:|---:|---:|---:|
| TUI App (10k 80x24 frames) | 59.3 | 1749.5 | 55.6 | 165.4 | 29.00 | 23.10 |
| Desktop UI App (10k x 64 widgets) | 1032.6 | 1177.4 | 56.0 | 181.5 | 9.76 | 9.75 |
| REST API App (5M route dispatches) | 559.6 | 786.7 | 55.6 | 165.4 | 10.69 | 14.09 |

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
