# Arca Blood-Parity Master Wave Plan

**Goal:** Evolve Arca into a Blood-class, agent-first, multi-purpose systems language with capability-audited packages, agent-native CLI inspection, compile-time effect/service substitution, property-based testing, `@derive` code generation, and a batteries-included sans-I/O `pkg/` ecosystem.

---

## Wave 1: Package & Capability Security System (`arca-modules`, `arca-pkg`, `arca-capabilities`, `arca-cli`)
- **Host Capability Model (`arca-capabilities`):**
  - Define canonical `HostCap` enum: `Fs`, `Net`, `Process`, `Env`, `Stdio`, `Tty`, `Clock`, `Random`, `Db`, `Scheduler`, `Ffi`.
  - Implement `PackageCapPolicy` and transitive `CapabilityGraph` verifier:
    - Packages declare `caps = [...]` and `test_caps = [...]` (empty `[]` = pure / sans-I/O).
    - Direct dependencies declare allowed `caps` and `allow_ffi`.
    - Transitive dependencies requiring host access must be explicitly approved via `[[grant]]` (`via = ["dep", "transitive"]`, `caps = [...]`, `allow_ffi = bool`).
    - Reject ungranted capabilities with structured diagnostics (`E0901` ungranted direct cap, `E0902` ungranted transitive cap, `E0903` ungranted FFI).
- **Manifest & `arca pkg` CLI (`arca-modules`, `arca-pkg`, `arca-cli`):**
  - Extend `arca.toml` (`PackageManifest`) with `caps`, `test_caps`, `entry`, `toolchain`, `test_dependencies`, `[[grant]]`, and structured `DependencySpec` (`.Arca` first-party monorepo `pkg/`, `.Path`, `.Git` with `tag`/`branch`/`rev`/`path`, plus `caps` and `allow_ffi`).
  - Extend `arca.lock` (`Lockfile`) with source kind, resolved ref/path, and granted `caps`.
  - Add `arca pkg <add|remove|update|lock|why|info|audit>` subcommand (`audit` verifies the full capability graph & prints missing grants).
  - Full unit test suite for manifest parsing, lockfile roundtrip, and capability graph enforcement.

## Wave 2: Agent-First CLI & DX (`arca-cli`, `AGENTS.md`, `SKILL.md`)
- **`arca map <path|glob> [--sig] [--docs] [--kind fn|struct|enum|cap] [--json]`:**
  - Walks `.arca` files (or `library/` / `pkg/`), parses AST, and emits compact symbol outlines with signatures and doc comments.
- **`arca show <symbol> [--docs] [--sig] [--json]`:**
  - Locates and prints a single symbol's signature, doc comments, and source location across the workspace, `library/`, and `pkg/`.
- **`arca guide [topic|list]`:**
  - Built-in concise agent reference (`language`, `std`, `packages`, `caps`, `effects`, `testing`).
- **Agent Docs:**
  - Create root `AGENTS.md` and `skills/arca/SKILL.md` documenting Arca's canonical syntax, CLI, `std`, `pkg/`, and capability rules.

## Wave 3: Language Effects & Compile-Time Service Substitution (`arca-lexer`, `arca-ast`, `arca-parser`, `arca-hir`, `arca-typechecker`, `arca-capabilities`)
- **`needs { Service }` on function signatures** (parsed, lowered to HIR, and checked in typechecker/capability checker).
- **`provide { Layer } { ... }` scoped service-binding blocks** (parsed, lowered to HIR, and validated against package `caps`).
- **Stdlib Service Contracts:** Define `library/std/services.arca` with `Fs`, `MemFs`, `Clock`, `MockClock`, `Stdio`, `Env` service/layer conventions for deterministic sans-I/O testing.

## Wave 4: Property Testing & `@derive` Code Generation (`arca-ast`, `arca-parser`, `arca-hir`, `arca-cli`)
- **`@derive(...)` attribute support** in AST/parser/HIR (`@derive(Json, Eq, Show)`), generating canonical helper methods during HIR lowering.
- **Property-based test runner enhancements** (`arca test --seed N --trials N --replay TOKEN`) with deterministic PRNG, shrinking, and compact piped output.

## Wave 5: First-Party Sans-I/O `pkg/` Ecosystem (`pkg/`)
- Create `pkg/README.md` and workspace-integrated first-party packages, each with `arca.toml` (`caps = []` for pure cores) and tests:
  - `pkg/verify` — property testing & shrinking helpers (`caps = []`)
  - `pkg/jsonrpc` — JSON-RPC 2.0 pure message/framing core (`caps = []`)
  - `pkg/mcp` — pure sans-I/O Model Context Protocol server core (`caps = []`, depends on `jsonrpc`)
  - `pkg/csv` — CSV/TSV parser & writer (`caps = []`)
  - `pkg/toml` — TOML parser/formatter (`caps = []`)
  - `pkg/semver` — SemVer parser & constraint matcher (`caps = []`)
  - `pkg/http` — HTTP/1.1 request/response/router core (`caps = []`)

## Verification & Commit Cadence
- Every wave ends with `cargo test --workspace` passing and a clean, atomic git commit.
