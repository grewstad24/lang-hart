# Hart Language & `std/core` Semantics

Hart is a self-hosted, statically typed systems language targeting native executables via MLIR (`func`, `arith`, `scf`, `llvm`), LLVM, and Cosmopolitan Libc (`cosmocc`). The `std/core` library is embedded directly in the compiler binary and provides core types (`Bool`, `String`, `DynamicString`, `Integer`, `Slice[T]`, `MutSlice[T]`, `Vec[T]`, `MutVec[T]`, `Error[E]`, `Result[T, E]`, `Option[T]`, `Layout`, `TypeInfo`, `Logger`, `Fs`, `Heap`, `default_logger`, `fs::default_fs`, `heap::default_heap`, and core operations).

## Documentation Index

| Topic | Description | Tests |
| :--- | :--- | :--- |
| [Types & Casting](types_and_casting/README.md) | Primitives, atoms, pointers (`.&` / `.&mut`), arrays, slices, structs, unions (`or`), mutability, coercions, and `Cast!` | [tests](types_and_casting/tests/) |
| [Control Flow](control_flow/README.md) | Blocks & `yield`, `if`, `match`, loops (`repeat`, `for`, `while`, `until`), `break`, `continue`, `return`, `defer`, and error-discarding rules | [tests](control_flow/tests/) |
| [Functions & Intrinsics](functions_and_intrinsics/README.md) | `fun`, `fun ... from`, `Main` entry point, generics (`[...]`), UFCS, captured `@variables`, and `PascalCase!` intrinsics | [tests](functions_and_intrinsics/tests/) |
| [Modules & Namespaces](modules_and_namespaces/README.md) | Directory discovery, `mod`, `use`, `pub { ... }` visibility, `::` access, and built-in `core` namespaces | [tests](modules_and_namespaces/tests/) |
| [Escape Analysis](escape_analysis/README.md) | Compile-time stack pointer escape rules across returns, aliases, aggregates, casts, and out-parameters | [tests](escape_analysis/tests/) |
| [`std/core` Reference](stdcore/README.md) | `@logger`/`@fs`/`@heap`, `TypeInfo`, error handling, pretty-printing, logging, `Fill`/`FillSlice`, heap memory, math, and file I/O | [tests](stdcore/tests/) |
| [Style Guide](../style/README.md) | Default formatting, naming, and idiomatic conventions | — |

## Lexical Structure & Operators

- **Comments**: Line comments begin with `#` and run to the end of the line.
- **Integer Literals**: Decimal integer literals, including negative literals (e.g. `42`, `0`, `-6`). There is no unary prefix `-` operator on arbitrary expressions; negate expressions with `0 - x`.
- **String Literals**: Double-quoted UTF-8 byte sequences (`"hello\n"`) supporting escapes `\0`, `\n`, `\r`, `\t`, `\\`, `\"`, and `\u{...}` (1–6 hex digits). String literals have type `String` (`{ ptr u8.&, len usize }`) and are null-terminated in memory.
- **Atoms (Symbols)**: Prefixed with `:` followed by `[a-zA-Z_][a-zA-Z0-9_]*` (e.g. `:none`, `:true`, `:false`, `:error`).
- **No Tuples**: Positional tuples (`.(a, b)` / `(A, B)`) have been removed. Use structs (`.{ a x, b y }`) or heterogeneous arrays (`.[a, b]`) instead.
- **Positional Declarations & Newline Separators**: Top-level `type`, `const`, and `fun` declarations are positional (no `=` or `->` separators). Newlines can replace commas in parameter lists, call arguments, arrays, structs, and generic lists.
- **Operator Grouping & Chaining**: Hart has **no operator precedence** between binary/comparison operators (`*`, `/`, `%`, `+`, `-`, `==`, `!=`, `<`, `<=`, `>`, `>=`):
  - **Same operator chaining** is allowed left-to-right (e.g. `a + b + c`, `a * b * c`).
  - **Mixing different operators** without parentheses is a compile error (e.g. write `(a * b) + c`, `(a + b) - c`, or `(a + 1) == b`).
  - **Postfix** (`expr(args)`, `expr(args)[T]`, `expr[i]`, `expr.*`, `expr.&`, `expr.&mut`, `expr.field`, `expr.Cast!()[T]`) binds directly to primary expressions.
  - **Assignment / Binding** (`=`, `+=`, `-=`, `*=`, `/=`) is expression/statement-level and evaluates to `:none`.

## CLI, `build.toml`, & Incremental Builds

The project root is a self-hosted Hart repository producing `build/hart` via MLIR, LLVM, and Cosmopolitan Libc. The original Rust compiler is kept in `bootstrap/` for cold-bootstrapping only.

```sh
just bootstrap   # cold-bootstrap build/hart from bootstrap/
just build       # rebuild build/hart using build/hart
just install     # copy build/hart to ~/.local/bin/hart
just test        # run tree-sitter grammar tests + self-host & regression tests
```

Direct CLI commands supported by `build/hart`:

```sh
hart build [build.toml]
hart check [build.toml]
hart run [build.toml]
hart fmt [--check] [files_or_dirs...]
hart version
```

All build configuration lives in a headerless flat `build.toml` (no `[section]` headers):

```toml
binary = "hart"
output_dir = "build"
profile = "debug"      # "debug" (default target = "native") or "release" (default target = "both")
target = "native"      # optional override: "native", "x86_64", "aarch64", or "both" (APE)
sources = ["src", "std/provisional"]
precomp = ["precomp"]
```

### Coarse-Grained Incremental Compilation

The compiler caches aggressively without affecting release runtime performance:

- **Project fast path (`<output_dir>/cache/check.fp` and `build.<target>.fp`)**: Both debug and release builds hash raw source contents, `build.toml` settings, and file paths. If nothing changed and the output binary exists, `hart check` and `hart build` return immediately without parsing, type-checking, lowering, or linking.
- **Per-file debug object cache (`<output_dir>/cache/obj.<arch>/`)**: Debug builds emit one cached `.o` per source file keyed by `(file_content_hash, global_interface_hash, triple)`. Editing a function body only recompiles that single file; changing a signature, type, `const`, `use`, or `extern` invalidates all `.o` files safely.
- **Whole-program release builds**: Release builds keep monolithic whole-program `.o` compilation so LLVM retains full cross-file inlining and optimization with zero runtime penalty.

### Repository Layout

| Path | Contents |
| :--- | :--- |
| `src/` | Self-hosted Hart compiler (`ast`, `token`, `parser`, `sema`, `format`, `fmt`, `cache`, `codegen`, `config`, `driver`, `main`) |
| `std/core/` | Core standard library (`error`, `fs`, `libc-os-fs`, `heap`, `libc-os-heap`, `log`, `stdout-logger`, `json-logger`, `no-logger`, `math`, `misc`, `pretty`, `text`) |
| `std/provisional/` | Provisional libraries (`arena`, `ascii`, `cstr`, `dir`, `hash`, `json`, `llvm`, `mlir`, `path`, `process`, `toml`) |
| `precomp/` | Static MLIR/LLVM archives and C ABI shims for self-hosting |
| `bootstrap/` | Bootstrap Rust compiler and legacy Rust test suite (`bootstrap/tests/`) |
| `tests/selfhost/` | Self-host reproducibility (`Stage 2 == Stage 3`) and regression tests |
| `tree-sitter-hart/` | Tree-sitter grammar and corpus tests |
| `editors/zed/` | Zed editor extension and compiled WASM grammar |
| `docs/` | Language specification and topic examples |
