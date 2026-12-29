# `std/core` Reference

`std/core` is part of Hart's language semantics and is embedded directly inside `build/hart` under `/zip/std/core`. Its items are globally accessible via `core::...`, and `use core::*` brings all public `core` types, constants, error handling, pretty-printing, logging, boolean gates, math, and pointer helpers into scope along with direct submodules `fs`, `heap`, `logger`, and `text`.

Raw C/POSIX symbols are encapsulated privately inside their respective implementation modules (`libc-os-fs`, `libc-os-heap`, `error`) — there is no global `core::libc` module.

## Module Layout

| Directory | Module | Role |
| :--- | :--- | :--- |
| `std/core/misc/` | `core` | Core types, `TypeInfo`, `default_logger`, pointer & array helpers |
| `std/core/error/` | `core` | `Panic`, `Must`, `Discard` (private `exit` binding) |
| `std/core/math/` | `core` | Integer arithmetic & Boolean logic gates |
| `std/core/pretty/` | `core` | Reflection-powered `TypeInfo` formatter |
| `std/core/log/` | `core` | `Log` interface wrapper dispatching to `@logger` |
| `std/core/stdout-logger/` | `core::logger` | `StdLogger` (single-line pretty output to `fs::stdout`) |
| `std/core/json-logger/` | `core::logger` | `JsonLogger` (single-line JSON output to `fs::stdout`) |
| `std/core/no-logger/` | `core::logger` | `NoLogger` (no-op logger) |
| `std/core/fs/` | `core::fs` | Pure `Fs` vtable interface & high-level I/O helpers |
| `std/core/libc-os-fs/` | `core::fs` | Cosmopolitan POSIX backend (`default_fs`, `stdin`, `stdout`, `stderr`) |
| `std/core/heap/` | `core::heap` | Pure `Heap` vtable interface, `HeapPtr`/`MutHeapPtr`, `Vec`/`MutVec` |
| `std/core/libc-os-heap/` | `core::heap` | Cosmopolitan libc backend (`default_heap`) |
| `std/core/text/` | `core::text` | Dynamic strings, slicing, search, transforms, ASCII checks, int formatting/parsing |

---

## Core Types (`std/core/misc/types.hart`)

### Primitives & Numeric Unions
- `String`: `Slice[u8]`
- `DynamicString`: re-exported `core::text::DynamicString` (`heap::Vec[u8]`)
- `MutDynamicString`: re-exported `core::text::MutDynamicString` (`heap::MutVec[u8]`)
- `SignedInteger`: `s8 or s16 or s32 or s64 or ssize`
- `UnsignedInteger`: `u8 or u16 or u32 or u64 or usize`
- `Integer`: `SignedInteger or UnsignedInteger`
- `Bool`: `:true or :false`

### Containers & Optional Values
- `Slice[T]`: `{ ptr T.&, len usize }`
- `MutSlice[T]`: `{ ptr T.&mut, len usize }`
- `Option[T]`: `T or :none`

### Errors
- `ErrorWithReason[T]`: `{ error T }` (single-field struct)
- `Error[E]`: `ErrorWithReason[E] or :error`
- `Result[T, E]`: `T or Error[E]`

### Compile-Time Reflection (`TypeInfo`)
- `Layout`: `{ size usize, align usize }`
- `FieldInfo`: `{ name String, offset usize, info TypeInfo.& }`
- `IntInfo`: `{ layout Layout, is_signed Bool }`
- `SymbolInfo`: `{ name String, layout Layout }`
- `StringInfo`, `BoolInfo`, `OpaqueInfo`, `NeverInfo`: `{ layout Layout }`
- `PointerInfo`: `{ layout Layout, is_mut Bool, element TypeInfo.& }`
- `ArrayInfo`: `{ layout Layout, len usize, element TypeInfo.& }`
- `StructInfo`: `{ name String, layout Layout, fields Slice[FieldInfo] }`
- `TupleInfo`: `{ layout Layout, fields Slice[FieldInfo] }`
- `UnionInfo`: `{ name String, layout Layout, variants Slice[TypeInfo.&] }`
- `FunInfo`: `{ layout Layout, captured Slice[FieldInfo], params Slice[TypeInfo.&], return_type TypeInfo.&, is_variadic Bool }`
- `TypeInfo`: Union of `(:int, IntInfo)`, `(:symbol, SymbolInfo)`, `(:string, StringInfo)`, `(:bool, BoolInfo)`, `(:pointer, PointerInfo)`, `(:array, ArrayInfo)`, `(:struct, StructInfo)`, `(:tuple, TupleInfo)`, `(:union, UnionInfo)`, `(:opaque, OpaqueInfo)`, `(:never, NeverInfo)`, and `(:fun, FunInfo)`. Obtained at compile time via `TypeInfo!()[T]` or `TypeInfo!(val)`.

