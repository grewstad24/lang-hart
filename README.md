# Hart

Hart is a self-hosted, statically typed systems programming language targeting native executables via MLIR (`func`, `arith`, `scf`, `llvm`), LLVM, and Cosmopolitan Libc (`cosmocc`).

## Why Hart?
- **Portability**: Release builds default to `target = "both"`, producing Cosmopolitan APE binaries that run on `x86_64` and `aarch64` without a VM. Debug builds default to `target = "native"` for fast iteration.
- **Performance**: Native compiled binaries with no garbage collector or managed runtime, lowered through MLIR into LLVM IR and optimized with LLVM.
- **Reliability**: Static type system, escape analysis, explicit error unions (`Result[T, E]`), and deterministic self-hosting (`Stage 2 == Stage 3`).
- **Modularity**: Capability-passing style via explicit `@`-captured parameters (`@logger`, `@fs`, `@heap`, `@src`).

## Quick Start

```sh
just build       # rebuild build/hart using build/hart
just install     # copy build/hart to ~/.local/bin/hart
just test        # run tree-sitter grammar tests + self-host & regression tests
```

Direct CLI commands:

```sh
hart build [build.toml]
hart check [build.toml]
hart run [build.toml]
hart fmt [--check] [files_or_dirs...]
hart version
```

See [docs/README.md](docs/README.md) for the language reference and [style/README.md](style/README.md) for current conventions.
