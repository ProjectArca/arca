# Arca

**Arca** (`v0.2.0`) is a fast, statically typed, multi-purpose systems programming language designed to be **readable by humans and AI agents**, with **zero-GC arena memory**, **compile-time capability security**, and **complete built-in tooling** for desktop apps, TUIs, REST/WebSocket APIs, crypto/Web3, WebAssembly, and JS/TS/JSX bundling.

> **Dual Backends, Zero Setup:** Default `arca build` compiles straight to native machine code via **Cranelift + `arca-linker`** — **no C compiler, Zig, or Xcode required**. Switch to `--backend=c -O3` when you want maximum LLVM/C99 loop throughput.

---

## Highlights (`v0.2.0`)

- **Arca v2 Language:** Generics monomorphization, `T ! E` checked error unions (`?`, `fail`, `defer`), capturing closures, destructuring, ternary (`cond ? a : b`), `let` vs `let mut` (`E0213`), exhaustive `match` (`E0214`), structured concurrency (`fork`/`race`), `@derive(Eq, Show, Json)`, and lexical `needs`/`provide` capability effects.
- **ArcaX (`.arcax`) UI & Tailwind CSS:** React-style JSX components, fragments, Hooks (`useState`, `useReducer`, `useRef`, `useEffect`, `useMemo`, `useCallback`, `useId`), Context, Zustand-style Store (`pkg/react`), AOT Tailwind compiler (`crates/arca-hir/src/tw_compile.rs`), and Metal GPU rendering (`pkg/native`).
- **Self-Contained Cross-Platform Toolchain:** Pure-Rust **Cranelift** (`arm64` + `x86`) + **`arca-linker`** (`arca-ld` / `lld` driver, pure-Rust `.a` archiver, pure-Rust SHA-256 Mach-O ad-hoc signer). Cross-compile to macOS arm64, Linux x86_64/aarch64 static musl, WASM, and WASI — plus Go-style CGO (`--cgo` / `ARCA_CGO=1`, `import "C"`, `// #cgo`) gated behind `needs { Ffi }`.
- **90 First-Party Packages (`pkg/`):** Sans-I/O by default (`caps = []`, **90/90** pass `arca pkg audit`). Covers HTTP/Router/WS (`pkg/http`), SQLite3+WAL (`pkg/bsqlite`), TLS 1.3 (`pkg/tls`), VT/TUI (`pkg/vt`, `pkg/tui`), pure-Arca crypto (`std/crypto`), Web3 (`pkg/uint`, `pkg/merkle`, `pkg/rlp`, `pkg/secp256k1`, `pkg/noise`), config (`pkg/config`), and native Metal/WebView adapters (`pkg/native`, `pkg/raster`, `pkg/jsc`).
- **Direct Zero-Dep WebAssembly Emitter:** `--target=wasm` / `--target=wasi` emits tiny `.wasm` binaries (e.g. **368 B** `fib`), a 1.5 KB JS loader (`--emit-js`), and standalone HTML (`--bundle-html`) directly from Rust.
- **Zero-`node_modules` Bundler & HMR Dev Server:** Built-in `arca-bundler` provides `arca bundle` (TS/JSX strip, CSS extract, minify, Source Map v3) and `arca dev` (instant transform + `/__arca_hmr` SSE live reload).
- **Agent-First Tooling:** `arca map`, `arca show`, `arca guide`, `arca check --json`, `arca lint --json`, `arca fmt --check`, `arca lsp`, and `arca pkg audit`.

---

## Setup & Installation

### Option 1: Prebuilt Binary (Recommended)

```bash
curl -fsSL https://raw.githubusercontent.com/ProjectArca/arca/main/scripts/install.sh | bash
arca version
```

