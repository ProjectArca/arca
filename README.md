# Arca

**Write like TypeScript. Run like C. Ship to Shell, Desktop, and Web.**

**Arca** (`v0.3.0`) is a statically typed, **TypeScript-native systems programming language** with **zero-GC arena memory**, **C/Rust-class native performance**, **compile-time capability security**, and **built-in TypeScript/JSX tooling** — all in one self-contained compiler.

> **Three Targets, One Binary:**
> - **Shell & CLI:** Instant **Cranelift** builds (`~33 KB` standalone native binaries, zero C/Zig required) or `--backend=c -O3` for C/Rust-class peak speed.
> - **Desktop:** Native GPU/UI apps (`pkg/native`, Metal, Skia2D, `arca3d`, WebView) with Go-style C FFI (`--cgo`).
> - **Web:** Direct zero-dep **WebAssembly** emitter (`--target=wasm`, **368 B** `fib`) with auto-generated `.d.ts` + JS glue — plus a built-in zero-`node_modules` **TS/JSX/CSS bundler & HMR dev server** (`arca bundle`, `arca dev`).

---

## Why Arca?

```ts
import { fs } from "std/fs"

interface Describable {
    describe(): string
}

class Config implements Describable {
    readonly host: string
    port: i32

    describe(): string {
        return `${this.host}:${this.port}`
    }
}

@needs(Fs)
export function loadPort(path: string): i32 ! string {
    const raw = fs.read(path)?
    let total: i32 = 0
    for (let i = 0; i < 4; i++) {
        total += 2020
    }
    return total
}

function main(): i32 {
    const cfg = Config { host: "127.0.0.1", port: 8080 }
    const ok: boolean = cfg.port === 8080
    console.log(`Arca listening on ${cfg.describe()} (ok=${ok})`)
    return 0
}
```

- **TypeScript-Native Syntax:** `function name(x: i32): i32`, `const` (immutable, `E0213`) vs `let` (mutable), `class` / `interface` / `implements` / `this`, `for (let i = 0; i < n; i++)`, `for (const x of xs)`, `switch`/`case`/`default`, `===`/`!==`, `++`/`--`, `null` & `T | null`, `T[]`, `boolean` / `number` alongside explicit systems numeric types (`i8`..`i64`, `u8`..`u64`, `f32`, `f64`), template strings, and `console.log`.
- **Zero-GC, C/Rust-Class Speed:** Dual backends (**Cranelift** for sub-second dev builds + **C99 `-O3`** with inline linear-memory ops for peak throughput), RAII `drop`, and O(1) bump arenas — no garbage collector pauses and no lifetime annotation hell.
- **Compile-Time Capability Security:** Pure / sans-I/O packages declare `caps = []`. Host access (`Fs`, `Net`, `Process`, `Env`, `Stdio`, `Tty`, `Clock`, `Random`, `Db`, `Scheduler`, `Ffi`) is enforced lexically via `@needs(...)` / `needs { ... }`, mocked cleanly via `provide { MemFs } { ... }`, and audited transitively via `arca pkg audit`.
- **ArcaX (`.arcax`) UI & Built-in TS Tooling:** Native JSX + React-style Hooks (`useState`, `useEffect`, `useMemo`, `pkg/react`), AOT Tailwind compiler, plus `arca bundle` (TS/JSX/CSS strip + minify + Source Map v3) and `arca dev` (instant transform + SSE live reload) with **zero `node_modules`**.
- **90 First-Party Sans-I/O Packages (`pkg/`):** **90/90** pass `arca pkg audit` — covering HTTP/WS (`pkg/http`), SQLite3+WAL (`pkg/bsqlite`), TLS 1.3 (`pkg/tls`), TUI (`pkg/tui`), pure-Arca crypto (`std/crypto`), Web3 (`pkg/secp256k1`, `pkg/merkle`, `pkg/rlp`), and native GPU/WebView adapters (`pkg/native`, `pkg/raster`).
- **Agent-First CLI & LSP:** `arca map`, `arca show`, `arca guide`, `arca check --json`, `arca lint --json`, `arca fmt` (plus `arca fmt --migrate-ts` for legacy `.arca` files), `arca lsp`, and `arca pkg audit`.

---

## Cross-Language Benchmarks (Apple M3, arm64)

Measured via a unified C ABI timing harness ([benchmarks/cross_lang/](benchmarks/cross_lang/)) across **6 seeded workloads** (`sieve`, `heapsort`, `queens`, `collatz`, `matrix`, `mandel`), **50 Latin-balanced rounds** (after 2 warmup rounds), with 100% bit-exact oracle verification across all seeds including `0` and `U64_MAX` ([summary.txt](benchmarks/cross_lang/results/summary.txt)).

### Runtime Latency (median µs/call — lower is faster)

