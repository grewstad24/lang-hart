# Hart Style Guide (Default Conventions)

This guide defines the default conventions for writing idiomatic Hart code where the language allows multiple equivalent forms.

---

## 1. Formatting & Layout

- **Indentation**: 6 spaces in source files (matching `.editorconfig`); `Print` formats runtime output with 2-space soft tabs by default (`default_print_cfg`), or single-line with `.{ oneline = :true }`.
- **Newlines stand in for commas everywhere**:
  - Multi-line parameter lists, call arguments, arrays, structs, tuples, and generic parameter/argument lists omit trailing commas and separate items with newlines.
  - Single-line structs and arrays use `, ` between items:
    ```hart
    point = .{ x 1, y 2 }
    mixed = .[1, "two"]
    nums = .[1, 2, 3]
    ```
- **Forced type inference for `const` and locals**: `x = expr`, `mut y = expr`, and `const z expr` always infer their type from `expr` (use `Cast(expr)[Type]` or `expr.Cast()[Type]` when a specific type is needed).
  - `=` declares and assigns variables (`x = 1`, `mut y = 2`, `y = 3`). Local variables are always type-inferred.
  - Prefer compound assignments (`+=`, `-=`, `*=`, `/=`) over repeating the target:
    ```hart
    count += 1
    ```
  - `==` is equality comparison.
- **Positional top-level declarations** (`type`, `const`, `fun` do not use `=`):
  ```hart
  pub { ErrorWithReason, stdin, Add }
  type ErrorWithReason [T] (:error, T)
  const stdin Cast(.{ file_handle Cast(0)[usize].Cast()[opaque.&], impl_id Cast(1936941392)[u32] })[File]
  fun Add (a s64, b s64) s64 { a + b }
  ```

## 2. Naming

| Construct | Convention | Examples |
| :--- | :--- | :--- |
| Types, Type Aliases & Type Params | `PascalCase` | `Context`, `Slice[T]`, `IoError`, `LogLevel` |
| `pub fun` / `fun` (incl. `Main`) | `PascalCase` | `Main`, `Must`, `HeapAlloc`, `StdPrinter`, `ReadFile` |
| `pub fun` / `fun ... from "c_sym"` | `PascalCase` (`from` C ABI) | `pub fun Malloc (size usize) opaque.&mut from "malloc"` |
| `pub const` / `const` | `snake_case` | `default_context`, `stdin`, `default_buffer_size` |
| Locals, Params, Fields | `snake_case` | `log_level`, `curr_ptr`, `field_count` |
| Atoms (Symbols) | `:snake_case` | `:none`, `:true`, `:false`, `:permission_denied` |
| Captured Variables | `@snake_case` | `@ctx`, `@src`, `@offset` |
| Modules & Namespaces | `snake_case` | `std`, `std::libc`, `memory` |

### Function Naming Rule

- **Cheap, pure, or getter-like functions** (close to a lookup or trivial computation in cost, with no side effects) are **named with nouns**:
  - Examples: `EmptyVec()`, `Min(a, b)`, `Max(a, b)`, `Abs(x)`, `PtrDiffBytes(a, b)`.
- **Expensive, side-effecting, or non-trivial functions** (I/O, heap allocation, mutation, or multi-step work) are **named with verbs/procedures**:
  - Examples: `ReadFile(path)`, `ReadAll(file)`, `NulTerminate(s)`, `HeapAlloc(size)`, `Log(msg)`, `Print(x, default_print_cfg)`.

## 3. Functions, Visibility, Generics & Captured Variables

- **Visibility uses an explicit `pub` modifier** (private by default):
  - **Public:** `pub type`, `pub const`, `pub use`, `pub fun`
  - **Private:** `type`, `const`, `use`, `fun`
- **Generics (`[...]`)**:
  - Generic types (`type Box [T] { val T }`) require explicit type arguments (`Box[s64]`).
  - Generic functions (`fun Must [T, E] (...) T`) infer omitted type arguments from call arguments (`Must(res)`), or allow short/partial inference (`Must(res)[_, String]`, `Must(res)[String]`).
- **General `@`-captured variables**:
  - Any `@snake_case` variable in a function signature or `fun(...)` type must be explicitly typed; the name is part of the signature and type.
  - Captured variables are **not** implicitly initialized — the caller must have each captured `@name` initialized in scope, or override it at the call site with `@name <value>`.
- **Conventional capture names**:
  - `@ctx Context.&`: Active runtime capabilities (logger, allocator, printer, panic handler, file/stream I/O).
  - `@src SourceLocation`: Call-site source location (`Src!()`) for logging, diagnostics, and `Must` / `Panic`. **Only library code (like `std/`) should capture `@src SourceLocation`** to bubble the caller's location upward. Project functions should **not** capture `@src` — initialize it at the boundary right before calling into `std` (e.g., `loc = Src!()` or `.Must(@src Src!())`).

## 4. Context (`@ctx`) & Struct Updates

- **Initialize `@ctx` and `@src` at the start of `Main`**:
  ```hart
  ctx = default_context
  @ctx = ctx.&
  @src = Src()
  ```
