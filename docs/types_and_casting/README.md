# Types, Mutability, Coercion, and Casting

## Primitive Types

| Type | Description |
| :--- | :--- |
| `u8`, `u16`, `u32`, `u64`, `usize` | Unsigned integers (8, 16, 32, 64, and pointer-sized 64-bit) |
| `s8`, `s16`, `s32`, `s64`, `ssize` | Signed integers (8, 16, 32, 64, and pointer-sized 64-bit) |
| `opaque` | Unsized/untyped pointee type (used as `opaque.&` or `opaque.&mut`; cannot be dereferenced) |
| `never` | Bottom type for diverging expressions (`return`, `break`, `continue`, `Abort()`, `Panic()`); coerces to any type |

Untyped integer literals default to `s64` unless contextually typed or explicitly cast.

## Atoms (Symbols)

An atom like `:ok`, `:none`, `:true`, `:false`, or `:error` (also writable with `.` as `.ok`, `.none`) is both a value and a singleton type:
- `:none` is Hart's unit/void type and value.
- `Bool` in `std/core` is defined as `:true or :false`.
- Atoms implicitly coerce (and can be cast) to `String`, producing the atom's name without the leading `:` (e.g., `Cast!(:ok)[String]` is `"ok"`).

## Pointers

- `T.&`: Immutable pointer to `T`. Reading `p.*` is allowed; writing `p.* = val` is a compile error (`cannot mutate through immutable pointer`).
- `T.&mut`: Mutable pointer to `T`. Allows both reading and writing `p.*`.
- Address-of:
  - `x.&` takes an immutable pointer `T.&` to `x`.
  - `x.&mut` takes a mutable pointer `T.&mut` to a mutable binding `x`.
- `opaque.&` / `opaque.&mut`: Untyped pointers (e.g., from `libc::Malloc` / `heap::Alloc`). Dereferencing `opaque.&` is a compile error (`cannot dereference untyped pointer 'opaque.&'`).

## Arrays, Heterogeneous Arrays, Structs, and Spread (`...`)

- **Fixed-size arrays**: `[N]T`, constructed with `.[a, b, c]`.
  - `.len` returns `usize` (`N`).
  - `.ptr` returns `T.&` (or `T.&mut` for mutable array bindings).
  - `arr[i]` indexes element `i`.
- **Heterogeneous arrays**: `[A, B, C]`, constructed with `.[a, b, c]` when elements have different types (commonly used for ad-hoc composition such as `Log(.[:info, "ok", 42])`).
  - Homogeneous `.[a, b, c]` infers `[N]T` and coerces to `Slice[T]`.
- **Slices**: Immutable slices `Slice[T]` are `{ ptr T.&, len usize }` and mutable slices `MutSlice[T]` are `{ ptr T.&mut, len usize }`.
  - `s[i]` indexes element `i` directly on any `Slice[T]` or `String`.
  - `String` is defined in `std/core` as `{ ptr u8.&, len usize }`.
- **Structs**: Structural product types `{ x s32, y s32 }`, constructed with `.{ x 1, y 2 }`. Field names are part of the type (order can be implicitly reordered on coercion).
- **No tuples**: Tuples (`(A, B)`, `.(a, b)`) are removed in favor of heterogeneous arrays `.[a, b]` for ad-hoc data and structs (including single-field structs `{ tag Payload }` for tagged unions) everywhere else.
- **Spread (`...`)**:
  - Inside array literals `.[...arr, 4]` and call arguments `Foo(...arr)`, `...expr` expands arrays inline.
  - Inside struct literals `.{ ...base, x 10 }`, `...expr` copies all fields from `base`, and later fields override earlier ones.

## Union Types and Type Aliases

- **Unions**: `A or B or C` represents a tagged sum type. Variants are deduplicated and canonicalized.
  - Prefer single-field structs (`{ tag Payload }`, constructed as `.{ tag val }`) over two-element tuples (`(:tag, Payload)`) for tagged variants — field names serve as the tag, avoid a separate symbol element, and allow named access (`.tag`) instead of `.1`.
