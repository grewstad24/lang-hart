# Hart Style Guide (Default Conventions)

This guide defines the current conventions for writing idiomatic Hart code.

---

## 1. Formatting & Layout

- **Indentation**: 4 spaces in source files (matching `hart fmt` and `.editorconfig`).
- **Newlines stand in for commas everywhere**:
  - Multi-line parameter lists, call arguments, arrays, structs, and generic parameter/argument lists omit trailing commas and separate items with newlines.
  - Single-line structs and arrays use `, ` between items:
    ```hart
    point = .{ x 1, y 2 }
    mixed = .[1, "two"]
    nums = .[1, 2, 3]
    ```
- **Forced type inference for `const` and locals**: `x = expr`, `mut y = expr`, and `const z expr` always infer their type from `expr` (use `Cast!(expr)[Type]` or `expr.Cast!()[Type]` when a specific type is needed).
  - `=` declares and assigns variables (`x = 1`, `mut y = 2`, `y = 3`). Local variables are always type-inferred.
  - Prefer compound assignments (`+=`, `-=`, `*=`, `/=`) over repeating the target:
    ```hart
    count += 1
    ```
  - `==` is equality comparison.
- **No tuples**: Positional tuples (`.(a, b)` / `(A, B)`) have been removed. Use structs (`.{ a x, b y }`) for named records and heterogeneous arrays (`.[a, b]`) for ad-hoc ordered values.
- **Positional top-level declarations** (`type`, `const`, `fun` do not use `=`):
  ```hart
  pub { ErrorWithReason, Add }
  type ErrorWithReason [T] { error T }
  fun Add (a s64, b s64) s64 { a + b }
  ```

## 2. Naming

| Construct | Convention | Examples |
| :--- | :--- | :--- |
| Types, Type Aliases & Type Params | `PascalCase` | `Slice[T]`, `FsError`, `Logger` |
| `pub fun` / `fun` (incl. `Main`) | `PascalCase` | `Main`, `Must`, `ReadFile`, `VecPush` |
| `pub fun` / `fun ... from "c_sym"` | `PascalCase` (`from` C ABI) | `pub fun Malloc (size usize) opaque.&mut from "malloc"` |
| `pub const` / `const` | `snake_case` | `default_logger`, `default_fs`, `default_heap` |
| Locals, Params, Fields | `snake_case` | `log_level`, `curr_ptr`, `field_count` |
| Atoms (Symbols) | `:snake_case` | `:none`, `:true`, `:false`, `:not_found` |
| Captured Variables | `@snake_case` | `@logger`, `@fs`, `@heap`, `@src` |
| Modules & Namespaces | `snake_case` | `core`, `core::fs`, `core::heap`, `compiler` |

### Function Naming Rule

- **Cheap, pure, or getter-like functions** (lookup or trivial computation with no side effects) use **nouns**: `EmptyMutVec()`, `Min(a, b)`, `Max(a, b)`, `Abs(x)`, `PtrDiffBytes(a, b)`.
- **Expensive, side-effecting, or multi-step functions** (I/O, heap allocation, mutation) use **verbs**: `ReadFile(path)`, `WriteFile(path, data)`, `VecPush(v.&mut, item)`, `Log(msg)`.

## 3. Functions, Visibility, Generics & Captured Variables

- **Visibility is private by default**. Export symbols using a top-level `pub { ... }` block:
  ```hart
  pub {
      LoadBuildConfig
      BuildConfig
  }
  ```
- **Generics (`[...]`)**:
  - Generic types (`type Box [T] { val T }`) require explicit type arguments (`Box[s64]`).
  - Generic functions (`fun Must [T, E] (...) T`) infer omitted type arguments from call arguments (`res.Must(@src Src!())`).