Prebuilt archives are published on [GitHub Releases](https://github.com/ProjectArca/arca/releases) for:
- `darwin-aarch64` (Apple Silicon) & `darwin-x86_64` (Intel macOS)
- `linux-x86_64`, `linux-x86_64-musl` (static), & `linux-aarch64`
- `windows-x86_64`

Each release tarball bundles `bin/arca`, `library/`, and all 90 first-party `pkg/` packages, verified with `SHA256SUMS.txt`.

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
> Only when you explicitly pass `--backend=c` (for `-O3` LLVM loop optimization), enable Go-style CGO (`--cgo` / `ARCA_CGO=1` with `import "C"`), or build a `[c_sources]` package without a prebuilt `.a` in `~/.arca/sysroot/<triple>/`. Pure Arca code and prebuilt adapters (`pkg/native`, `pkg/raster`, `pkg/jsc`) compile with **`PATH=""`**.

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

```arca
fn fib(n: i64) -> i64 {
    if n <= 1 { return n }
    return fib(n - 1) + fib(n - 2)
}

fn main() -> i32 ! string {
    let ans = fib(10)
    println(`fib(10) = ${ans}`)
    0
}
```

### 2. Build Native & Cross-Platform Binaries

```bash
# Default: fast self-contained Cranelift + arca-ld (zero C/Zig)
arca build src/main.arca -o dist/hello

# Cross-compile static Linux ELF64 from macOS (or any host with sysroot)
arca build src/main.arca --target=x86_64-unknown-linux-musl -o dist/hello-linux-x64
arca build src/main.arca --target=aarch64-unknown-linux-musl -o dist/hello-linux-arm64

# Maximum runtime speed via C99 / LLVM (-O3)
arca build src/main.arca --backend=c -O3 -o dist/hello-c-opt
```

### 3. Compile Directly to WebAssembly (Zero Dependencies)

```bash
# Browser JS ABI + 1.5 KB loader + standalone HTML bundle
arca build src/main.arca --target=wasm --emit-js --bundle-html -o dist/app.wasm

# WASI Preview 1 binary
arca build src/main.arca --target=wasi -o dist/app_wasi.wasm
```

### 4. Bundle TS/JSX/CSS & Run HMR Dev Server

```bash
# Zero-node_modules single-file bundle + CSS extraction + Source Map v3
arca bundle --minify --sourcemap src/main.tsx -o dist/app.js

# Instant TS/JSX transform + SSE live-reload server
arca dev . --port=5173
```

### 5. Format, Lint, Test & Audit

```bash
arca fmt --check .               # Canonical .arca + .arcax formatter
arca lint --deny-warnings .      # AST linter (Hooks, Tailwind, keys, raw draw)
arca test                        # Fast test runner
arca pkg audit                   # Verify direct & transitive host capabilities
arca check --json src/main.arca  # Structured JSON diagnostics for editors/AI
```

---

## Live Benchmarks (Cranelift vs C99 `-O3`)

Measured locally on Apple Silicon (best-of-3 runtime; hermetic `PATH=""` for Cranelift):

| Workload | Backend | Build Time | Binary Size | Runtime (best) |
|---|---|---:|---:|---:|
| `fib(38)` | Cranelift (`arca-ld`, zero C/Zig) | **320.5 ms** | **33.7 KB** | 310.6 ms |
| `fib(38)` | C99 (`zig cc -O3`) | 1,663.6 ms | 56.3 KB | 200.2 ms |
| `fib(38)` | C99 (`clang -O3`) | 3,865.9 ms | 125.8 KB | **185.1 ms** |
| `100M` int loop | Cranelift (`arca-ld`, zero C/Zig) | **118.0 ms** | **33.7 KB** | 107.3 ms |
| `100M` int loop | C99 (`zig cc -O3`) | 1,093.5 ms | 56.2 KB | **31.4 ms** |
| `100M` int loop | C99 (`clang -O3`) | 431.3 ms | 125.8 KB | 32.5 ms |

Real-world hermetic (`PATH=""`) release builds via Cranelift + `arca-ld`:
- `arcamotion`: **0.67s** macOS arm64 (`301 KB`) · **0.45s** Linux x86_64 static musl (`2.2 MB`)
- `forge-ade-arca`: **2.01s** macOS arm64 (`936 KB`, `44.8 MB` RSS, `0.0%` idle CPU) vs `2m43s` with `zig cc -O3` · **1.41s** Linux x86_64 static musl (`3.0 MB`)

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

> **Security Note on Pure-Arca Crypto:** `library/std/crypto/` (`sha`, `mac_kdf`, `chacha`, `ct`) and `pkg/secp256k1` are verified against official FIPS/RFC test vectors but have **not** been independently audited. For production cryptographic compliance, link externally audited native libraries via `--cgo` under `needs { Ffi }`.

---

## Repository Architecture

```text
crates/
  arca-cli/           CLI driver (`build`, `run`, `check`, `bundle`, `dev`, `toolchain`, `pkg`, `fmt`, `lint`, `lsp`, `map`, `show`)
  arca-lexer/         Tokenizer & UTF-8 scanner (incl. \xHH, \e)
  arca-parser/        Pratt parser + native `.arcax` JSX parser
  arca-ast/           AST definitions
  arca-hir/           HIR lowering, generics monomorphization, AOT Tailwind compiler
  arca-typechecker/   Type inference, mutability & exhaustiveness checks
  arca-capabilities/  Host capability graph & lexical effect enforcement (`needs`/`provide`)
  arca-borrowck/      Ownership & borrow checker
  arca-air/           Typed SSA IR + optimizer (`mem2reg`, DCE)
  arca-air-eval/      Reference interpreter & differential oracle
  arca-backend/       Cranelift (arm64/x86), C99, direct `.wasm`/WASI emitter, LLVM IR
  arca-linker/        Hybrid `arca-ld` driver, pure-Rust `.a` archiver, pure-Rust Mach-O signer
  arca-bundler/       Zero-dep JS/TS/JSX/CSS bundler & SSE HMR dev server
  arca-fmt/           JSX-aware idempotent formatter
  arca-lint/          AST-based linter (Hooks, Tailwind, keys, raw draw)
  arca-lsp/           Language Server Protocol over stdio
  arca-ffi/           Go-style CGO (`import "C"`, `// #cgo`) & FFI declarations
  arca-modules/       JS-style module & manifest resolution
  arca-pkg/           Package manager & capability auditing
  arca-stdlib/        Embedded stdlib resolver
  arca-rt/            Rust runtime support crate
  arca-diagnostics/   Structured human & `--json` diagnostics
library/              Core runtime (`arca_runtime.*`) & pure-Arca `std/` (+ `std/crypto/`)
pkg/                  90 first-party packages (85 pure sans-I/O + 5 native/OS adapters)
docs/                 Spec, roadmap, parity plan
scripts/              Installer, version bump, changelog & release scripts
```

## Contributing & Documentation

- **Release Notes:** [CHANGELOG.md](CHANGELOG.md)
- **Language Spec:** [docs/spec.md](docs/spec.md)
- **Package Catalog:** [pkg/README.md](pkg/README.md)
- **Agent Guide:** [AGENTS.md](AGENTS.md)
- **Contributing:** [CONTRIBUTING.md](CONTRIBUTING.md)

## License

Dual-licensed under [MIT](LICENSE) or Apache-2.0.
