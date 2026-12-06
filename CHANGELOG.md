# Changelog

All notable changes to the **Arca** programming language compiler, runtime, and standard libraries are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and releases use `v0.YYYY.MM` / SemVer tags synchronized with `ARCA_VERSION` in `crates/arca-cli/src/toolchain.rs`.

## [Unreleased]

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
