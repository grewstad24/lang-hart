# `std/core` Reference

`std/core` is part of Hart's language semantics. Its items are globally accessible via `core::...`, and `use core::*` brings all public `core` types, constants, error handling, pretty-printing, logging, boolean gates, and math into scope (along with direct submodules `libc`, `heap`, `text`, and `fs`).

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
- `TypeInfo`: Union of `(:int, IntInfo)`, `(:symbol, SymbolInfo)`, `(:string, StringInfo)`, `(:bool, BoolInfo)`, `(:pointer, PointerInfo)`, `(:array, ArrayInfo)`, `(:struct, StructInfo)`, `(:tuple, TupleInfo)`, `(:union, UnionInfo)`, `(:opaque, OpaqueInfo)`, `(:never, NeverInfo)`, and `(:fun, FunInfo)`. Obtained at compile time via `TypeInfo!()[T]`.

### Errors
- `ErrorWithReason[T]`: `(:error, T)`
- `Error[E]`: `ErrorWithReason[E] or :error`
- `Result[T, E]`: `T or Error[E]`
- `FsError`: Union of `:permission_denied`, `:not_found`, `:interrupted`, `:io_error`, `:bad_fd`, `:would_block`, `:out_of_memory`, `:access_denied`, `:already_exists`, `:not_a_directory`, `:is_a_directory`, `:invalid_argument`, `:no_space`, `:broken_pipe`, `:unknown`. Used as `Error[FsError]` or `Result[T, FsError]`.

### Logger, Fs, Alloc & I/O Types
- `SourceLocation`: `{ line u64, file String }`
- `Logger`: Function type `fun(@fs fs::Fs.&, @heap heap::Heap.&, opaque.&, TypeInfo.&) :none`.
- `OpenMode`: `:read or :write or :append or :read_write`
- `SeekWhence`: `:start or :current or :end`
- `File`: `{ file_handle opaque.&, impl_id u32 }`
- `Alloc`: Capability struct holding `alloc`, `realloc`, and `dealloc`.
- `default_alloc`: `const` `Alloc` wired to `StdAlloc`, `StdRealloc`, `StdDealloc`.
- `Fs`: Capability struct holding `open`, `close`, `read`, `write`, and `seek`.
- `default_fs`: `const` `Fs` wired to `StdOpen`, `StdClose`, `StdRead`, `StdWrite`, `StdSeek`, `StdIsTerminal`.
- `default_logger`: `const` `Logger` wired to `StdLogger`.

## Error Handling (`std/core/error`)

- `Panic(@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, reason String)` -> `never`: Logs `reason` via `LogError` and calls `libc::Abort()`.
- `Must[T, E](@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, val Result[T, E])` -> `T`: Unwraps `val`; if `Error[E]` calls `Panic("must failed")`, otherwise returns `val`.
- `Discard[T](val T)` -> `:none`: Explicitly discards a value (including fallible values).

## Pretty-Printing & Formatting (`std/core/pretty`)

- `ToString(@heap heap::Heap.&, item T) [T]` -> `Result[heap::Vec[u8], heap::HeapError]`: Compile-time reflection-powered formatter using `TypeInfo!()[T]` and heap-allocated `Vec[u8]` buffers. Supports integers, symbols, strings, bools, pointers, arrays, structs, tuples, unions, and functions with multiline ANSI-colored output.

## Logging (`std/core/log`)

- `Log(@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, item T) [T]` -> `:none`: Logs `item` of any type via `@logger` on one line with `{ oneline :true, colored :true }`.

## Memory & Pointer Helpers (`core::heap`, `std/core/misc`)

