# Changelog

All notable changes to the **Arca** programming language compiler, runtime, and standard libraries are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and releases use `v0.YYYY.MM` / SemVer tags synchronized with `ARCA_VERSION` in `crates/arca-cli/src/toolchain.rs`.

## [Unreleased]

## [0.3.0] - 2026-12-29

Major syntax and performance milestone: **TypeScript-native canonical syntax** across the compiler, stdlib, all 96 first-party packages, and examples, paired with **C99 inline linear-memory optimizations** and a **cross-language benchmark suite** (Arca vs Rust vs Blood vs Go).

### Added
- **TypeScript-Native Canonical Syntax (with full legacy compatibility):**
  - Lexer & parser support for `function name(x: i32): i32`, `class` / `interface` / `implements` / `readonly` / `this` (with implicit receiver on bare class methods), `===` / `!==`, `++` / `--`, `for (let i = 0; i < n; i++)`, `for (const x of xs)`, `switch` / `case` / `default`, `null` & `T | null`, `T[]` array shorthand, `boolean` / `number` type aliases, `console.log(...)`, and `@needs(...)` capability decorators.
  - TypeScript-native mutability: `const` is immutable (`E0213` on reassignment) and `let` is mutable by default (`let mut` remains accepted as a backwards-compatible alias).
  - Automated syntax migrator `arca fmt --migrate-ts <path>` converting legacy `fn ... ->`, `let mut`, immutable `let`, and `none` to TS-native syntax while preserving comments, layout, and `.arcax` JSX.
  - Updated `arca init`, `arca guide language`, `arca map` / `arca show`, `README.md`, `docs/spec.md`, `skills/arca/SKILL.md`, and `AGENTS.md`.
- **Migrated Ecosystem (`219` files, `9,387` lines):**
  - Migrated `library/` (`46` files), `pkg/` (`135` files incl. `pkg/ui/src/components.arcax`), and `examples/` (`38` files incl. `arca-three-native`, `arca3d-frieren`, `arca3d-warrior`, `arca3d-demo`) to TS-native syntax with zero regressions (`96/96` `arca pkg audit` pass).
- **Cross-Language Benchmark Suite (`benchmarks/cross_lang/`):**
  - Unified C ABI 50-round Latin-balanced harness comparing **Arca (C99 `-O3` & Cranelift)** vs **Rust (`-O3`)**, **Blood (`--opt 3`)**, and **Go (`1.27`)** across 6 seeded workloads (`sieve`, `heapsort`, `queens`, `collatz`, `matrix`, `mandel`) with bit-exact Python oracle and Mach-O binary size verification.
  - End-to-end integration test suite `crates/arca-cli/tests/ts_syntax_test.rs` covering Cranelift & C99 backends, `const`/`let` `E0213`, `ConstFloat`, inline memory ops, and `arca fmt --migrate-ts`.

### Performance
- **Inlined `arca_mem_load_*` / `arca_mem_store_*` / `arca_mem_zero` / `arca_mem_copy`** directly into C99 codegen (`calls.rs`, `calls_std.rs`) and registered `arca_lin_*` / `arca_mem_*` as built-in primitives, eliminating external call overhead and unlocking Clang `-O3` loop optimizations.
- On Apple M3 (arm64), Arca C99 `-O3` jumped from `0.426×` to **`0.746×` Rust** (**`1.38×` Go**) geomean across the 6 workloads — finishing **#1 fastest on `heapsort` (`2.06×` Rust)** and **`mandel`**, tying Rust/Blood on **`collatz`** & **`queens`**, with **~33.6–33.8 KB** stripped standalone Mach-O binaries.

### Fixed
- **C99 `ConstFloat` whole-number emission bug (`c_codegen/types.rs`):** whole-number floats such as `3.0` now emit `"3.0"` instead of `"3"`, preventing expressions like `3.0 / 256.0` from being evaluated as integer division (`0`) in C.
- Added `arca_lin_mark` / `arca_lin_alloc` / `arca_lin_reset` void/value dispatch parity in both C99 and Cranelift backends.

