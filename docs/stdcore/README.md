# `std/core` Reference

`std/core` is part of Hart's language semantics. Its items are globally accessible via `std::...`, and `use std::*` brings all public `std` types, constants, error handling, pretty-printing, logging, boolean gates, and math into scope (along with direct submodules `libc`, `heap`, and `fs`).

## Core Types

### Primitives & Numeric Unions
- `String`: `Slice[u8]`
- `DynamicString`: `heap::Vec[u8]`
- `SignedInteger`: `s8 or s16 or s32 or s64 or ssize`
- `UnsignedInteger`: `u8 or u16 or u32 or u64 or usize`
- `Integer`: `SignedInteger or UnsignedInteger`
- `Bool`: `:true or :false`

### Containers
- `Slice[T]`: `{ ptr T.&, len usize }`
- `Vec[T]`: `{ data Option[T.&mut], len usize, cap usize }`
- `Option[T]`: `T or :none`

### Compile-Time Reflection (`TypeInfo`)
- `FieldInfo`: `{ name String, offset usize, info TypeInfo.& }`
- `FunInfo`: `{ size usize, align usize, captured Slice[FieldInfo], params Slice[TypeInfo.&], return_type TypeInfo.&, is_variadic Bool }`
- `TypeInfo`: Union of `(:int, IntInfo)`, `(:symbol, SymbolInfo)`, `(:string, StringInfo)`, `(:bool, BoolInfo)`, `(:pointer, PointerInfo)`, `(:array, ArrayInfo)`, `(:struct, StructInfo)`, `(:tuple, TupleInfo)`, `(:union, UnionInfo)`, `(:opaque, OpaqueInfo)`, `(:never, NeverInfo)`, and `(:fun, FunInfo)`. Obtained at compile time via `TypeInfo![T]()`.

### Errors
- `ErrorWithReason[T]`: `(:error, T)`
- `Error[E]`: `ErrorWithReason[E] or :error`
- `Result[T, E]`: `T or Error[E]`
- `FsErrorReason`: Union of `:permission_denied`, `:not_found`, `:interrupted`, `:io_error`, `:bad_fd`, `:would_block`, `:out_of_memory`, `:access_denied`, `:already_exists`, `:not_a_directory`, `:is_a_directory`, `:invalid_argument`, `:no_space`, `:broken_pipe`, `:unknown`.
- `FsError`: `Error[FsErrorReason]` (`(:error, FsErrorReason) or :error`).

### Logger, Fs, Alloc & I/O Types
- `SourceLocation`: `{ line u64, file String }`
- `ToStringCfg`: `{ oneline Bool, colored Bool }` (`default_to_string_cfg` has `oneline = :false`, `colored = :true`)
- `OpenMode`: `:read or :write or :append or :read_write`
- `SeekWhence`: `:start or :current or :end`
- `File`: `{ fd s32 }`
- `Alloc`: Capability struct holding `alloc`, `realloc`, and `dealloc`.
- `default_alloc`: `const` `Alloc` wired to `StdAlloc`, `StdRealloc`, `StdDealloc`.
- `Fs`: Capability struct holding `open`, `close`, `read`, `write`, and `seek`.
- `default_fs`: `const` `Fs` wired to `StdOpen`, `StdClose`, `StdRead`, `StdWrite`, `StdSeek`.
- `Logger`: Function type `fun(@fs fs::Fs.&, @heap heap::Heap.&, ToStringCfg, opaque.&, TypeInfo.&) :none`.
- `default_logger`: `const` `Logger` wired to `StdLogger`.

## Error Handling (`std/core/error`)

- `Panic(@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, reason String)` -> `never`: Logs `reason` via `LogError` and calls `libc::Abort()`.
- `Must[T, E](@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, val Result[T, E])` -> `T`: Unwraps `val`; if `Error[E]` calls `Panic("must failed")`, otherwise returns `val`.
- `Discard[T](val T)` -> `:none`: Explicitly discards a value (including fallible values).

## Pretty-Printing & Formatting (`std/core/pretty`)

- `ToString[T](@heap heap::Heap.&, item T, cfg ToStringCfg)` -> `Result[String, :none]`: Compile-time reflection-powered formatter using `TypeInfo![T]()` and allocated `String` buffers. Supports integers, symbols, strings, bools, pointers, arrays, structs, tuples, unions, and functions; respects `cfg.oneline` and `cfg.colored`.

## Logging (`std/core/log`)

- `Log[T](@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, item T)` -> `:none`: Logs `item` of any type on one line at `:log_info` level via `@logger`.
- `LogMultiline[T](@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, item T)` -> `:none`: Logs `item` of any type using `default_to_string_cfg` (multiline) at `:log_info` level via `@logger`.
- `LogWarn[T](@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, item T)` -> `:none`: Logs `item` at `:log_warn` level.
- `LogWarnMultiline[T](@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, item T)` -> `:none`: Logs `item` using `default_to_string_cfg` (multiline) at `:log_warn` level.
- `LogError[T](@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, item T)` -> `:none`: Logs `item` at `:log_error` level.
- `LogErrorMultiline[T](@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, item T)` -> `:none`: Logs `item` using `default_to_string_cfg` (multiline) at `:log_error` level.

