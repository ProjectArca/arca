# Arca

TypeScript-native, multi-purpose systems programming language with zero-GC C/Rust-class speed, multi-target compilation (Cranelift + C99 + WASM), built-in TS/JSX tooling, compile-time capability security, and sans-I/O first-party packages.

## Route

- **Write Arca (TS-native syntax, CLI, stdlib, `pkg/`):** [skills/arca/SKILL.md](skills/arca/SKILL.md)
- **Master Wave Plan:** [docs/blood_parity_plan.md](docs/blood_parity_plan.md)
- **Language Spec:** [docs/spec.md](docs/spec.md)
- **First-Party Packages:** [pkg/README.md](pkg/README.md)

## Agent Workflow

Query live symbols and guides instead of grepping large docs:

```sh
arca map library/std --sig --docs   # list live stdlib signatures
arca map pkg/ --sig                 # list first-party package APIs
arca show <symbol>                  # inspect one symbol + docs
arca guide list                     # built-in concise reference
arca pkg audit                      # verify direct & transitive host capabilities
arca check --json src/main.arca     # structured diagnostics
arca fmt --migrate-ts <path>        # migrate legacy Arca syntax to TS-native
arca test                           # fast test loop
```

## Invariants

- **TS-native canonical syntax:** Prefer `function f(x: i32): i32`, `const` (immutable) vs `let` (mutable), `class`/`interface`/`this`, `for (let i = 0; i < n; i++)`, `===`/`!==`, `null`, `console.log`, and `@needs(...)` in new code. Legacy `fn`/`let mut`/`->`/`struct`/`extend` remain accepted for backwards compatibility.
- **Sans-I/O by default:** Pure libraries declare `caps = []` in `arca.toml`. Host access (`Fs`, `Net`, `Process`, `Env`, `Stdio`, `Tty`, `Clock`, `Random`, `Db`, `Scheduler`, `Ffi`) is isolated to adapter packages.
- **Explicit capability grants:** Direct deps must declare required `caps`; transitive deps requiring host access must be approved via `[[grant]]` in `arca.toml`.
- **Verify every wave:** Run `cargo test --workspace` before committing.