## [0.2.0] - 2026-12-27

Major milestone release bringing **Arca v2 language ergonomics**, **ArcaX (`.arcax`) React-parity UI with AOT Tailwind CSS**, a **self-contained zero-C/Zig Cranelift + `arca-linker` cross-platform toolchain**, **90 real first-party packages**, **pure-Arca cryptography**, a **direct zero-dependency `.wasm`/WASI binary compiler**, and a **fast zero-`node_modules` JS/TS/JSX bundler & HMR dev server**.

### Added
- **Arca v2 Language & Module System:**
  - User-defined generics monomorphization, bitwise operators, `f64` math/cast intrinsics, structured concurrency (`fork`/`race`, `std/tasks`), `@derive(Eq, Show, Json)`, and lexical `needs`/`provide` capability effects.
  - JS-style imports/exports, semantic capabilities, generic `List`/`Dict` with RAII `Drop`, capturing closures (`ArcaClosure*`), destructuring (`let [a, b]`, `let { x, y }`, destructured component params), ternary operator (`cond ? a : b`), and named arguments.
  - Hex/ESC string escapes (`\xHH`, `\e`) in `arca-lexer` and transitive package/parent (`../`) resolution in `arca-modules`.
- **ArcaX (`.arcax`) UI, Tailwind CSS & Tooling:**
  - Native `.arcax` JSX parser, HIR desugaring, fragments, `<Ctx.Provider>`, and AOT Tailwind CSS compiler (`crates/arca-hir/src/tw_compile.rs`) with `E0150` mismatched tag diagnostics.
  - Pure sans-I/O `pkg/react` runtime (`caps = []`) with retained Fibers, keyed reconciliation, Hooks (`useState`, `useReducer`, `useRef`, `useEffect`, `useLayoutEffect`, `useMemo`, `useCallback`, `useId`), Context, and Zustand-style Store (`createStore`, `useStore`, `useSelector`).
  - `pkg/ui` `.arcax` component library, runtime Tailwind (`tw_parse_cached`), Flexbox `react_layout`, and `pkg/native` Apple Metal GPU renderer (`mount_app`, WKWebView, RGBA textures, CoreText, Geist variable fonts, NEON SIMD `pkg/raster`, `pkg/jsc`).
  - JSX-aware idempotent `arca fmt [--check]` and AST-based `arca lint [--json] [--deny-warnings]` (`ARCA-HOOK-001`, `ARCA-JSX-001`, `ARCA-TW-001`, `ARCA-UI-001`).
- **Self-Contained Toolchain, Cross-Platform & Go-Style CGO:**
  - Default **Cranelift** native backend (`arm64` + `x86`) with full C99-compatible struct/`ErrorUnion` `sret` ABI and payload enums — zero C/Zig required at compile time.
  - New `arca-linker` crate (`arca-ld` / `lld` driver, pure-Rust `.a` archiver, pure-Rust SHA-256 Mach-O ad-hoc signer) and `arca toolchain` (`status`, `targets`, `setup`, `build-sysroot`).
  - Prebuilt sysroot support for `aarch64-apple-darwin`, `x86_64-unknown-linux-musl`, and `aarch64-unknown-linux-musl`, with `--target=<triple>`, `--os=`, `--arch=`.
  - Go-style CGO (`ARCA_CGO=0|1`, `--cgo`, `import "C"`, `// #cgo` directives) gated behind `needs { Ffi }`.
