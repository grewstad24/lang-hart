hart_home := env_var_or_default("HART_HOME", env_var("HOME") / ".hart")

default:
    @just build

run: build
    ./hart

embed-assets:
    #!/usr/bin/env bash
    set -euo pipefail
    STAGE="$(mktemp -d /tmp/hart-embed.XXXXXX)"
    trap 'rm -rf "$STAGE"' EXIT
    mkdir -p "$STAGE/musl/x86_64"
    cp vendor/musl-install/lib/{crt1.o,crti.o,crtn.o,libc.a} "$STAGE/musl/x86_64/"
    cp vendor/mold/bin/mold "$STAGE/mold"
    find "$STAGE" -exec touch -d '2026-01-01 00:00:00 UTC' {} +
    # Use stored (-0) zip entries so Hart's native zip reader loads them directly from /proc/self/exe
    TZ=UTC zip -0 -rqX "$STAGE/assets.zip" std/core
    (cd "$STAGE" && TZ=UTC zip -0 -rqX "$STAGE/assets.zip" musl mold)
    cat "$STAGE/assets.zip" >> hart
    zip -qA hart || true

bootstrap:
    cargo build --manifest-path bootstrap/Cargo.toml
    ./bootstrap/target/debug/hart build debug.toml
    just embed-assets
    ./hart build debug.toml
    just embed-assets

build:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ ! -x hart ]; then
        just bootstrap
    else
        ./hart build debug.toml
        just embed-assets
    fi

release:
    ./hart build release.toml
    just embed-assets

selfhost:
    ./hart build debug.toml
    just embed-assets

test: test-grammar test-selfhost
    @echo "All tests passed!"

test-selfhost:
    bash tests/selfhost/test_selfhost.sh

test-selfhost-full:
    bash tests/selfhost/test_selfhost.sh --bootstrap

install: build
    mkdir -p "$HOME/.local/bin"
    cp -f hart "$HOME/.local/bin/hart"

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