- `heap::HeapError`: `:oom or :invalid_heap`.
- `heap::HeapPtr [T]` (`{ ptr T.&, impl_id u32 }`) and `heap::MutHeapPtr [T]` (`{ ptr T.&mut, impl_id u32 }`): Checked heap pointers (`MutHeapPtr` implicitly coerces to `HeapPtr`).
- `heap::Heap`: Capability struct holding `alloc`, `realloc`, and `dealloc`.
- `heap::default_heap`: `const` `heap::Heap` wired to `StdAlloc`, `StdRealloc`, `StdDealloc` (validating `impl_id`).
- `heap::Alloc(@heap heap::Heap.&, size usize)` -> `Result[heap::MutHeapPtr[opaque], heap::HeapError]`
- `heap::Realloc(@heap heap::Heap.&, ptr heap::MutHeapPtr[opaque], new_size usize)` -> `Result[heap::MutHeapPtr[opaque], heap::HeapError]`
- `heap::Dealloc(@heap heap::Heap.&, ptr heap::HeapPtr[opaque])` -> `Result[:none, heap::HeapError]`
- `heap::New(@heap heap::Heap.&, val T) [T]` -> `Result[heap::MutHeapPtr[T], heap::HeapError]`: Allocates `LayoutOf!()[T]`, copies `val` into it, and returns `MutHeapPtr[T]`.
- `heap::Vec[T]` (immutable) and `heap::MutVec[T]` (mutable):
  - `heap::EmptyVec()[T]` -> `heap::Vec[T]`, `heap::EmptyMutVec()[T]` -> `heap::MutVec[T]`
  - `heap::VecReserve(@heap heap::Heap.&, vec heap::MutVec[T].&mut, min_cap usize) [T]` -> `Result[:none, heap::HeapError]`
  - `heap::VecPush(@heap heap::Heap.&, vec heap::MutVec[T].&mut, item T) [T]` -> `Result[:none, heap::HeapError]`
  - `heap::VecPushSlice(@heap heap::Heap.&, vec heap::MutVec[T].&mut, items Slice[T]) [T]` -> `Result[:none, heap::HeapError]`
  - `heap::VecPop(vec heap::MutVec[T].&mut) [T]` -> `Option[T]`
  - `heap::VecGet(vec heap::Vec[T], index usize) [T]` / `heap::MutVecGet(vec heap::MutVec[T], index usize) [T]` -> `Option[T]`
  - `heap::VecAsSlice(vec heap::Vec[T]) [T]` / `heap::MutVecAsSlice(vec heap::MutVec[T]) [T]` -> `Slice[T]`
  - `heap::VecAsMutSlice(vec heap::MutVec[T]) [T]` -> `MutSlice[T]`
  - `heap::VecClear(vec heap::MutVec[T].&mut) [T]` -> `:none`
  - `heap::VecFree(@heap heap::Heap.&, vec heap::Vec[T].&mut) [T]` / `heap::MutVecFree(@heap heap::Heap.&, vec heap::MutVec[T].&mut) [T]` -> `:none`
- `Fill(arr T.&mut, e E) [T, E]` -> `:none`: Fills every element of a fixed-size array `arr` with `e`.
- `FillSlice(slice MutSlice[T], val T) [T]` -> `:none`: Fills every element of `slice` with `val`.
- `NulTerminate(@heap heap::Heap.&, s String)` -> `Result[heap::HeapPtr[u8], heap::HeapError]`: Allocates `s.len + 1` bytes, copies `s`, and appends `0`.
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

## File & Stream I/O (`core::fs`)

- Types & constants: `fs::Fs`, `fs::default_fs`, `fs::FsError`, `fs::OpenMode`, `fs::SeekWhence`, `fs::File`, `fs::stdin`, `fs::stdout`, `fs::stderr`, `fs::default_buffer_size` (`Cast!(8192)[usize]`).
- Low-level wrappers (dispatching through `@fs`):
  - `fs::Open(@fs fs::Fs.&, @heap heap::Heap.&, path String, mode fs::OpenMode)` -> `Result[fs::File, fs::FsError]`
  - `fs::Close(@fs fs::Fs.&, file fs::File)` -> `Result[:none, fs::FsError]`
  - `fs::Read(@fs fs::Fs.&, file fs::File, buf u8.&mut, count usize)` -> `Result[{ bytes_read usize }, fs::FsError]`
  - `fs::Write(@fs fs::Fs.&, file fs::File, buf u8.&, count usize)` -> `Result[{ bytes_written usize }, fs::FsError]`
  - `fs::Seek(@fs fs::Fs.&, file fs::File, offset s64, whence fs::SeekWhence)` -> `Result[{ position u64 }, fs::FsError]`
  - `fs::IsTerminal(@fs fs::Fs.&, file fs::File)` -> `Bool`
- High-level helpers:
  - `fs::WriteAll(@fs fs::Fs.&, file fs::File, data String)` -> `Result[:none, fs::FsError]`
  - `fs::ReadAll(@fs fs::Fs.&, @heap heap::Heap.&, file fs::File)` -> `Result[String, fs::FsError]`
  - `fs::ReadFile(@fs fs::Fs.&, @heap heap::Heap.&, path String)` -> `Result[String, fs::FsError]`
  - `fs::WriteFile(@fs fs::Fs.&, @heap heap::Heap.&, path String, data String)` -> `Result[:none, fs::FsError]`
  - `fs::AppendToFile(@fs fs::Fs.&, @heap heap::Heap.&, path String, data String)` -> `Result[:none, fs::FsError]`
  - `fs::CopyStream(@fs fs::Fs.&, @heap heap::Heap.&, src fs::File, dst fs::File, chunk_size usize)` -> `Result[:none, fs::FsError]`
  - `fs::StreamFile(@fs fs::Fs.&, @heap heap::Heap.&, file fs::File, chunk_size usize, callback fun(String) :none)` -> `Result[:none, fs::FsError]`

## Tests

- [ok_stdcore](tests/ok_stdcore/main.hart) — End-to-end test of `default_logger`, `fs::default_fs`, `heap::default_heap`, `ToString`, `Log`/`LogWarn`/`LogError`, `math`, `heap::Alloc`/`Realloc`/`New`/`Dealloc`, `heap::EmptyVec`, boolean gates, `Must`, and `core::fs` file I/O.
