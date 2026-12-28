# Hart Language & `std/core` Semantics

Hart is a statically typed, compiled systems language targeting native executables via LLVM and Cosmopolitan Libc (`cosmocc`). The `std` library is compiled directly into the compiler and provides core types (`Bool`, `String`, `DynamicString`, `Integer`, `Slice[T]`, `MutSlice[T]`, `Vec[T]`, `MutVec[T]`, `Error[E]`, `Result[T, E]`, `Option[T]`, `Layout`, `TypeInfo`, `Logger`, `Fs`, `Heap`, `default_logger`, `fs::default_fs`, `heap::default_heap`, and core operations).

## Documentation Index

| Topic | Description | Tests |
| :--- | :--- | :--- |
| [Types & Casting](types_and_casting/README.md) | Primitives, atoms, pointers (`.&` / `.&mut`), arrays, slices, structs, tuples, unions (`or`), mutability, coercions, and `Cast!` casts | [tests](types_and_casting/tests/) |
| [Control Flow](control_flow/README.md) | Blocks & `yield`, `if`, `match`, loops (`repeat`, `for`, `while`, `until`), `break`, `continue`, `return`, `defer`, and error-discarding rules | [tests](control_flow/tests/) |
| [Functions & Intrinsics](functions_and_intrinsics/README.md) | `fun`, `fun ... from`, `Main` entry point, generics (`[...]`), UFCS, captured `@variables`, and `PascalCase!` intrinsics | [tests](functions_and_intrinsics/tests/) |
| [Modules & Namespaces](modules_and_namespaces/README.md) | Directory discovery, `mod`, `use`, `pub { ... }` visibility, `::` access, and built-in `std` namespaces | [tests](modules_and_namespaces/tests/) |
| [Escape Analysis](escape_analysis/README.md) | Compile-time stack pointer escape rules across returns, aliases, aggregates, casts, and out-parameters | [tests](escape_analysis/tests/) |
| [`std/core` Reference](stdcore/README.md) | `@logger`/`@fs`/`@heap`, `TypeInfo`, error handling, pretty-printing, logging, `Fill`/`FillSlice`, heap memory, math, and file I/O | [tests](stdcore/tests/) |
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
  - **Postfix** (`expr(args)`, `expr(args)[T]`, `expr[i]`, `expr.*`, `expr.&`, `expr.&mut`, `expr.field`, `expr.0`, `expr.Cast!()[T]`) binds directly to primary expressions.
  - **Assignment / Binding** (`=`, `+=`, `-=`, `*=`, `/=`) is expression/statement-level and evaluates to `:none`.

## CLI, `build.toml`, & Running Integration Tests

```sh
hart build [project-dir|build.toml]
hart lsp
```

All build configuration lives in a headerless flat `build.toml` (no `[section]` headers), e.g.:

```toml
profile = "debug"      # "debug" (DWARF info, fast build) or "release" (LTO, stripped)
target = "native"      # "native", "x86_64", "aarch64", or "both" (APE)
output = "."
binary = "main"
sources = ["."]
```

Incremental state (`.hart-h` headers, per-function `.sema`/`.o`/`.bc` caches) is stored in `build/` inside the project directory.

All integration tests live beside their topic documentation under `docs/<topic>/tests/` and are executed by `tests/testing/main.rs`:

```sh
cargo test
```
