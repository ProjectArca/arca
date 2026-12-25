---
name: arca
description: Write, inspect, test, and audit Arca code and packages. Use when working with `.arca` files, `arca.toml`, `pkg/`, or the `arca` CLI.
---

# Arca

Fast, capability-safe systems language for coding agents and production services.

## CLI Quick Reference

| Task | Command |
|---|---|
| Inspect symbols & docs | `arca map [PATH] [--sig] [--docs] [--kind fn\|struct\|enum\|cap] [--json]` |
| Inspect one symbol | `arca show <SYMBOL> [--json]` |
| Built-in reference | `arca guide [list\|language\|std\|packages\|caps\|effects\|testing]` |
| Typecheck | `arca check [--json] <FILE>` |
| Build & Run | `arca build [-O0..-O3] <FILE>` / `arca run <FILE>` |
| Test | `arca test [TARGET] [--filter NAME] [--seed N] [--trials N] [--replay TOKEN]` |
| Packages & Caps | `arca pkg <add\|remove\|update\|lock\|why\|info\|audit> [--json]` |

## Capability Security

Pure / sans-I/O packages declare `caps = []` in `arca.toml`.
Host capabilities (`Fs`, `Net`, `Process`, `Env`, `Stdio`, `Tty`, `Clock`, `Random`, `Db`, `Scheduler`, `Ffi`) must be explicitly granted to direct dependencies and via `[[grant]]` for transitive dependencies. Run `arca pkg audit` to verify.