| Workload | **Arca (C99 `-O3`)** | **Arca (Cranelift)** | **Rust (`-O3`)** | **Blood (`--opt 3`)** | **Go (`1.27`)** | Arca C99 vs Rust |
|---|---:|---:|---:|---:|---:|---:|
| **Heapsort** | **38.232** | 151.253 | 78.902 | 40.141 | 84.645 | **2.06×** |
| **Mandelbrot** | **3,035.761** | 6,353.750 | 3,040.511 | 3,745.364 | 3,303.031 | **1.00×** |
| **Ten Queens** | **82.863** | 113.772 | 83.996 | 79.652 | 88.029 | **1.01×** |
| **Collatz** | **734.129** | 1,276.192 | 734.754 | 733.154 | 959.471 | **1.00×** |
| **Prime Sieve** | 12.511 | 33.411 | **5.837** | 11.999 | 17.937 | 0.47× |
| **Matrix Multiply** | 82.587 | 256.634 | **14.603** | 17.099 | 120.990 | 0.18× |
| **Geomean vs Rust** | **0.746×** *(1.38× Go)* | 0.319× | 1.000× | 0.942× | 0.539× | — |

### Standalone Stripped Binary Size (macOS arm64 Mach-O, bytes)

| Workload | **Arca (C99)** | **Arca (Cranelift)** | **Rust (`no_std`)** | **Blood** | **Go** |
|---|---:|---:|---:|---:|---:|
| **sieve / heapsort / matrix** | **~33.8 KB** | **~33.8 KB** | ~34.0 KB | ~50.7 KB | ~1,212 KB |
| **queens / collatz / mandel** | **~33.6 KB** | **~33.6 KB** | ~33.6 KB | ~50.3 KB | ~1,212 KB |

*(All 6 Arca & `no_std` Rust binaries sit right on the macOS arm64 16 KB page-alignment floor — **33% smaller than Blood** and **36× smaller than Go**. Reproduce with `bash benchmarks/cross_lang/run.sh`.)*

### Hermetic Build Speed (Cranelift + `arca-ld`, `PATH=""`)
- `fib(38)`: **320 ms** build (`33.7 KB` binary) vs `1,664 ms` (`zig cc -O3`) / `3,866 ms` (`clang -O3`).
- `arcamotion`: **0.67 s** macOS arm64 (`301 KB`) · **0.45 s** Linux x86_64 static musl (`2.2 MB`).
- `forge-ade-arca`: **2.01 s** macOS arm64 (`936 KB`, `44.8 MB` RSS, `0.0%` idle CPU).

---

## Setup & Installation

### Option 1: Prebuilt Binary (Recommended)

```bash
curl -fsSL https://raw.githubusercontent.com/ProjectArca/arca/main/scripts/install.sh | bash
arca version
```

