hart_home := env_var_or_default("HART_HOME", env_var("HOME") / ".hart")

default:
    @just build

run: build
    ./build/hart

embed-assets:
    #!/usr/bin/env bash
    set -euo pipefail
    STAGE="$(mktemp -d /tmp/hart-embed.XXXXXX)"
    trap 'rm -rf "$STAGE"' EXIT
    mkdir -p "$STAGE/cosmo/x86_64" "$STAGE/cosmo/aarch64"
    cp vendor/cosmocc/x86_64-linux-cosmo/lib/{ape-no-modify-self.o,crt.o,ape.lds,libcosmo.a} "$STAGE/cosmo/x86_64/"
    cp vendor/cosmocc/aarch64-linux-cosmo/lib/{crt.o,aarch64.lds,libcosmo.a} "$STAGE/cosmo/aarch64/"
    HOME=/tmp ./vendor/cosmocc/bin/x86_64-linux-cosmo-strip --strip-debug "$STAGE/cosmo/x86_64/ape-no-modify-self.o" "$STAGE/cosmo/x86_64/crt.o" "$STAGE/cosmo/x86_64/libcosmo.a"
    HOME=/tmp ./vendor/cosmocc/bin/aarch64-linux-cosmo-strip --strip-debug "$STAGE/cosmo/aarch64/crt.o" "$STAGE/cosmo/aarch64/libcosmo.a"
    find "$STAGE" -exec touch -d '2026-01-01 00:00:00 UTC' {} +
    if ! head -c 2 build/hart | grep -q '^MZ'; then
        HOME=/tmp ./vendor/cosmocc/bin/apelink -l ./vendor/cosmocc/bin/ape-x86_64.elf -o build/hart.ape build/hart
        mv build/hart.ape build/hart
    fi
    mv build/hart build/hart.zip
    TZ=UTC zip -rqX build/hart.zip std/core
    (cd "$STAGE" && TZ=UTC zip -rqX "$OLDPWD/build/hart.zip" cosmo)
    mv build/hart.zip build/hart

bootstrap:
    cargo build --manifest-path bootstrap/Cargo.toml
    ./bootstrap/target/debug/hart build build.toml
    just embed-assets
    ./build/hart build build.toml
    just embed-assets

build:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ ! -x build/hart ]; then
        just bootstrap
    else
        ./build/hart build build.toml
        just embed-assets
    fi

selfhost:
    ./build/hart build build.toml
    just embed-assets

test: test-grammar test-selfhost
    @echo "All tests passed!"

test-selfhost:
    bash tests/selfhost/test_selfhost.sh

test-selfhost-full:
    bash tests/selfhost/test_selfhost.sh --bootstrap

install: build
    mkdir -p "$HOME/.local/bin"
    cp -f build/hart "$HOME/.local/bin/hart"

setup-home:
    #!/usr/bin/env bash
    set -euo pipefail
    HART_DIR="{{hart_home}}"
    echo "Resetting $HART_DIR ... "
    rm -rf "$HART_DIR"
    mkdir -p "$HART_DIR"
    echo "Installing Cosmopolitan toolchain ... "
    if [ -d "vendor/cosmocc" ]; then
        cp -r vendor/cosmocc "$HART_DIR/cosmocc"
    elif [ -d "$HOME/.local/opt/cosmocc" ]; then
        cp -r "$HOME/.local/opt/cosmocc" "$HART_DIR/cosmocc"
    else
        echo "error: cosmocc not found in 'vendor/cosmocc' or '$HOME/.local/opt/cosmocc'" >&2
        exit 1
    fi
    echo "Hart home setup complete at $HART_DIR"

zed-grammar:
    (cd tree-sitter-hart && npx tree-sitter generate)
    mkdir -p editors/zed/grammars
    rm -rf editors/zed/grammars/hart
    zig cc \
      -target wasm32-wasi \
      -mexec-model=reactor \
      -O3 \
      -fPIC \
      -shared \
      -I tree-sitter-hart/src \
      tree-sitter-hart/src/parser.c \
      -o editors/zed/grammars/hart.wasm
    cp tree-sitter-hart/queries/highlights.scm editors/zed/languages/hart/highlights.scm
    cp tree-sitter-hart/queries/locals.scm editors/zed/languages/hart/locals.scm
    @echo "Zed grammar compiled successfully to editors/zed/grammars/hart.wasm"

zed-ext:
    cd editors/zed && cargo build --target wasm32-wasip2 --release
    cp editors/zed/target/wasm32-wasip2/release/hart_zed.wasm editors/zed/extension.wasm
    @echo "Zed extension compiled successfully to editors/zed/extension.wasm"

test-grammar:
    cd tree-sitter-hart && npx tree-sitter test

stage: install zed-grammar zed-ext
    @echo "Staging complete!"

stage-all: install setup-home zed-grammar zed-ext
    @echo "Full staging complete!"
