---
name: arca
description: Write, inspect, test, and audit Arca code and packages. Use when working with `.arca` / `.arcax` files, `arca.toml`, `pkg/`, or the `arca` CLI.
---

# Arca

TypeScript-native, capability-safe systems language with C/Rust-class zero-GC speed across Shell, Desktop, and Web (WASM) plus built-in TS/JSX tooling.

## Syntax Quick Reference (TS-Native Canonical)

- **Functions:** `function add(a: i32, b: i32): i32 { return a + b }`
- **Mutability:** `const x = 1` (immutable, `E0213`), `let y = 2` (mutable; `++`, `--`, `+=`, `-=`, `*=`, `/=`)
- **Classes & Interfaces:** `class User implements Show { readonly id: i64; show(): string { return `${this.id}` } }`
- **Types:** `i32`, `i64`, `u8`, `u32`, `u64`, `f32`, `f64` (`number`), `boolean`, `string`, `T | null`, `T[]`, `T ! E`
- **Control Flow:** `for (let i = 0; i < n; i++)`, `for (const x of xs)`, `switch (x) { case 1: ... default: ... }`, `===`, `!==`, `null`
- **Output & Capabilities:** `console.log(`hello ${name}`)`, `@needs(Fs)`, `provide { MemFs } { ... }`
- *(Legacy `fn ... ->`, `let mut`, `struct`/`extend`, `self`, `none` remain accepted for backwards compatibility; upgrade files with `arca fmt --migrate-ts <path>`.)*

## CLI Quick Reference

| Task | Command |
|---|---|
| Inspect symbols & docs | `arca map [PATH] [--sig] [--docs] [--kind fn\|struct\|enum\|cap] [--json]` |
| Inspect one symbol | `arca show <SYMBOL> [--json]` |
| Built-in reference | `arca guide [list\|language\|std\|packages\|caps\|effects\|testing]` |
| Typecheck | `arca check [--json] <FILE>` |
| Build & Run | `arca build [--backend=cranelift\|c\|wasm] [-O0..-O3] <FILE>` / `arca run <FILE>` |
| Bundle & Dev (TS/JSX) | `arca bundle [--minify] [--sourcemap] <ENTRY>` / `arca dev [DIR]` |
| Format & Migrate | `arca fmt [--check] [--migrate-ts] <PATH>` |
| Test | `arca test [TARGET] [--filter NAME] [--seed N] [--trials N] [--replay TOKEN]` |
| Packages & Caps | `arca pkg <add\|remove\|update\|lock\|why\|info\|audit> [--json]` |

## Capability Security

Pure / sans-I/O packages declare `caps = []` in `arca.toml`.
Host capabilities (`Fs`, `Net`, `Process`, `Env`, `Stdio`, `Tty`, `Clock`, `Random`, `Db`, `Scheduler`, `Ffi`) must be explicitly granted to direct dependencies and via `[[grant]]` for transitive dependencies. Run `arca pkg audit` to verify.