## Memory & Pointer Helpers (`std::heap`, `std/core/misc`)

- `heap::Heap`: Capability struct holding `alloc`, `realloc`, and `dealloc`.
- `heap::default_heap`: `const` `heap::Heap` wired to `StdAlloc`, `StdRealloc`, `StdDealloc`.
- `heap::Alloc(@heap heap::Heap.&, size usize)` -> `Result[opaque.&mut, :none]`
- `heap::Realloc(@heap heap::Heap.&, ptr opaque.&, new_size usize)` -> `Result[opaque.&mut, :none]`
- `heap::Dealloc(@heap heap::Heap.&, ptr opaque.&)` -> `:none`
- `heap::New[T](@heap heap::Heap.&, val T)` -> `Result[T.&mut, :none]`: Allocates `SizeOf!(val)`, copies `val` into it, and returns `T.&mut`.
- `heap::EmptyVec[T]()` -> `heap::Vec[T]`: Returns an empty `heap::Vec[T]` (`data = :none`, `len = 0`, `cap = 0`).
- `heap::VecReserve[T](@heap heap::Heap.&, vec heap::Vec[T].&mut, min_cap usize)` -> `Result[:none, :none]`
- `heap::VecPush[T](@heap heap::Heap.&, vec heap::Vec[T].&mut, item T)` -> `Result[:none, :none]`
- `heap::VecPushSlice[T](@heap heap::Heap.&, vec heap::Vec[T].&mut, items Slice[T])` -> `Result[:none, :none]`
- `heap::VecPop[T](vec heap::Vec[T].&mut)` -> `Option[T]`
- `heap::VecGet[T](vec heap::Vec[T], index usize)` -> `Option[T]`
- `heap::VecAsSlice[T](vec heap::Vec[T])` -> `Slice[T]`
- `heap::VecClear[T](vec heap::Vec[T].&mut)` -> `:none`
- `heap::VecFree[T](@heap heap::Heap.&, vec heap::Vec[T].&mut)` -> `:none`
- `NulTerminate(@heap heap::Heap.&, s String)` -> `Result[u8.&, :none]`: Allocates `s.len + 1` bytes, copies `s`, and appends `0`.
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

## File & Stream I/O (`std::fs`)

- Types & constants: `fs::Fs`, `fs::default_fs`, `fs::FsError`, `fs::FsErrorReason`, `fs::OpenMode`, `fs::SeekWhence`, `fs::File`, `fs::stdin` (`{ fd = 0 }`), `fs::stdout` (`{ fd = 1 }`), `fs::stderr` (`{ fd = 2 }`), `fs::default_buffer_size` (`8192 as usize`).
- Low-level wrappers (dispatching through `@fs`):
  - `fs::Open(@fs fs::Fs.&, @heap heap::Heap.&, path String, mode fs::OpenMode)` -> `Result[fs::File, fs::FsErrorReason]`
  - `fs::Close(@fs fs::Fs.&, file fs::File)` -> `Result[:none, fs::FsErrorReason]`
  - `fs::Read(@fs fs::Fs.&, file fs::File, buf u8.&mut, count usize)` -> `Result[usize, fs::FsErrorReason]`
  - `fs::Write(@fs fs::Fs.&, file fs::File, buf u8.&, count usize)` -> `Result[usize, fs::FsErrorReason]`
  - `fs::Seek(@fs fs::Fs.&, file fs::File, offset s64, whence fs::SeekWhence)` -> `Result[u64, fs::FsErrorReason]`
- High-level helpers:
  - `fs::WriteAll(@fs fs::Fs.&, file fs::File, data String)` -> `Result[:none, fs::FsErrorReason]`
  - `fs::ReadAll(@fs fs::Fs.&, @heap heap::Heap.&, file fs::File)` -> `Result[String, fs::FsErrorReason]`
  - `fs::ReadFile(@fs fs::Fs.&, @heap heap::Heap.&, path String)` -> `Result[String, fs::FsErrorReason]`
  - `fs::WriteFile(@fs fs::Fs.&, @heap heap::Heap.&, path String, data String)` -> `Result[:none, fs::FsErrorReason]`
  - `fs::AppendToFile(@fs fs::Fs.&, @heap heap::Heap.&, path String, data String)` -> `Result[:none, fs::FsErrorReason]`
  - `fs::CopyStream(@fs fs::Fs.&, @heap heap::Heap.&, src fs::File, dst fs::File, chunk_size usize)` -> `Result[:none, fs::FsErrorReason]`
  - `fs::StreamFile(@fs fs::Fs.&, @heap heap::Heap.&, file fs::File, chunk_size usize, callback fun(String) :none)` -> `Result[:none, fs::FsErrorReason]`

## Tests

- [ok_stdcore](tests/ok_stdcore/main.hart) — End-to-end test of `default_logger`, `fs::default_fs`, `heap::default_heap`, `ToString`, `Log`/`LogWarn`/`LogError`, `math`, `heap::Alloc`/`Realloc`/`New`/`Dealloc`, `heap::EmptyVec`, boolean gates, `Must`, and `std::fs` file I/O.