- **Blood-Parity `std/`, Pure-Arca `std/crypto` & 90 Real `pkg/` Packages:**
  - Replaced **76 stub packages** with real working implementations and verified `arca pkg audit` **90/90 PASS** (`fail=0`).
  - New `library/std/` modules: `bits`, `enc` (Base64/URL-safe/Base32/Hex), `url`, `uuid`, `unicode`, `ws` (RFC 6455), `slot_map`, `cell`, `bytes`, `regex`, `services`.
  - Pure-Arca `library/std/crypto/`: `ct`, `sha` (SHA-1, SHA-256, Keccak-256, SHA3-256), `mac_kdf` (HMAC-SHA256, PBKDF2-HMAC-SHA256), and `chacha` (ChaCha20) — verified against official FIPS/RFC test vectors *(not independently audited; use `--cgo` under `needs { Ffi }` for audited external crypto)*.
  - New packages: `pkg/uint` (`U256`), `pkg/merkle`, `pkg/rlp` (Ethereum RLP + EIP-55), `pkg/secp256k1`, `pkg/config` (layered `.env` + TOML), `pkg/noise`.
  - Deepened flagships: `pkg/http` (chunked, cookies, CORS, `:param` Router, WS upgrade), `pkg/bsqlite` (SQLite3 binary primitives, in-memory SQL engine, CRC32 WAL replay), `pkg/tls` (RFC 8446 `hkdf_expand_label` + record sealing), `pkg/vt` (scrollback, SGR colors, `vt_diff_ansi`).
  - Agent & introspection CLI: `arca map`, `arca show`, `arca guide`, `arca pkg audit`, `.arca/store` incremental verdict cache, `AGENTS.md`, and `skills/arca/SKILL.md`.
- **Zero-Dependency Direct `.wasm` / WASI Compiler:**
  - New pure-Rust binary emitter (`crates/arca-backend/src/wasm_bin.rs`) and 1.5 KB zero-dep JS loader (`wasm_runtime.js`) supporting `--target=wasm`, `--target=wasi`, `--emit-js`/`--wasm-js`, `--bundle-html`, `--emit-wat`, and `--emit-dts`.
- **Zero-`node_modules` JS/TS/JSX Bundler & HMR Dev Server (`arca-bundler`):**
  - Fast dependency-free `crates/arca-bundler` crate exposing `arca bundle` (`-o`, `--minify`, `--sourcemap`, `--format=iife|esm`, `--jsx-factory`) with CSS extraction & Source Map v3, and `arca dev` (`[dir]`, `--port`) with instant TS/JSX transform and `/__arca_hmr` SSE live reload.
- **Release & CI Infrastructure:**
  - Cross-platform GitHub Actions CI (`ubuntu-latest`, `macos-latest`) running workspace tests, `arca pkg audit` (90/90), WASM smoke tests, and bundler E2E checks.
  - Multi-platform release matrix covering `linux-x86_64`, `linux-x86_64-musl` (static), `linux-aarch64`, `darwin-aarch64`, `darwin-x86_64`, and `windows-x86_64`, bundling `bin/arca`, `library/`, `pkg/`, docs, and `SHA256SUMS.txt`.

### Performance
- Chained reclaimable scratch arena, O(1) JSON array cursor, frame arena & zero-leak `fs_read`, and internal AppKit event filtering for `0.0%` idle CPU in Metal desktop apps.
- Double-buffered Metal layer, resize-only `drawableSize`, compact GPU buffers, and CoreText/gradient/shadow LUT caches.
- Hermetic (`PATH=""`) Cranelift release builds: `arcamotion` `0.67s` (macOS) / `0.45s` (Linux static ELF64); `forge-ade-arca` `2.01s` (macOS, `936 KB`, `44.8 MB` RSS) / `1.41s` (Linux static ELF64).

### Fixed
- Deferred named exports (`function`, `class`, `const`, `let`) to module scope in `arca-bundler` so exports are populated immediately on module load.
- Restored unconditional `output.wat` emission for `--backend=wasm` in `arca build`.
- Fixed UB-free 64-bit shifts in C99 backend (`inst_emit.rs`) and dangling aggregate `ErrorUnion` `ok` payloads in Cranelift (`cranelift_lower.rs`).
- Resolved `mem2reg` invalidation on `FieldStore`, `str_sub(start, end)` bounds in runtime Tailwind parser, dynamic `el_list` JSX children, and namespace import transitive renaming.
- Replaced nested `List<Dict<string>>` rows with flat `\x1f`-delimited strings in `pkg/bsqlite` to prevent RAII double-free.

