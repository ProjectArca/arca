# Arca

Agent-first, multi-purpose systems programming language with dual backends (Cranelift + C99), compile-time capability security, and sans-I/O first-party packages.

## Route

- **Write Arca (syntax, CLI, stdlib, `pkg/`):** [skills/arca/SKILL.md](skills/arca/SKILL.md)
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
arca test                           # fast test loop
```

## Invariants

- **Sans-I/O by default:** Pure libraries declare `caps = []` in `arca.toml`. Host access (`Fs`, `Net`, `Process`, `Env`, `Stdio`, `Clock`, `Random`, `Db`, `Scheduler`, `Ffi`) is isolated to adapter packages.
- **Explicit capability grants:** Direct deps must declare required `caps`; transitive deps requiring host access must be approved via `[[grant]]` in `arca.toml`.
- **Verify every wave:** Run `cargo test --workspace` before committing.
