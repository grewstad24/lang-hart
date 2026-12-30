# Hart

Hart is a self-hosted, statically typed systems language targeting static Linux `x86_64` binaries via MLIR (`func`, `arith`, `scf`, `llvm`), LLVM 22, musl libc, and `mold` (with ThinLTO + `ld.lld` in release builds).

It is early-stage software aimed at early adopters and contributors interested in fast native runtimes and fast edit-compile-run loops.

## Why?

1. **Performance**: No garbage collector or managed runtime. Release builds lower through MLIR into LLVM IR with non-`main` internalization, ThinLTO (`--lto-O3`), and whole-program optimization.
2. **Fast compilation**: Debug builds use coarse-grained per-file `.o` caching keyed by content and interface hashes, parallel `fork()` worker compilation across all CPU cores, direct `mold` linking, and a project-level fingerprint fast path for no-op rebuilds.
3. **Modularity**: Runtime dependencies (`@logger`, `@fs`, `@heap`, `@proc`, `@src`) are passed explicitly as capabilities, so loggers, allocators, filesystems, and process runners can be swapped locally or mocked in tests without hidden globals.
4. **Reliability**: Static type checking, compile-time stack-pointer escape analysis, exhaustive `match` over unions, exception-less `Result[T, E]` error handling that forbids silently discarding errors, no implicit operator precedence, and deterministic self-hosting (`Stage 2 == Stage 3`).

## Getting started

Requirements on Linux `x86_64`: `just`, `zip`, `clang` (for rebuilding C/C++ deps), and `cargo` (only if cold-bootstrapping from `bootstrap/`).

```sh
just build       # rebuild ./hart using ./hart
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

### `build.toml`

The compiled binary is written adjacent to `build.toml`. `output_dir` holds only the incremental cache, so `rm -rf build/` is safe.

```toml
binary = "hart"
output_dir = "build"
profile = "debug"      # "debug" (incremental + parallel + mold) or "release" (-O3 + ThinLTO + ld.lld)
target = "native"
sources = ["src", "std/provisional"]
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
