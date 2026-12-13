# `std/core` Reference

`std/core` is part of Hart's language semantics. Its items are globally accessible via `std::...`, and `use std::*` brings all public `std` types, constants, error handling, printing, logging, heap allocation, vectors, boolean gates, math, and file I/O into scope (along with direct submodule `libc`).

## Core Types

### Primitives & Numeric Unions
- `String`: `{ ptr u8.&, len usize }`
- `SignedInteger`: `s8 or s16 or s32 or s64 or ssize`
- `UnsignedInteger`: `u8 or u16 or u32 or u64 or usize`
- `Integer`: `SignedInteger or UnsignedInteger`
- `Bool`: `:true or :false`

### Containers
- `Slice[T]`: `{ ptr T.&, len usize }`
- `Vec[T]`: `{ data T.&mut, len usize, cap usize }`

### Compile-Time Reflection (`TypeInfo`)
- `FieldInfo`: `{ name String, offset usize, info TypeInfo.& }`
- `TypeInfo`: Union of `(:int, IntInfo)`, `(:symbol, SymbolInfo)`, `(:string, StringInfo)`, `(:bool, BoolInfo)`, `(:pointer, PointerInfo)`, `(:array, ArrayInfo)`, `(:struct, StructInfo)`, `(:tuple, TupleInfo)`, `(:union, UnionInfo)`, `(:opaque, OpaqueInfo)`, `(:never, NeverInfo)`, and `(:fun, FunInfo)`. Obtained at compile time via `TypeInfo![T]()`.

### Errors
- `ErrorWithReason[T]`: `(:error, T)`
- `Error[E]`: `ErrorWithReason[E] or :error`
- `Result[T, E]`: `T or Error[E]`
- `IoErrorReason`: Union of `:permission_denied`, `:not_found`, `:interrupted`, `:io_error`, `:bad_fd`, `:would_block`, `:out_of_memory`, `:access_denied`, `:already_exists`, `:not_a_directory`, `:is_a_directory`, `:invalid_argument`, `:no_space`, `:broken_pipe`, `:unknown`.
- `IoError`: `Error[IoErrorReason]` (`(:error, IoErrorReason) or :error`).

### Impl & I/O Types
- `SourceLocation`: `{ line u64, file String }`
- `ToStringCfg`: `{ oneline Bool, colored Bool }` (`default_to_string_cfg` has `oneline = :false`, `colored = :true`)
- `OpenMode`: `:read or :write or :append or :read_write`
- `SeekWhence`: `:start or :current or :end`
- `File`: `{ fd s32 }`
- `Impl`: Capability struct holding `logger`, `heap_alloc`, `heap_realloc`, `heap_dealloc`, `to_string`, `panic`, `open`, `close`, `read`, `write`, and `seek`.
- `default_impl`: `const` `Impl` wired to `StdLogger`, `StdHeapAlloc`, `StdHeapRealloc`, `StdHeapDealloc`, `StdToString`, `StdPanic`, `StdOpen`, `StdClose`, `StdRead`, `StdWrite`, `StdSeek`.

## Error Handling (`std/core/error`)

- `Panic(@impl Impl.&, @src SourceLocation, reason String)` -> `never`: Calls `@impl.*.panic(reason)` (default `StdPanic` logs `reason` and calls `Abort()`).
- `Must[T, E](@impl Impl.&, @src SourceLocation, val Result[T, E])` -> `T`: Unwraps `val`; if `Error[E]` calls `Panic("must failed")`, otherwise returns `val`.
- `Discard[T](val T)` -> `:none`: Explicitly discards a value (including fallible values).

## Pretty-Printing & Formatting (`std/core/pretty`)

- `StdToString(@impl Impl.&, data opaque.&, info TypeInfo.&, cfg ToStringCfg)` -> `Result[String, :none]`: Default compile-time reflection-powered formatter using `TypeInfo` and heap-allocated `String` buffers.
- `ToString[T](@impl Impl.&, item T, cfg ToStringCfg)` -> `Result[String, :none]`: Top-level wrapper delegating to `@impl.*.to_string(item.& as opaque.&, TypeInfo![T]().&, cfg)`. Supports integers, symbols, strings, bools, pointers, arrays, structs, tuples, and unions; respects `cfg.oneline` and `cfg.colored`.

## Logging (`std/core/log`)

- `Log(@impl Impl.&, @src SourceLocation, item String)` -> `:none`: Logs `item` at `:log_info` level via `@impl.*.logger`.
- `LogWarn(@impl Impl.&, @src SourceLocation, item String)` -> `:none`: Logs `item` at `:log_warn` level.
- `LogError(@impl Impl.&, @src SourceLocation, item String)` -> `:none`: Logs `item` at `:log_error` level.