- **Type Aliases**:
  - `type Name TargetType`
  - Parameterized (generic) type aliases: `type Box [T] { val T }`, `type Pair [A, B] (A, B)`.
  - Generic type aliases require explicit type arguments when instantiated (e.g., `Box[s64]`).

## Mutability and Definite Initialization

- `x = expr` declares an **immutable** local binding (type is inferred from `expr`). Reassigning to it is a compile error (`cannot reassign to immutable constant`). Top-level constants use `const x expr` (always type-inferred; use `Cast!(expr)[Type]` when needed).
- `mut x = expr` declares a **mutable** local binding (explicit type annotations are not allowed on local variables; type is inferred from `expr`), which can be reassigned with `=` or compound operators `+=`, `-=`, `*=`, `/=`.

## Implicit Coercions vs. Explicit Casts (`Cast!`)

### Implicit Coercions
1. **Lossless integer widening**: Same signedness and strictly smaller bit width (`u8` -> `u16` -> `u32` -> `u64`, `s8` -> `s16` -> `s32` -> `s64`).
2. **Pointer mutability & opaque**: `T.&mut` -> `T.&`; `opaque.&mut` -> `T.&mut` or `T.&`; `opaque.&` -> `T.&` (never `T.&` -> `T.&mut`).
3. **Array to Slice**: `[N]T` -> `Slice[U]` when `T` is compatible with `U`.
4. **Slice covariance**: `Slice[T]` -> `Slice[U]` when `T` is compatible with `U`.
5. **Atom to `String`**: `:atom` -> `String`.
6. **Struct field reordering**: Two structs with the exact same field names (in any order) coerce implicitly when each matching field pair satisfies implicit coercion. Field names are part of the type and cannot be changed by coercion (use `Cast!` only for explicit structural conversions).
7. **Union widening**: `T` (or sub-union) -> `U1 or U2 or ...` when every source variant uniquely matches a target variant.
8. **`never`**: Coerces to any expected type.

### Explicit Casts (`Cast!(expr)[TargetType, SourceType]` / `expr.Cast!()[TargetType, SourceType]`)
Use prefix `Cast!(expr)[TargetType]` for simple identifiers/literals, and UFCS `expr.Cast!()[TargetType]` when `expr` is a complex expression (such as a function call result, pointer dereference, or arithmetic expression). The second type parameter (`SourceType`) is optional and inferred if omitted; when provided, `expr` is checked/coerced against `SourceType` before casting. Includes all implicit coercions plus:
- **Any integer to any integer**: Signed/unsigned conversions, narrowing, and widening.
- **Pointer / Function <-> Integer**: `Cast!(ptr)[usize]`, `Cast!(0)[usize].Cast!()[opaque.&]`.
- **Struct field reordering & positional casting**: Structs with the same field names (castable field types) in a different order, or matching positional field count with castable field types.
- **Union-to-union / union-to-target**: Allowed if every variant of the source union can cast to the target. (Narrowing a union to one variant uses `match`, not `Cast!`.)

## Tests

- [ok_types](tests/ok_types/main.hart) — Primitives, arrays, slices, structs, tuples, generic type aliases, structural typing.
- [ok_atoms_and_coercion](tests/ok_atoms_and_coercion/main.hart) — Atoms, `:atom` -> `String`, `[N]T` -> `Slice[T]`, spread `...`, compound assignments, lossless widening.
- [err_immutable_reassign](tests/err_immutable_reassign/main.hart) — Rejects reassigning an immutable `=` binding.
- [err_immutable_ptr_write](tests/err_immutable_ptr_write/main.hart) — Rejects writing through `T.&`.
- [err_opaque_deref](tests/err_opaque_deref/main.hart) — Rejects dereferencing `opaque.&`.