### Capabilities & Constants (`std/core/misc/constants.hart`)
- `SourceLocation`: `{ line u64, file String }` (produced by `Src!()`)
- `Logger`: `fun (@fs fs::Fs.&, @heap heap::Heap.&, opaque.&, TypeInfo.&) :none`
- `default_logger`: `const` `Logger` wired to `logger::StdLogger`.

---

## Error Handling (`std/core/error/error.hart`)

- `Panic(@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, reason String) never`: Logs `.{ error reason, file @src.file, line @src.line }` and exits cleanly via private `Exit(1)`.
- `Must[T, E](@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, @src SourceLocation, val Result[T, E]) T`: Unwraps `val`; if `Error[E]` logs `.{ error v, file @src.file, line @src.line }` and exits cleanly via private `Exit(1)`, otherwise returns `val`.
- `Discard[T](val T) :none`: Explicitly discards a value (including fallible results).

---

## Pretty-Printing (`std/core/pretty/pretty.hart`)

- `ToString[T](@heap heap::Heap.&, item T) Result[DynamicString, heap::HeapError]`
- `ToStringFromInfo(@heap heap::Heap.&, data opaque.&, info TypeInfo.&) Result[DynamicString, heap::HeapError]`
- `ToStringFromInfoWithFlags(@heap heap::Heap.&, data opaque.&, info TypeInfo.&, oneline Bool, colors Bool) Result[DynamicString, heap::HeapError]`
- `ToStringWithInfo(@heap heap::Heap.&, @oneline Bool, @colors Bool, buf MutDynamicString.&mut, data opaque.&, info TypeInfo.&, indent usize) Result[:none, heap::HeapError]`

Handles integers, booleans, strings, symbols, pointers, arrays, structs, tuples, unions (using `ui.layout.align >= 8 ? 8 : 4` payload offset), `opaque`, `never`, and functions with optional single-line mode and ANSI colors.

---

## Logging (`std/core/log/`, `std/core/stdout-logger/`, `std/core/json-logger/`, `std/core/no-logger/`)

- **Interface (`std/core/log/logging.hart`)**:
  - `Log[T](@logger Logger, @fs fs::Fs.&, @heap heap::Heap.&, item T) :none`: Captures `TypeInfo!(item)` and dispatches to `@logger`.
- **Implementations (`core::logger::*`)**:
  - `logger::StdLogger` (`std/core/stdout-logger/stdout_logger.hart`): Single-line pretty output to `fs::stdout` with ANSI colors when writing to a TTY. Used as `core::default_logger`.
  - `logger::JsonLogger` (`std/core/json-logger/json_logger.hart`): Single-line JSON output to `fs::stdout` (escapes strings, maps `Bool` to `true`/`false`, atoms to JSON strings, structs to objects, tuples/arrays to arrays, unions to their active variant).
  - `logger::NoLogger` (`std/core/no-logger/no_logger.hart`): No-op logger that discards all output.

---

## Math & Boolean Gates (`std/core/math/math.hart`)

- **Arithmetic (`s64`)**: `Add`, `Sub`, `Mul`, `Div`, `Min`, `Max`, `Abs`, `Clamp`.
- **Boolean gates**: `Not`, `And`, `Or`, `Xor`, `Nand`, `Nor`, `Xnor`, `Implies`, `All(Slice[Bool])`, `Any(Slice[Bool])`.

---

## Pointer & Slice Helpers (`std/core/misc/functions.hart`)

- `PtrAddBytes(ptr opaque.&, bytes usize) opaque.&` / `PtrSubBytes(ptr opaque.&, bytes usize) opaque.&`
- `PtrDiffBytes(a opaque.&, b opaque.&) usize`
- `PtrAdd(ptr opaque.&, count usize, element_size usize) opaque.&` / `PtrSub(ptr opaque.&, count usize, element_size usize) opaque.&`
- `FillSlice[T](slice MutSlice[T], val T) :none`
- `Fill[T, E](arr T.&mut, e E) :none`
- `NulTerminate` (re-exported from `core::text::NulTerminate`)

---

## Heap & Vectors (`std/core/heap/` & `std/core/libc-os-heap/`)