## Memory & Pointer Helpers (`std/core/memory`, `std/core/misc`)

- `HeapAlloc(@impl Impl.&, size usize)` -> `Result[opaque.&mut, :none]`
- `HeapRealloc(@impl Impl.&, ptr opaque.&, new_size usize)` -> `Result[opaque.&mut, :none]`
- `HeapDealloc(@impl Impl.&, ptr opaque.&)` -> `:none`
- `HeapNew[T](@impl Impl.&, val T)` -> `Result[T.&mut, :none]`: Heap-allocates `SizeOf!(val)`, copies `val` into it, and returns `T.&mut`.
- `EmptyVec[T]()` -> `Vec[T]`: Returns an empty `Vec[T]` (`len = 0`, `cap = 0`).
- `NulTerminate(@impl Impl.&, s String)` -> `Result[u8.&, :none]`: Heap-allocates `s.len + 1` bytes, copies `s`, and appends `0`.
- `PtrAdd(ptr opaque.&, count usize, element_size usize)` / `PtrSub(ptr opaque.&, count usize, element_size usize)` -> `opaque.&`
- `PtrAddBytes(ptr opaque.&, bytes usize)` / `PtrSubBytes(ptr opaque.&, bytes usize)` -> `opaque.&`
- `PtrDiffBytes(a opaque.&, b opaque.&)` -> `usize`

## Boolean Gates (`std/core/math`)

- `Not(b Bool)` -> `Bool`
- `And(a Bool, b Bool)` / `Or(a Bool, b Bool)` / `Xor(a Bool, b Bool)` -> `Bool`
- `Nand(a Bool, b Bool)` / `Nor(a Bool, b Bool)` / `Xnor(a Bool, b Bool)` / `Implies(a Bool, b Bool)` -> `Bool`
- `All(slice Slice[Bool])` / `Any(slice Slice[Bool])` -> `Bool`

## Math (`std/core/math`)

- `Add(a s64, b s64)`, `Sub(a s64, b s64)`, `Mul(a s64, b s64)`, `Div(a s64, b s64)` -> `s64`
- `Min(a s64, b s64)`, `Max(a s64, b s64)`, `Abs(value s64)`, `Clamp(value s64, low s64, high s64)` -> `s64`

## File & Stream I/O (`std/core/io`)

- Constants: `stdin` (`{ fd = 0 }`), `stdout` (`{ fd = 1 }`), `stderr` (`{ fd = 2 }`), `default_buffer_size` (`8192 as usize`).
- Low-level wrappers (dispatching through `@impl`):
  - `OpenFile(@impl Impl.&, path String, mode OpenMode)` -> `Result[File, IoErrorReason]`
  - `CloseFile(@impl Impl.&, file File)` -> `Result[:none, IoErrorReason]`
  - `ReadBytes(@impl Impl.&, file File, buf u8.&mut, count usize)` -> `Result[usize, IoErrorReason]`
  - `WriteBytes(@impl Impl.&, file File, buf u8.&, count usize)` -> `Result[usize, IoErrorReason]`
  - `SeekFile(@impl Impl.&, file File, offset s64, whence SeekWhence)` -> `Result[u64, IoErrorReason]`
- High-level helpers:
  - `WriteAll(@impl Impl.&, file File, data String)` -> `Result[:none, IoErrorReason]`
  - `ReadAll(@impl Impl.&, file File)` -> `Result[String, IoErrorReason]`
  - `ReadFile(@impl Impl.&, path String)` -> `Result[String, IoErrorReason]`
  - `WriteFile(@impl Impl.&, path String, data String)` -> `Result[:none, IoErrorReason]`
  - `AppendToFile(@impl Impl.&, path String, data String)` -> `Result[:none, IoErrorReason]`
  - `CopyStream(@impl Impl.&, src File, dst File, chunk_size usize)` -> `Result[:none, IoErrorReason]`
  - `StreamFile(@impl Impl.&, file File, chunk_size usize, callback fun(String) :none)` -> `Result[:none, IoErrorReason]`

## Tests

- [ok_stdcore](tests/ok_stdcore/main.hart) — End-to-end test of `default_impl`, `ToString`, `Log`/`LogWarn`/`LogError`, `math`, `HeapAlloc`/`HeapRealloc`/`HeapNew`/`HeapDealloc`, `EmptyVec`, boolean gates, `Must`, and file I/O.
