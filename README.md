# Hart

Hart is a self-hosted, statically typed systems language targeting static Linux `x86_64` binaries via MLIR (`func`, `arith`, `scf`, `cf`, `llvm`), LLVM 22, musl libc, and `mold`. `std/core`, `musl`, and `mold` are embedded directly in the compiler binary so builds stay self-contained with no host linker or libc dependency.

It is early-stage software aimed at early adopters and contributors interested in fast native runtimes and fast edit-compile-run loops.

## Why?

1. **Performance**: No garbage collector or managed runtime. Release builds compile the whole program into a single module lowered through MLIR into LLVM IR with `-O3`, host CPU/features, `Reloc::Static`, `CodeModel::Small`, `NoUnwind`, non-`main` internalization, `MergeFunctions`, and `InlinerThreshold = 1000`.
2. **Fast compilation**: Debug builds use per-function (and per-file `.globals.o`) incremental caching with structural AST/type and dependency-scoped module interface hashing, parallel `fork()` worker compilation across CPU cores, direct embedded `mold` linking, and a project-level fingerprint fast path for no-op rebuilds.
3. **Modularity**: Runtime dependencies (`@logger`, `@fs`, `@heap`, `@proc`, `@src`) are passed explicitly as capabilities, so loggers, allocators, filesystems, and process runners can be swapped locally or mocked in tests without hidden globals.
4. **Reliability**: Static type checking, compile-time stack-pointer escape analysis, exhaustive `match` over unions, exception-less `Result[T, E]` error handling that forbids silently discarding errors, no implicit operator precedence, and deterministic self-hosting (`Stage 2 == Stage 3`).

## Example

```hart
mod main
use core::*

fun Main () :none {
    @fs = fs::default_fs.&       # filesystem capability for output
    @heap = heap::default_heap.& # allocator capability for formatting
    @logger = default_logger     # logging capability (uses @fs and @heap)
    Log("hello, world")          # logs the value via @logger using compile-time TypeInfo
}
```

## Getting started

Requirements on Linux `x86_64`: `just`, `zip`, `clang` (only for rebuilding C/C++ deps), and `cargo` (only if cold-bootstrapping from `bootstrap/`).

```sh
just build       # rebuild ./hart (debug) using ./hart
just release     # rebuild ./hart (release) using ./hart
just install     # copy ./hart to ~/.local/bin/hart
just test        # run tree-sitter grammar tests and self-host/regression suite
just bootstrap   # cold-bootstrap ./hart from bootstrap/ (Rust)
```

CLI commands:

```sh
hart build <config.toml>
hart check <config.toml>
hart run <config.toml>
hart fmt [--check] [files_or_dirs...]
hart version
```

### Config TOML

Pass any config file explicitly (the repo includes `debug.toml` and `release.toml`). The compiled binary is written adjacent to the config file; `output_dir` holds only the incremental cache, so `rm -rf build/` is safe.

```toml
binary = "hart"
output_dir = "build"
profile = "debug"      # "debug" (per-function incremental + parallel + mold) or "release" (single-module -O3 + mold)
target = "native"
sources = ["src", "std/mlir", "std/provisional"]
```

### Repository layout

| Path | Contents |
| :--- | :--- |
| `src/` | Self-hosted compiler (`ast`, `token`, `parser`, `sema`, `format`, `fmt`, `cache`, `codegen`, `config`, `driver`, `main`) |
| `std/core/` | Core library embedded in the binary (`error`, `fs`, `libc-os-fs`, `heap`, `libc-os-heap`, `proc`, `libc-os-proc`, `log`, `stdout-logger`, `json-logger`, `no-logger`, `math`, `misc`, `pretty`, `text`) |
| `std/mlir/` | Typed MLIR bindings (`api.hart`, `mlir.hart`, `hart_mlir.cpp`) and precompiled archive (`precomp/`) |
| `std/provisional/` | Provisional libraries (`arena`, `ascii`, `cstr`, `dir`, `hash`, `json`, `llvm`, `path`, `toml`, `zip`) |
| `vendor/` | Unmodified third-party toolchains (`musl`, `mold`, `llvm-project`) |
| `bootstrap/` | Minimal Rust bootstrap compiler (`build` only, `-O0`, `musl` + `mold`) |
| `tests/selfhost/` | Self-host reproducibility (`Stage 2 == Stage 3`) and regression tests |
| `tree-sitter-hart/` | Tree-sitter grammar and corpus tests |
| `docs/` | [Language reference](docs/README.md) and topic tests |
| `style/` | [Style guide](style/README.md) |
