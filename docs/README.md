# Hart Language & `std/core` Semantics

Hart is a statically typed, compiled systems language targeting native executables via LLVM and Cosmopolitan Libc (`cosmocc`). The `std/core` library provides core types (`Bool`, `String`, `Integer`, `Slice[T]`, `Vec[T]`, `Error[E]`, `Result[T, E]`, `TypeInfo`, `Logger`, `Fs`, `Heap`, `default_logger`, `default_fs`, `default_heap`, and core operations in `std/core/` which are automatically discovered by the compiler.

## Documentation Index

| Topic | Description | Tests |
| :--- | :--- | :--- |
| [Types & Casting](types_and_casting/README.md) | Primitives, atoms, pointers (`.&` / `.&mut`), arrays, slices, structs, tuples, unions (`or`), mutability, coercions, and `as` casts | [tests](types_and_casting/tests/) |
| [Control Flow](control_flow/README.md) | Blocks & `yield`, `if`, `match`, loops (`repeat`, `for`, `while`, `until`), `break`, `continue`, `return`, `defer`, and error-discarding rules | [tests](control_flow/tests/) |
| [Functions & Intrinsics](functions_and_intrinsics/README.md) | `fun`, `fun ... from`, `Main` entry point, generics (`[...]`), UFCS, captured `@variables`, and `@` / `!` intrinsics | [tests](functions_and_intrinsics/tests/) |
| [Modules & Namespaces](modules_and_namespaces/README.md) | Directory discovery, `mod`, `use`, `pub use`, `pub { ... }` visibility, `::` access, and `std/core` namespaces | [tests](modules_and_namespaces/tests/) |
| [Escape Analysis](escape_analysis/README.md) | Compile-time stack pointer escape rules across returns, aliases, aggregates, casts, and out-parameters | [tests](escape_analysis/tests/) |
| [`std/core` Reference](stdcore/README.md) | `Impl`, `default_impl`, `TypeInfo` reflection, error handling, pretty-printing, logging, heap memory, math, and file I/O | [tests](stdcore/tests/) |
| [Style Guide](../style/README.md) | Default formatting, naming, and idiomatic conventions | — |

## Lexical Structure & Operators

- **Comments**: Line comments begin with `#` and run to the end of the line.
- **Integer Literals**: Decimal integer literals, including negative literals (e.g. `42`, `0`, `-6`). There is no unary prefix `-` operator on arbitrary expressions; negate expressions with `0 - x`.
- **String Literals**: Double-quoted UTF-8 byte sequences (`"hello\n"`) supporting escapes `\0`, `\n`, `\r`, `\t`, `\\`, `\"`, and `\u{...}` (1–6 hex digits). String literals have type `String` (`{ ptr u8.&, len usize }`) and are null-terminated in memory.
- **Atoms (Symbols)**: Prefixed with `:` (or `.`) followed by `[a-zA-Z_][a-zA-Z0-9_]*` (e.g. `:none`, `:true`, `:false`, `:error`).
- **Positional Declarations & Newline Separators**: Top-level `type`, `const`, and `fun` declarations are positional (no `=` or `->` separators). Newlines can replace commas in parameter lists, call arguments, arrays, structs, tuples, and generic lists.
- **Operator Grouping & Chaining**: Hart has **no operator precedence** between binary/comparison operators (`*`, `/`, `%`, `+`, `-`, `==`, `!=`, `<`, `<=`, `>`, `>=`):
  - **Same operator chaining** is allowed left-to-right (e.g. `a + b + c`, `a * b * c`).
  - **Mixing different operators** without parentheses is a compile error (e.g. write `(a * b) + c`, `(a + b) - c`, or `(a + 1) == b`).
  - **Postfix** (`expr(args)`, `expr[T](args)`, `expr[i]`, `expr.*`, `expr.&`, `expr.&mut`, `expr.field`, `expr.0`, `expr as Type`) binds directly to primary expressions.
  - **Assignment / Binding** (`=`, `+=`, `-=`, `*=`, `/=`) is expression/statement-level and evaluates to `:none`.

## CLI & Running Integration Tests

```sh
hart build <project-directory>
hart lsp
```

All integration tests live beside their topic documentation under `docs/<topic>/tests/` and are executed by `tests/testing/main.rs`:

```sh
cargo test
```
