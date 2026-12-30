# Modules, Global Namespace, and `use`

All modules in a Hart program share a **single global namespace**: any `pub` item (function, type, constant) or submodule exported by a module is directly accessible anywhere via `::` without an import statement. `use` is strictly for bringing names or aliases into the current module's local scope.

## Module Discovery

A Hart program consists of the built-in `core` library together with a set of `.hart` source files provided to the compiler.

Each `.hart` file belongs to either:
- **A named (optionally nested) logical module** via `mod <path>` at the top of the file, e.g. `mod core`, `mod core::libc`, or `mod mylib::math` (multiple files sharing the same `mod <path>` form one logical module and share all private and public symbols; module segments must be `snake_case`).
- **An anonymous file-local module** if no `mod` declaration is present.

## `pub { ... }` and Qualified Access (`::`)

Top-level declarations (`type`, `const`, `fun`, `use`) are private to their module by default. A top-level `pub { ... }` block lists the symbols (and `use` directives) to export under the module's path:

```hart
mod mylib::math

pub {
      Square
}

fun InternalHelper () s32 { 0 }

fun Square (n s32) s32 {
      return (n * n) + InternalHelper()
}
```

From any other file or module, `mylib::math::Square(6)` and `core::Log("hi")` are directly callable without any `use` statement.

## `use` and `pub { use ... }`

`use` binds exported symbols or modules into the current module's local scope:
- **`use path::*`** (non-recursive): Brings every `pub` item and every **direct** submodule exported by `path` into scope. For example, `use core::*` brings `Log`, `String`, `default_logger`, etc. into scope, along with direct submodule `libc` (so `libc::Malloc` works, while `Malloc` is not brought in unless `use core::libc::*` is used).
- **`use path`**: Brings a symbol or module into scope under its last segment (e.g., `use mylib::math` allows `math::Square(6)`, and `use mylib::math::Square` allows `Square(6)`).
- **`pub { use ... }`**: Performs the same local binding and also re-exports the brought-in items/submodules as `pub` members of the current module.

## `core` Modules

`core` provides:
- `core`: Public core API (`Logger`, `default_logger`, `String`, `Bool`, `Slice`, `TypeInfo`, `ErrorWithReason`, `Error`, `Result`, `ToString`, `Log`, `Panic`, `Must`, `Discard`, `NulTerminate`, pointer arithmetic, boolean gates, math helpers), with direct submodules `fs`, `heap`, `logger`, `proc`, and `text`.

## Tests

- [ok_modules](tests/ok_modules/main.hart) — Nested modules (`mod mylib::math`, `mod mylib::prelude`), global `::` access, `use core::*` non-recursive submodule import (`libc::Malloc`), `use mylib::math` module binding, and `pub use ...::*` re-exporting.