Prebuilt archives are published on [GitHub Releases](https://github.com/ProjectArca/arca/releases) for macOS (`aarch64`, `x86_64`), Linux (`x86_64`, `x86_64-musl`, `aarch64`), and Windows (`x86_64`).

### Option 2: Build from Source

Requires Rust stable (`cargo`):

```bash
git clone https://github.com/ProjectArca/arca.git
cd arca
cargo build --release --bin arca-cli

# Install to ~/.arca/bin/arca
bash scripts/install.sh --local --force
arca version
```

### Check Self-Contained Toolchain & Sysroots

```bash
arca toolchain status    # Inspect arca-ld and prebuilt sysroots
arca toolchain targets   # List supported cross-compile triples
arca toolchain setup     # Install arca-ld (lld) if missing
```

> **When is a C compiler (`zig cc` / `clang` / `gcc`) needed?**
> Only when you explicitly pass `--backend=c` (for `-O3` peak throughput), enable Go-style CGO (`--cgo` / `ARCA_CGO=1` with `import "C"`), or build a `[c_sources]` package without a prebuilt `.a` in `~/.arca/sysroot/<triple>/`. Pure Arca code compiles hermetically with **`PATH=""`**.

---

## Getting Started

### 1. Create & Run Your First App

```bash
arca init hello-arca
cd hello-arca
arca check src/main.arca
arca run src/main.arca
```

Example `src/main.arca`:

```ts
function fib(n: i64): i64 {
    if (n <= 1) { return n }
    return fib(n - 1) + fib(n - 2)
}

function main(): i32 {
    const ans = fib(10)
    console.log(`fib(10) = ${ans}`)
    return 0
}
```

### 2. Build Native & Cross-Platform Binaries (Shell & Desktop)

```bash
# Default: fast self-contained Cranelift + arca-ld (zero C/Zig)
arca build src/main.arca -o dist/hello

# Cross-compile static Linux ELF64 from macOS
arca build src/main.arca --target=x86_64-unknown-linux-musl -o dist/hello-linux-x64
arca build src/main.arca --target=aarch64-unknown-linux-musl -o dist/hello-linux-arm64

# Maximum C/Rust-class runtime speed via C99 (-O3)
arca build src/main.arca --backend=c -O3 -o dist/hello-fast
```

### 3. Compile Directly to WebAssembly + TypeScript Bindings (Web)

```bash
# Browser WASM + .d.ts TypeScript types + 1.5 KB JS loader + standalone HTML
arca build src/main.arca --target=wasm --emit-dts --emit-js --bundle-html -o dist/app.wasm

# WASI Preview 1 binary
arca build src/main.arca --target=wasi -o dist/app_wasi.wasm
```

### 4. Built-in TypeScript / JSX / CSS Tooling

```bash
# Zero-node_modules single-file TS/JSX/CSS bundle + minify + Source Map v3
arca bundle --minify --sourcemap src/main.tsx -o dist/app.js

# Instant TS/JSX transform + SSE live-reload dev server
arca dev . --port=5173
```

### 5. Format, Migrate Legacy Syntax, Lint, Test & Audit

```bash
arca fmt --check .               # Canonical .arca + .arcax formatter
arca fmt --migrate-ts src/       # Auto-migrate legacy `fn`/`let mut`/`->`/`none` to TS-native syntax
arca lint --deny-warnings .      # AST linter (Hooks, Tailwind, keys, raw draw)
arca test                        # Fast test runner
arca pkg audit                   # Verify direct & transitive host capabilities
arca check --json src/main.arca  # Structured JSON diagnostics for editors/AI
```

---

## AI Agent Workflow

Query live compiler metadata instead of grepping large docs (see [AGENTS.md](AGENTS.md) and [skills/arca/SKILL.md](skills/arca/SKILL.md)):

```bash
arca map library/std --sig --docs   # List live stdlib signatures
arca map pkg/ --sig                 # List first-party package APIs
arca show <symbol>                  # Inspect one symbol + docs
arca guide list                     # Concise built-in reference
arca pkg audit                      # Verify host capability grants
arca lsp                            # Launch stdio LSP server
```

> **Security Note on Pure-Arca Crypto:** `library/std/crypto/` (`sha`, `mac_kdf`, `chacha`, `ct`) and `pkg/secp256k1` are verified against official FIPS/RFC test vectors but have **not** been independently audited. For production cryptographic compliance, link externally audited native libraries via `--cgo` under `@needs(Ffi)`.

---

## Repository Architecture

```text
crates/
  arca-cli/           CLI driver (`build`, `run`, `check`, `bundle`, `dev`, `toolchain`, `pkg`, `fmt`, `lint`, `lsp`, `map`, `show`)
  arca-lexer/         Tokenizer & UTF-8 scanner (TS-native + legacy compat)
  arca-parser/        Pratt parser + native `.arcax` JSX parser
  arca-ast/           AST definitions
  arca-hir/           HIR lowering, generics monomorphization, AOT Tailwind compiler
  arca-typechecker/   Type inference, `const`/`let` mutability & exhaustiveness checks
  arca-capabilities/  Host capability graph & lexical effect enforcement (`@needs`/`provide`)
  arca-borrowck/      Ownership & borrow checker
  arca-air/           Typed SSA IR + optimizer (`mem2reg`, DCE)
  arca-air-eval/      Reference interpreter & differential oracle
  arca-backend/       Cranelift (arm64/x86), C99 (inline mem ops), direct `.wasm`/WASI emitter, LLVM IR
  arca-linker/        Hybrid `arca-ld` driver, pure-Rust `.a` archiver, pure-Rust Mach-O signer
  arca-bundler/       Zero-dep JS/TS/JSX/CSS bundler & SSE HMR dev server
  arca-fmt/           JSX-aware formatter & `--migrate-ts` codemod
  arca-lint/          AST-based linter (Hooks, Tailwind, keys, raw draw)
  arca-lsp/           Language Server Protocol over stdio
  arca-ffi/           Go-style CGO (`import "C"`, `// #cgo`) & FFI declarations
  arca-modules/       JS-style module & manifest resolution
  arca-pkg/           Package manager & capability auditing
  arca-stdlib/        Embedded stdlib resolver
  arca-rt/            Rust runtime support crate
  arca-diagnostics/   Structured human & `--json` diagnostics
library/              Core runtime (`arca_runtime.*`) & pure-Arca `std/` (+ `std/crypto/`)
pkg/                  First-party packages (pure sans-I/O + native/OS adapters, incl. `pkg/sys_io`)
apps/                 Links & submodules for first-party apps (`arvite`, `arcamotion`, `arca-tts`, `forge-ade-arca`)
benchmarks/           Cross-language compute suite (`cross_lang/`), app & GPU benchmarks
docs/                 Spec, roadmap, parity plan
scripts/              Installer, version bump, changelog & release scripts
```

## Contributing & Documentation

- **Release Notes:** [CHANGELOG.md](CHANGELOG.md)
- **Language Spec:** [docs/spec.md](docs/spec.md)
- **Package Catalog:** [pkg/README.md](pkg/README.md)
- **Apps Showcase:** [apps/README.md](apps/README.md)
- **Agent Guide:** [AGENTS.md](AGENTS.md)

## License

Dual-licensed under [MIT](LICENSE) or Apache-2.0.