## [0.2026.13] - 2026-12-06

First tagged multi-platform release (`v0.2026.13`), bundling the Track 1–3 language, compiler, performance, and cross-platform CI upgrades.

### Added
- **Language Ergonomics (`CR-2027.01-01`):**
  - `fn main() -> i32 ! string` and `fn main() -> void ! string` with automatic C backend `main` wrapper printing uncaught errors and returning exit code `1`.
  - Compound assignment operators (`+=`, `-=`, `*=`, `/=`) across numeric types and `+=` string concatenation.
  - Match payload destructuring for `enum` variants.
  - Backtick template literals (`` `...${expr}...` ``) with automatic primitive conversion (`i32`, `i64`, `f64`, `bool`) and zero-escape JSON literals.
  - First-class function pointer types (`fn(A, B) -> R`) in parser, typechecker, HIR/AIR, and C codegen.
- **Type Safety & Semantic Checks:**
  - Enforced `let mut` immutability checks (`E0213`) and exhaustive `enum` `match` verification (`E0214`).
  - Scoped `defer` execution on `?` early error propagation, `if` expression type propagation, `StringMap`, and safe JSON parsing.
- **Dual Backends & Toolchain:**
  - Cranelift native development backend (`--backend=cranelift`) for sub-second iteration alongside deterministic C99 (`zig cc -O3`) production builds.
  - C optimization level flags (`-O0`, `-O1`, `-O2`, `-O3`, `-Os`, `-Oz`; `-O3` default for `build`/`bench`, `-O0` default for `run`/`test`).
  - OS-conditional `[c_sources]` (`targets.macos`, `targets.linux`, `targets.windows`), `embed_dir`, TypeScript `.d.ts` emission (`--emit-dts`), and `--no-std` / WASM WAT support.
  - LSP server (`arca lsp`) with `Content-Length` stdio framing, hover, go-to-definition, and dot member completion; `arca fmt` canonical semicolon-free formatter; `--json` machine diagnostics across `check`, `ast`, `hir`, and `air`.
- **Release & CI Infrastructure:**
  - Automated multi-platform release workflow (`linux-x86_64`, `linux-aarch64`, `darwin-aarch64`, `darwin-x86_64`, `windows-x86_64`) bundling `bin/arca` + C runtime `library/` + `SHA256SUMS.txt`.
  - Release tagging automation via `scripts/release.sh`, `scripts/bump_version.sh`, `scripts/generate_changelog.sh`, and `tag-release.yml`.

### Performance
- Deterministic C codegen ordering paired with AIR `mem2reg` + DCE optimization passes and reachability pruning (`79 KB` stripped HTTP server binary, `52 ms` cached warm rebuild).
- Cached compiler probe (`cc_version.txt`) and compiled C runtime object reuse inside `$ARCA_CACHE_DIR` (`~/.arca/cache`).
- Instant monotonic nanosecond clock parity (`arca_time_ns`), `i32` fast binary ops, and thread-local circular slot buffer for integer-to-string formatting (`arca_int_to_str`).

### Fixed
- Resolved duplicate `size_t done` declaration in Linux `system_random` (`ARCA_HAVE_GETRANDOM` fallback in `library/runtime/arca_system.c`).
- Configured `ASAN_OPTIONS=detect_leaks=0` on `oracle_corpus` test binary execution so Linux AddressSanitizer + UBSan differential oracle checks pass cleanly alongside string template allocations.
- Preserved byte offsets across lexer save/restore, ensured `parse_program` error recovery always advances, and aborted `arca run` when compilation fails instead of running stale binaries.
