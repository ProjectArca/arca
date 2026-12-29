# Arca Language & Compiler Specification (TS-Native Systems Baseline)

## 1. Active Syntax Overview

Arca uses **TypeScript-native syntax** compiled ahead-of-time via AIR (`Source -> Lexer -> Parser -> AST -> HIR -> AIR -> Cranelift | C99 | WASM`).

- **Types**: `i8`..`i64`, `u8`..`u64`, `f32`, `f64` (`number`), `boolean` (`bool`), `string`, `void`, `null`, `T | null`, arrays (`T[]` / `List<T>`), error unions (`T ! E`), user-defined `class` / `struct`, `interface`, and `enum`.
- **Bindings**: `const x = 1` (immutable, `E0213` on reassignment), `let y = 2` (mutable; `++`, `--`, `+=`, `-=`, `*=`, `/=`). *(Legacy `let mut` remains accepted for backwards compatibility.)*
- **Functions**: `function name(a: i32, b: string): i32 { ... }` and arrow closures `(x) => x + 1`. *(Legacy `fn name(...) -> R` remains accepted.)*
- **Control Flow**:
  - `if (cond) { ... } else { ... }` (parentheses optional; expression-oriented)
  - `while (cond) { ... }`, `for (let i = 0; i < 10; i++) { ... }`, `for (const item of list) { ... }`, `loop { ... break }`
  - `switch (expr) { case 1: ... break; default: ... }` and `match expr { Pattern => ..., _ => ... }`
  - Strict equality `===` / `!==` (compiled to typed equality checks)
- **Classes, Interfaces & Methods**:
  - `interface Show { show(): string }`
  - `class User implements Show { readonly id: i64; name: string; show(): string { return this.name } }`
  - Legacy `struct` / `extend` / `capability` / `self` remain accepted for compatibility; `arca fmt --migrate-ts` upgrades files automatically.
- **Capabilities & Effects**: `@needs(Fs, Net)` (or `needs { Fs, Net }`) with lexical substitution via `provide { MemFs } { ... }`.
- **Error Handling & Cleanup**: `T ! E` checked error unions with `?` propagation and `fail`, `try { ... } catch e { ... }`, `throw expr`, `defer expr`.
- **Output & Concurrency**: `console.log(...)` / `println(...)`, `spawn` / `fork` / `race`, `Channel`, `import { ... } from "std/..."`.
- **Inline Tests**: `test "name" { ... }`.

## 2. AIR (Arca Intermediate Representation)

Defined in `crates/arca-air/src/nodes.rs`. AIR is an SSA-style CFG IR with basic blocks (`BasicBlock`) and explicit terminators.

### Values (`AirValue`)
- `ConstInt(i64)`
- `ConstFloat(f64)`
- `ConstBool(bool)`
- `ConstString(String)`
- `Register(RegisterId)`

### Instructions (`AirInstruction`)
- `Alloca { target, ty }` — allocate a local stack slot
- `Load { target, ptr, ty }` — load value from slot/pointer
- `Store { ptr, val }` — store value into slot/pointer
- `Binary { target, op, left, right }` — binary arithmetic, comparison, or logical operation (`BinaryOp`)
- `Call { target, fn_name, args }` — direct, inline intrinsic, or runtime function call
- `StructInit { target, struct_name, fields }` — construct a struct/class value
- `FieldLoad { target, object, field }` — read a field
- `Ref { target, source }` — take reference to a register/slot
- `Deref { target, ptr }` — dereference pointer register

### Terminators (`AirTerminator`)
- `Br(BlockId)` — unconditional branch
- `CondBr { cond, then_block, else_block }` — conditional branch
- `Ret(Option<AirValue>)` — return from function
- `Unreachable` — unreachable control-flow marker

## 3. Core RFCs

- **RFC-0005 (Capabilities & Polymorphism)**: Implemented in `crates/arca-capabilities`. Supports `interface`/`capability` declarations, `implements` conformance checks, and vtable/dispatch generation for polymorphic calls.
- **RFC-0009 (First-Class C FFI)**: Implemented in `crates/arca-ffi`. Resolves C ABI primitive sizes, struct alignment/padding, and `extern function` / Go-style CGO declarations.
- **RFC-0010 (Work-Stealing Concurrency)**: Implemented in `crates/arca-rt` and `library/concurrency/` (`scheduler.c`, `channel.c`, `actor.c`). Provides `spawn` tasks on a work-stealing deque scheduler, typed channels, and cancellation tokens.

## 4. Crate Dependency DAG (Verified Acyclic)

- **L0**: `arca-ast`, `arca-diagnostics`
- **L1**: `arca-lexer`, `arca-parser`, `arca-hir`, `arca-modules`
- **L2**: `arca-typechecker`, `arca-capabilities`, `arca-borrowck`
- **L3**: `arca-air`, `arca-ffi`
- **L4**: `arca-backend`, `arca-rt`, `arca-stdlib`
- **L5**: `arca-cli`, `arca-fmt`, `arca-lsp`, `arca-pkg`
