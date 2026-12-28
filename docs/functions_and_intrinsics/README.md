# Functions, Generics, Captured Variables, and Intrinsics

## `fun` and External Functions (`from`)

- **Functions (`fun`)**: Declared with `PascalCase` names, explicitly typed parameters, and an explicit return type (no `=` or `->`):
  ```hart
  fun AddPair (a s32, b s32) s32 {
        return a + b
  }
  ```
- **Function Types**: `fun(param_types...) ReturnType` (and `fun(@cap Type, ...) ReturnType` when capturing `@`-variables).
- **External C functions (`from`)**: Bind external ABI symbols (e.g. from Cosmopolitan Libc). Variadic parameters (`...`) are supported, while generic type parameters and captured `@` variables are disallowed:
  ```hart
  fun Printf (ptr u8.&, ...) s32 from "printf"
  ```

## Entry Point (`Main`)

- `Main` accepts either no parameters `fun Main ()` or a single parameter `fun Main (args Slice[String])`.
- `Main` must return either `s32` or `:none` (returning `:none` exits with status `0`).
- `Main` cannot be generic/polymorphic.

## Generic `fun` Declarations (`[...]`)

Functions can declare generic type parameters in `[...]`:

```hart
fun Must [T, E] (@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, val Result[T, E]) T {
      return match val using v {
            Error[E] => Panic("must failed")
            else => v
      }
}
```
- Each distinct type-argument instantiation generates a monomorphized specialization.
- Omitted type arguments are inferred from call arguments (`Must(res)`), or can be partially inferred using `_` (`Must(res)[_, String]`, `Must(res)[_, _]`).

## Uniform Function Call Syntax (UFCS)

Any function (or unary/receiver intrinsic) in scope can be called using method syntax `receiver.Name(args...)`, which desugars to `Name(receiver, args...)` when `receiver` does not have a struct field named `Name`:
- `ToString("hello").Must()` -> `Must(ToString("hello"))`
- `raw.AsTypeOf!(x.&mut)` -> `AsTypeOf!(raw, x.&mut)`

By convention, UFCS should only be used when passing a complex (non-literal) expression — such as a function call result, pointer dereference (`p.*`), address-of (`x.&`), or compound expression — as the first argument to another function or intrinsic:
- `ReadFile(path).Must()`
- `item.&.Cast!()[opaque.&]`
- `(ptr.Cast!()[usize] + offset).Cast!()[u8.&]`
- `raw.AsTypeOf!(x.&mut)` (when `raw` is a pipeline/complex result)

Passing a function call result as the first argument *without* UFCS is a compile error. For simple values (plain identifiers or literals), pass them as regular arguments rather than using UFCS (e.g., `Cast!(0)[usize]`, `ToString("hello").Must()`, not `0.Cast!()[usize]` or `path.ReadFile()`).

## Captured Variables (`@...`) and Style Conventions

Any `@`-prefixed `snake_case` variable (e.g. `@impl`, `@src`, `@offset`) is a general **captured variable**:

- **Explicitly typed in signatures**: Functions declare captured parameters with their types, e.g. `fun Log (@logger Logger, @src SourceLocation, item String) :none` or `fun(@impl Context.&, String) :none`. The parameter name is part of the signature and type.
- **Not implicitly initialized**: Captured variables are regular scoped bindings declared by the caller (e.g. `@logger = default_logger`, `@fs = fs::default_fs.&`, `@heap = heap::default_heap.&`, `@src = Src!()`). Calling a function without every captured `@name` defined and initialized in scope (or overridden at the call site) is a compile error.
- **Call-site overrides**: Any captured parameter can be overridden for a single call using `@name <value>`, e.g. `Log(@impl my_impl.&, @src Src!(), "started")`.

### Conventional Capture Names (Style)

| Capture | Type | Purpose |
| :--- | :--- | :--- |
| `@logger` | `Logger` | Active logging callback (`fun(@fs fs::Fs.&, @heap heap::Heap.&, opaque.&, TypeInfo.&) :none`). |
| `@fs` | `fs::Fs.&` | Active filesystem / stream I/O capabilities (`open`, `close`, `read`, `write`, `seek`). |
| `@heap` | `heap::Heap.&` | Active heap allocator (`alloc`, `realloc`, `dealloc`). |
| `@src` | `SourceLocation` | Call-site source location (`Src!()`) for logging, diagnostics, and `Must` / `Panic`. |

When overriding `@logger`, pass `@logger MyLog` directly (e.g. `Log(@logger MyLog, "started")`) or rebind `@logger = MyLog` in the local scope. When overriding a capability in `@fs` or `@heap`, create a local copy with struct spread (e.g. `my_fs = Cast!(.{ ...fs::default_fs, write MyWrite.& })[fs::Fs]`) and pass `@fs my_fs.&`.

## Compiler Intrinsics

| Intrinsic | Availability | Description |
| :--- | :--- | :--- |
| `Cast!(expr)[TargetType, SourceType]` | Anywhere | Explicit cast (use UFCS `expr.Cast!()[TargetType]` when `expr` is a complex/pipeline value). Optional `SourceType` checks the source type. |
| `LayoutOf!()[T]` / `LayoutOf!(expr)` | Anywhere | Returns `Layout { size usize, align usize }` for `T` or `expr`'s type. |
| `AsTypeOf!(expr, target)` | Anywhere | Reinterprets/casts `expr` to the type of `target`. |
| `Src!()` | Anywhere | Expands to the current `SourceLocation` (`{ line u64, file String }`). |
| `TypeInfo!()[T]` | Anywhere | Returns a `TypeInfo` describing `T` at compile time. |

## Tests

- [tests/](tests/) — Function, generic, `@impl`/`@src` capture, and intrinsic tests.
