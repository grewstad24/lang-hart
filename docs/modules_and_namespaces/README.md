# Modules, Global Namespace, and `use`

All modules in a Hart program share a **single global namespace**: any `pub` item (function, type, constant) or submodule exported by a module is directly accessible anywhere via `::` without an import statement. `use` is strictly for bringing names or aliases into the current module's local scope.

## Module Discovery

When compiling a project directory, the compiler recursively discovers all `.hart` files in:
1. `std/` (or `$HART_HOME/std` if `$HART_HOME` exists) — `std/core/` is always included.
2. The target project directory.

Each `.hart` file belongs to either:
- **A named (optionally nested) logical module** via `mod <path>` at the top of the file, e.g. `mod std`, `mod std::libc`, or `mod mylib::math` (multiple files sharing the same `mod <path>` form one logical module and share all private and public symbols; module segments must be `snake_case`).
- **An anonymous file-local module** if no `mod` declaration is present.

## `pub` and Qualified Access (`::`)

Top-level declarations (`type`, `const`, `fun`, `use`) are private to their module by default. Prefixing a declaration with `pub` exports it under its module path:

```hart
mod mylib::math

fun InternalHelper () s32 { 0 }

pub fun Square (n s32) s32 {
      return (n * n) + InternalHelper()
}
```

From any other file or module, `mylib::math::Square(6)` and `std::Log("hi")` are directly callable without any `use` statement.

## `use` and `pub use`

`use` binds exported symbols or modules into the current module's local scope:
- **`use path::*`** (non-recursive): Brings every `pub` item and every **direct** submodule exported by `path` into scope. For example, `use std::*` brings `Log`, `String`, `default_impl`, etc. into scope, along with direct submodule `libc` (so `libc::Malloc` works, while `Malloc` is not brought in unless `use std::libc::*` is used).
- **`use path`**: Brings a symbol or module into scope under its last segment (e.g., `use mylib::math` allows `math::Square(6)`, and `use mylib::math::Square` allows `Square(6)`).
- **`pub use ...`**: Performs the same local binding and also re-exports the brought-in items/submodules as `pub` members of the current module.

## `std/core` Modules

`std/core` defines:
- `std`: Public core API (`Impl`, `default_impl`, `String`, `Bool`, `Slice`, `Vec`, `TypeInfo`, `ErrorWithReason`, `Error`, `Result`, `IoError`, `ToString`, `StdToString`, `Log`, `LogWarn`, `LogError`, `Panic`, `Must`, `Discard`, `HeapAlloc`, `HeapNew`, `HeapRealloc`, `HeapDealloc`, `EmptyVec`, `NulTerminate`, pointer arithmetic, boolean gates, math helpers, and file/stream I/O).
- `std::libc`: Raw Cosmopolitan Libc `pub fun ... from "..."` bindings (`Malloc`, `Free`, `Realloc`, `Abort`, `Printf`, `ErrnoLocation`, `Open`, `Close`, `Read`, `Write`, `Lseek`).

## Tests

- [ok_modules](tests/ok_modules/main.hart) — Nested modules (`mod mylib::math`, `mod mylib::prelude`), global `::` access, `use std::*` non-recursive submodule import (`libc::Malloc`), `use mylib::math` module binding, and `pub use ...::*` re-exporting.