- **Interface (`std/core/heap/heap.hart`)**:
  - `HeapError`: `:oom or :invalid_heap`
  - `HeapPtr[T]`: `{ ptr T.&, impl_id u32 }`
  - `MutHeapPtr[T]`: `{ ptr T.&mut, impl_id u32 }`
  - `Heap`: `{ state opaque.&mut, alloc, realloc, dealloc }` (every vtable function receives `state opaque.&mut` as its first argument).
  - `Alloc(@heap Heap.&, layout Layout) Result[MutHeapPtr[opaque], HeapError]`
  - `Realloc(@heap Heap.&, ptr MutHeapPtr[opaque], layout Layout) Result[MutHeapPtr[opaque], HeapError]`
  - `Dealloc(@heap Heap.&, ptr HeapPtr[opaque]) Result[:none, HeapError]`
  - `New[T](@heap Heap.&, val T) Result[MutHeapPtr[T], HeapError]`
  - `Vec[T]` / `MutVec[T]`: `{ data Option[HeapPtr[T]] / Option[MutHeapPtr[T]], len usize, cap usize }`
  - `EmptyVec[T]()`, `EmptyMutVec[T]()`, `VecReserve`, `VecPush`, `VecPushSlice`, `VecPop`, `VecGet`, `MutVecGet`, `VecAsSlice`, `MutVecAsSlice`, `VecAsMutSlice`, `VecClear`, `VecFree`, `MutVecFree`.
- **Default backend (`std/core/libc-os-heap/libc_os_heap.hart`)**:
  - `heap::default_heap`: `const` `Heap` backed by private `aligned_alloc`/`realloc`/`free` bindings under `libc_os_heap_impl_id` (rejecting mismatched `impl_id` with `.{ error :invalid_heap }`).

---

## File & Stream I/O (`std/core/fs/` & `std/core/libc-os-fs/`)

- **Interface (`std/core/fs/filesystem.hart`)**:
  - `FsError`: `:permission_denied`, `:not_found`, `:interrupted`, `:io_error`, `:bad_fd`, `:would_block`, `:out_of_memory`, `:access_denied`, `:already_exists`, `:not_a_directory`, `:is_a_directory`, `:invalid_argument`, `:no_space`, `:broken_pipe`, `:unknown`.
  - `OpenMode`: `:read or :write or :append or :read_write`
  - `SeekWhence`: `:start or :current or :end`
  - `File`: `{ file_handle opaque.&, impl_id u32 }`
  - `Fs`: `{ state opaque.&mut, open, close, read, write, seek, is_terminal }` (every vtable function receives `state opaque.&mut` as its first argument; `open` also captures `@heap`).
  - `default_buffer_size`: `Cast!(8192)[usize]`
  - Low-level dispatch: `Open`, `Close`, `Read`, `Write`, `Seek`, `IsTerminal`.
  - High-level helpers: `WriteAll`, `ReadAll`, `ReadFile`, `WriteFile`, `AppendToFile`, `CopyStream`, `StreamFile`.
- **Default backend (`std/core/libc-os-fs/libc_os_fs.hart`)**:
  - `fs::default_fs`, `fs::stdin`, `fs::stdout`, `fs::stderr` backed by private Cosmopolitan POSIX `open`/`close`/`read`/`write`/`lseek`/`isatty`/`__errno_location` bindings under `libc_os_fs_impl_id`.

---

## Text (`std/core/text/text.hart`, `mod core::text`)

- **Owned strings**: `DynamicString` (`heap::Vec[u8]`), `MutDynamicString` (`heap::MutVec[u8]`), `EmptyDynamicString`, `EmptyMutDynamicString`, `FromString`, `MutFromString`, `AsString`, `MutAsString`, `AsMutSlice`, `Reserve`, `PushByte`, `Push`, `Clear`, `Free`, `MutFree`, `Freeze`, `NulTerminate`.
- **Comparison & search**: `IsEmpty`, `Eq`, `Cmp`, `StartsWith`, `EndsWith`, `Contains`, `IndexOf`, `LastIndexOf`, `IndexOfByte`, `Count`.
- **Slicing & trimming**: `SliceRange`, `Take`, `Drop`, `TrimLeft`, `TrimRight`, `Trim`, `StripPrefix`, `StripSuffix`.
- **Construction & transforms**: `Concat`, `Join`, `Repeat`, `Replace`, `Split`, `Lines`, `ToUpper`, `ToLower`.
- **ASCII classification**: `IsAsciiWhitespace`, `IsAsciiDigit`, `IsAsciiAlpha`, `IsAsciiAlnum`.
- **Integer formatting & parsing**: `PushU64`, `PushS64`, `U64ToString`, `S64ToString`, `ParseU64`, `ParseS64`.