- **Prefer struct spread** when deriving a modified capability struct (cast `Cast(...)[fs::Fs]` so nested fields coerce cleanly), and pass it via `@fs <ptr>` override:
  ```hart
  my_fs = Cast(.{ ...fs::default_fs, write MyWrite.& })[fs::Fs]
  ```
- **Route capabilities through `@ctx` wrappers**: Use `Log` (`@logger`), `Panic` / `Must`, `Heap*`, and `OpenFile` / `ReadFile` / `WriteFile` rather than calling C FFI directly.
- **Output & Logging (`Log` and `@logger`)**: Normal programs should write to stdout using `Log(...)` (via `@logger`) rather than manual `libc::Write` or `fs::WriteAll(fs::stdout, ...)` calls. Pass structured data (atoms, tuples, structs) directly to `Log(...)` instead of manually formatting strings:
  ```hart
  # Good: structured data or heterogeneous arrays logged via @logger
  Log(.{ build_ok out_bin, target :both })
  Log(.[:error, "failed to parse build.toml"])

  # Avoid: manual stdout writes or string concatenation for output
  libc::Write(1, msg.ptr, msg.len)
  ```

## 5. Blocks, Implicit `return`, and `yield`

- **Single-line helpers**: Omit `return` when the body is a single expression with no trailing newline before `}`:
  ```hart
  fun Add (a s64, b s64) s64 { a + b }
  ```
- **Multi-line functions**: Always write explicit `return expr`.
- **Multi-line value blocks**: Always use explicit `yield expr`.

## 6. Calls & UFCS

- **Use UFCS** (`receiver.fn(args)`) **only** for:
  1. **Ceremonial / post-processing functions** like `Must()`:
     ```hart
     Print("hello", default_print_cfg).Must()
     ```
  2. **Chaining a function's return value** as the first argument to another function, or unary/receiver intrinsics (`x.SizeOf()`, `x.TypeInfo()`, `raw.AsTypeOf(x.&mut)`):
     ```hart
     info = item.TypeInfo()
     typed = raw.AsTypeOf(x.&mut)
     ```
- **Pass arguments directly to the first function in a pipeline** rather than chaining the initial input in with UFCS (e.g. `ReadFile(path).Must()`, not `path.ReadFile().Must()`).
- **Use direct calls** (`Fn(args)`) everywhere else — do not use UFCS on plain variables or literals for ordinary functions (`Log("started")`, `Print(user, default_print_cfg).Must()`).

## 7. Control Flow & Operators

- **Single-field structs for tagged unions**: Prefer single-field structs (`{ tag Payload }`, constructed as `.{ tag val }`) for tagged union variants. Field names act as the tag with zero extra tag-symbol overhead, self-documenting construction/logging, and named access (`.tag`). Use heterogeneous arrays (`[A, B]`, `.[a, b]`) only for ad-hoc positional composition (such as passing mixed items to `Log`):
  ```hart
  type Value { int s64 } or { text String } or :none
  v = .{ int 42 }
  Log(.[:ok, 42, "done"])
  ```
- **`match`**: Use for union/sum-type discrimination (enforces exhaustiveness).
- **`if`**: Use for `Bool` conditions and value comparisons (`if { code == 0 => ..., else => ... }`).
  - **Omit redundant `else => :none` arms**: When an `if` has no `else` branch, the compiler automatically synthesizes `else => :none`. Always omit `else => :none` rather than writing it explicitly:
    ```hart
    # Good
    if {
          err => return :error
    }

    # Avoid
    if {
          err => return :error
          else => :none
    }
    ```
- **Loops**:
  - `for iterable using item` (or `for iterable` when unused) over arrays and slices.
  - `repeat count [using i]` for counted loops.
  - `while cond [using i]` / `until cond [using i]` (prefer `until cond` over `while Not(cond)`).
- **No mixed-operator precedence**: Same-operator chaining (`a + b + c`) is left-to-right; mixing different operators requires explicit parentheses (`(a * b) + c`).

## 8. Error Handling

- **Represent fallible results** with `ErrorWithReason[T]` (`.(:error, T)`), `Error[E]` (`ErrorWithReason[E] or :error`), and `Result[T, E]` (`T or Error[E]`).
- **Recover or propagate** with `match`:
  ```hart
  file = match OpenFile(path, :read) using res {
        IoError => return res
        else => res
  }
  ```
- **Panic on unrecoverable failure** with postfix `expr.Must()`.

## 9. Modules & `use`

- Place `mod <path>` at the top of each file belonging to a named module (e.g. `mod mylib::math`), followed by `pub use` and `use` statements.
- Use `use std::*` at the top of application files to bring `std/core` into scope; keep `use std::libc::*` confined to low-level FFI modules.
- Prefer qualified `mod::Item` (or `use mod::sub`) over wildcard imports for third-party/application modules.

## 10. Standard Library (`std/core`)

- Default integer type in `std/core` APIs is `s64`.
- Reusable `std/core` and library functions propagate errors upwards (`:error` / `ErrorWithReason[T]` / `IoError`) rather than calling `Must()` internally.
- Pair `HeapAlloc` and `HeapNew` allocations with `defer HeapDealloc(...)` (or explicit `HeapDealloc`) when ownership does not outlive the scope.
