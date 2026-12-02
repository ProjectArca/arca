# Arca Language & Compiler Specification (v0.3.2 Baseline)

## 1. Active Syntax Overview

Arca uses TypeScript-inspired syntax compiled statically to C via AIR (`Source -> Lexer -> Parser -> AST -> HIR -> AIR -> C -> Clang/GCC`).

- **Types**: `i32`, `i64`, `f64`, `bool`, `string`, `void`, arrays (`[T]`), `Option<T>`, `Result<T, E>`, user-defined `struct` and `enum`.
- **Bindings**: `let x = ...;`, `let mut x: i32 = ...;`, `const C = ...;`.
- **Functions**: `fn name(a: i32, b: string) -> i32 { ... }`
- **Control Flow**:
  - `if cond { ... } else { ... }` (expression-oriented)
  - `while cond { ... }`, `for i in 0..10 { ... }`, `foreach item in list { ... }`, `loop { ... break; }`
  - `match expr { Pattern => ..., _ => ... }`
- **Structs, Enums & Methods**: `struct Foo { x: i32 }`, `enum Bar { A, B(i32) }`, `extend Foo { fn method(self) -> i32 { ... } }`, `impl Cap for Foo { ... }`.
- **Error Handling & Cleanup**: `try { ... } catch e { ... }`, `throw expr`, `defer expr`.
- **Concurrency & Modules**: `spawn fn_or_block`, channels (`Channel`), `import { ... } from "std/..."` or `"./mod"`.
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
- `Call { target, fn_name, args }` — direct or runtime/builtin function call
- `StructInit { target, struct_name, fields }` — construct a struct value
- `FieldLoad { target, object, field }` — read a struct field
- `Ref { target, source }` — take reference to a register/slot
- `Deref { target, ptr }` — dereference pointer register

### Terminators (`AirTerminator`)
- `Br(BlockId)` — unconditional branch
- `CondBr { cond, then_block, else_block }` — conditional branch
- `Ret(Option<AirValue>)` — return from function
- `Unreachable` — unreachable control-flow marker

## 3. Core RFCs

- **RFC-0005 (Capabilities & Polymorphism)**: Implemented in `crates/arca-capabilities`. Supports `capability` declarations, `impl Cap for Type` conformance checks, and vtable/dispatch generation for polymorphic calls.
- **RFC-0009 (First-Class C FFI)**: Implemented in `crates/arca-ffi`. Resolves C ABI primitive sizes, struct alignment/padding, and `extern fn` / C header declarations directly into C backend calls.
- **RFC-0010 (Work-Stealing Concurrency)**: Implemented in `crates/arca-rt` and `library/concurrency/` (`scheduler.c`, `channel.c`, `actor.c`). Provides `spawn` tasks on a work-stealing deque scheduler, typed channels, and cancellation tokens.

## 4. Crate Dependency DAG (Verified Acyclic)

- **L0**: `arca-ast`, `arca-diagnostics`
- **L1**: `arca-lexer`, `arca-parser`, `arca-hir`, `arca-modules`
- **L2**: `arca-typechecker`, `arca-capabilities`, `arca-borrowck`
- **L3**: `arca-air`, `arca-ffi`
- **L4**: `arca-backend`, `arca-rt`, `arca-stdlib`
- **L5**: `arca-cli`, `arca-fmt`, `arca-lsp`, `arca-pkg`