- **Captured `@`-variables**:
  - Every `@name` in a function signature must be explicitly typed; the name is part of the signature.
  - Standard capability captures in `std/core`:
    - `@logger Logger`: Structured logging sink (`default_logger`, `logger::NoLogger`, `logger::JsonLogger`).
    - `@fs fs::Fs.&`: Filesystem operations (`fs::default_fs.&`).
    - `@heap heap::Heap.&`: Allocator (`heap::default_heap.&`).
    - `@src Src`: Call-site source location (`Src!()`). Only library code (like `std/`) should capture `@src`; application code passes it at the boundary (e.g. `.Must(@src Src!())` or `loc = Src!()`).
  - Initialize capabilities at the start of `Main`:
    ```hart
    @logger = default_logger
    @fs = fs::default_fs.&
    @heap = heap::default_heap.&
    ```
  - Override any capture at a call site with `@name <value>`:
    ```hart
    Log(@logger logger::JsonLogger, .{ msg "hi", count 3 })
    ```

## 4. Intrinsics

Intrinsics use `PascalCase!`:
- `Cast!(expr)[TargetType]` or `expr.Cast!()[TargetType]` — explicit type cast.
- `Src!()` — current source location (`file`, `line`, `col`).
- `TypeInfo!(T)` / `x.TypeInfo!()` — compile-time type metadata.
- `LayoutOf!(T)` / `x.LayoutOf!()` — size and alignment metadata.

## 5. Blocks, Implicit `return`, and `yield`

- **Single-line helpers**: Omit `return` when the body is a single expression with no trailing newline before `}`:
  ```hart
  fun Add (a s64, b s64) s64 { a + b }
  ```
- **Multi-line functions**: Always write explicit `return expr`.
- **Multi-line value blocks**: Always use explicit `yield expr`.

## 6. Calls & UFCS

- **Use UFCS** (`receiver.fn(args)`) **only** for:
  1. Post-processing / error-handling helpers like `.Must(@src Src!())`, `.Discard()`, `.Not()`, `.Or(...)`, `.And(...)`.
  2. Chaining a function's return value as the first argument to the next call, or intrinsic methods (`x.Cast!()[T]`).
- **Use direct calls** (`Fn(args)`) everywhere else (`fs::ReadFile(path).Must(@src Src!())`, `Log("started")`).

## 7. Control Flow & Operators

- **Single-field structs for tagged unions**: Prefer `{ tag Payload }` (constructed as `.{ tag val }`) for tagged union variants. Use heterogeneous arrays (`.[a, b]`) only for ad-hoc ordered composition (such as passing mixed items to `Log`).
  ```hart
  type Value { int s64 } or { text String } or :none
  v = .{ int 42 }
  Log(.[:ok, 42, "done"])
  ```
- **`match`**: Use for union/sum-type discrimination (enforces exhaustiveness).
- **`if`**: Use for `Bool` conditions and value comparisons (`if { code == 0 => ..., else => ... }`). Omit redundant `else => :none` arms.
- **Loops**: `for iterable using item`, `repeat count using i`, `while cond`, `until cond`.
- **No mixed-operator precedence**: Same-operator chaining (`a + b + c`) is left-to-right; mixing different operators requires parentheses (`(a * b) + c`).

## 8. Error Handling

- Fallible APIs return `Result[T, E]` (`T or Error[E]`), where `Error[E]` is `ErrorWithReason[E] or :error`.
- Handle or propagate with `match`, panic with `.Must(@src Src!())`, or ignore explicitly with `.Discard()`.

## 9. Modules & `use`

- Place `mod <name>` at the top of each file, followed by `pub { ... }` and `use` statements.
- Use `use core::*` at the top of application files to bring `std/core` into scope.
- Prefer qualified `mod::Item` calls for other modules (e.g. `text::Eq`, `heap::VecPush`, `fs::ReadFile`).

## 10. Memory & Standard Library (`std/core`)

- Default integer type in `std/core` APIs is `s64`; byte/index lengths use `usize`.
- Pair `heap::Alloc`, `heap::New`, `heap::EmptyMutVec`, and `text::EmptyMutDynamicString` with `defer` cleanup (`heap::Dealloc`, `heap::MutVecFree`, `text::MutFree`) when ownership does not outlive the scope.
- Library functions propagate errors upward instead of calling `.Must()` internally.
- Prefer `Log(...)` with structured data over raw `write` calls for program output.
