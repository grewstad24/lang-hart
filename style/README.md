# Hart Style Guide (Default Conventions)

This guide defines the default conventions for writing idiomatic Hart code where the language allows multiple equivalent forms.

---

## 1. Formatting & Layout

- **Indentation**: 6 spaces, no tabs (matching `.editorconfig`).
- **Separators**:
  - Multi-line blocks, structs, and parameter lists use newlines without trailing commas.
  - Single-line structs, tuples, arrays, and argument lists use `, ` between items:
    ```hart
    point := { x: 1, y: 2 }
    nums := [1, 2, 3]
    ```

## 2. Naming

| Construct | Convention | Examples |
| :--- | :--- | :--- |
| Types, Type Aliases & Type Params | `PascalCase` | `Context`, `Slice<T>`, `IoError`, `LogLevel` |
| `pub func` / `func` (incl. `Main`) | `PascalCase` | `Main`, `Must`, `HeapAlloc`, `StdPrinter`, `ReadFile` |
| `pub func` / `func ... from "c_sym"` | `PascalCase` (`from` C ABI) | `pub func Malloc(size: usize) -> opaque.&mut from "malloc"` |
| Constants, Locals, Params, Fields | `snake_case` | `default_context`, `log_level`, `curr_ptr` |
| Atoms (Symbols) | `:snake_case` | `:none`, `:true`, `:false`, `:permission_denied` |
| Modules & Namespaces | `snake_case` | `std`, `std_impl`, `std_libc`, `memory` |

### Function Naming Rule

- **Cheap, pure, or getter-like functions** (close to a lookup or trivial computation in cost, with no side effects) are **named with nouns**:
  - Examples: `EmptyVec()`, `Min(a, b)`, `Max(a, b)`, `Abs(x)`, `PtrDiffBytes(a, b)`.
- **Expensive, side-effecting, or non-trivial functions** (I/O, heap allocation, mutation, or multi-step work) are **named with verbs/procedures**:
  - Examples: `ReadFile(path)`, `ReadAll(file)`, `NulTerminate(s)`, `VecInit(s)`, `HeapAlloc(size)`, `Fill(slice, val)`, `Log(msg)`, `Print(x)`.

## 3. Functions, Visibility, Polymorphism, & `@ctx`

- **Visibility uses an explicit `pub` modifier** (private by default):
  - **Public:** `pub type`, `pub const`, `pub use`, `pub func`
  - **Private:** `type`, `const`, `use`, `func`
- **Explicit types & polymorphism**: Annotate parameter types explicitly; use `: _` only when a parameter is intentionally polymorphic (`Func min(a: _, b: _)`, `Func must(@ctx, val: _)`).
- **Explicit `@ctx` and `@caller_source_location` in signatures**: Functions that read/pass `@ctx` or capture caller location declare `@ctx` and/or `@caller_source_location` in their parameter list (`Func log(@ctx, @caller_source_location, item: _)`).
- **Context callbacks**: `Context` handlers (`StdPrinter`, `StdLogger`, etc.) use `func(@ctx, ...)` directly without raw `Context.&` pointers.

## 4. Context (`@ctx`) & Struct Updates

- **Initialize `@ctx` once** at the start of `Main`; `func(@ctx, ...)` handlers inherit `@ctx` automatically.
- **Prefer struct spread** over line-by-line field mutation when overriding `@ctx` or deriving a new struct:
  ```hart
  @ctx := { ...default_context, printer: debugPrinter }
  @ctx := { ...@ctx, log_level: { ...@ctx.log_level, info: :false } }
  ```

## 5. Blocks, Implicit `return`, and `yield`

- **Single-line helpers**: Omit `return` when the body is a single expression with no trailing newline before `}`:
  ```hart
  _func add(a: _, b: _) { a + b }
  ```
- **Multi-line functions**: Always write explicit `return expr`.
- **Multi-line value blocks**: Always use explicit `yield expr`.

## 6. Calls & UFCS

- **Use UFCS** (`receiver.fn(args)`) **only** for:
  1. **Ceremonial / post-processing functions** like `must()`:
     ```hart
     print("hello").must()
     ```
  2. **Chaining a function's return value** as the first argument to another function:
     ```hart
     v := vecInit([1, 2, 3]).must()
     readFile(path).must().println().must()
     ```
- **Pass arguments directly to the first function in a pipeline** rather than chaining the initial input in with UFCS (e.g., `vecInit([1, 2, 3]).must()` and `readFile(path).must()`, not `[1, 2, 3].vecInit().must()` or `path.readFile().must()`).
- **Use direct calls** (`fn(args)`) everywhere else—do not use UFCS on plain variables, literals, or standalone actions:
  ```hart
  log("started")
  pprint(user).must()
  v := vecInit([1, 2, 3]).must()
  ```

## 7. Control Flow

- **`match`**: Use for union/sum-type discrimination (enforces exhaustiveness).
- **`if`**: Use for all `Bool` conditions and value comparisons (`if { code = 0 => ..., else => ... }`).
- **Loops**:
  - Use `for item in iterable` (or `for iterable` when the element is unused) to iterate over arrays and slices.
  - Use `repeat count [using i]` for counted loops.
  - Use `while cond [using i]` for positive conditions, and `until cond [using i]` when the natural condition is negated (preferring `until cond` over `while Not(cond)`).

## 8. Error Handling

- **Recover or propagate** fallible results with `match`:
  ```hart
  file := match openFile(path, :read) using res {
        IoError => return res
        else => res
  }
  ```
- **Panic on unrecoverable failure** by calling `must()` in postfix UFCS form (`expr.must()`).

## 9. Modules & `use`

- Place `mod <path>` at the top of each file belonging to a named module (e.g. `mod mylib::math`), followed by `Use` and `_use` statements.
- Use `_use std::*` at the top of application files to bring the standard library into scope.
- Prefer qualified `mod::item` (or `_use mod::sub` to bind `sub::item`) when calling into external modules rather than glob-importing everything, except for `_use std::*` and `Use ...::*` preludes.
- Keep module-internal helpers private (`_func`, `_type`, `_const`, `_externFunc`), and use capitalized keywords (`Func`, `Type`, `Const`, `ExternFunc`) only for the intended public API.

## 10. Standard Library (`stdcore`)

- **Context setup**: Initialize `@ctx := default_context` at the start of `Main`.
- **Imports**: Use `_use std::*` in application files; keep `_use std::libc::*` confined to low-level FFI modules.
- **Error propagation**: Reusable `stdcore` and library functions must propagate errors (`:error` / `IoError`) upwards to their callers rather than calling `must()` internally.
- **`must()` convention**: Ideally call `must()` with postfix UFCS (`print("ok").must()`, `heapAlloc(n).must()`) rather than prefix `must(print("ok"))`.
- **Memory cleanup**: Pair `heapAlloc`, `heapNew`, and `vecInit` allocations with `defer heapDealloc(...)` (or explicit `heapDealloc`) when ownership does not outlive the scope.

