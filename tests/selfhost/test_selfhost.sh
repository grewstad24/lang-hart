#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

BOOTSTRAP=0
if [[ "${1:-}" == "--bootstrap" ]]; then
    BOOTSTRAP=1
fi

TMP_DIR="$(mktemp -d /tmp/hart-selfhost-test.XXXXXX)"
trap 'rm -rf "$TMP_DIR"' EXIT

STAGE2="$TMP_DIR/hart_stage2"
STAGE3="$TMP_DIR/hart_stage3"

# Keep memory bounded so test runs stay safe.
MAX_VMEM_KB=4194304
DEFAULT_STACK_KB=8192

if [[ "$BOOTSTRAP" -eq 1 || ! -x "build/hart" ]]; then
    echo "[1/5] Bootstrapping Stage 1 (bootstrap Rust compiler -> build/hart)..."
    cargo build --manifest-path bootstrap/Cargo.toml
    timeout 180 ./bootstrap/target/debug/hart build build.toml
    cp -f build/hart "$TMP_DIR/hart_stage1"

    echo "[2/5] Building Stage 2 (Stage 1 -> build/hart)..."
    (
        ulimit -s 32768
        ulimit -v "$MAX_VMEM_KB"
        timeout 60 "$TMP_DIR/hart_stage1" build build.toml >/dev/null
    )
    cp -f build/hart "$STAGE2"
else
    echo "[1/5] Reusing existing build/hart as Stage 2..."
    cp -f build/hart "$STAGE2"
fi

echo "[2/5] Running CLI smoke tests (version, check, run)..."
(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 15 "$STAGE2" version >/dev/null
)

SMOKE_DIR="$TMP_DIR/smoke"
mkdir -p "$SMOKE_DIR"
cat > "$SMOKE_DIR/build.toml" << 'EOF'
binary = "smoke"
output_dir = "out"
profile = "debug"
target = "native"
sources = ["."]
EOF

cat > "$SMOKE_DIR/main.hart" << 'EOF'
mod main
use core::*

type Entry {
    kind u8
    is_dir Bool
}

fun IsPositive (x s64) Bool {
    return if {
        x > 0 => :true
        else => :false
    }
}

fun Classify (d_type u8) Bool {
    return if {
        d_type == 4 => :true
        else => :false
    }
}

fun Main () s32 {
    mut acc = 10
    acc += 5
    acc -= 3
    ok = IsPositive(acc)
    if {
        ok.Not() => return 1
        acc != 12 => return 2
    }
    e_dir = .{ kind Cast!(4)[u8], is_dir if { 4 == 4 => :true else => :false } }
    e_file = .{ kind Cast!(8)[u8], is_dir Classify(8) }
    if {
        e_dir.is_dir != :true => return 3
        e_file.is_dir != :false => return 4
        Classify(4) != :true => return 5
        Classify(1) != :false => return 6
    }
    return 0
}
EOF

(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 30 "$STAGE2" check "$SMOKE_DIR/build.toml" >/dev/null
)
(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 30 "$STAGE2" run "$SMOKE_DIR/build.toml" >/dev/null
)
echo "  smoke + if/Bool regression passed!"

echo "[3/5] Running practical & regression tests (one-line Log/TypeInfo, fs roundtrip, unions)..."
LOG_DIR="$TMP_DIR/log_test"
mkdir -p "$LOG_DIR"
cat > "$LOG_DIR/build.toml" << 'EOF'
binary = "log_test"
output_dir = "out"
profile = "debug"
target = "native"
sources = ["."]
EOF

cat > "$LOG_DIR/main.hart" << 'EOF'
mod main
use core::*

fun Main () s32 {
    @logger = default_logger
    @fs = fs::default_fs.&
    @heap = heap::default_heap.&
    @src = Src!()
    Log(42)
    Log("hello")
    Log(.(1, 2))
    Log(.{ a 1, b "hi" })
    Log(.(:log_info, .{ count 3 }, "ok"))
    return 0
}
EOF

(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 30 "$STAGE2" build "$LOG_DIR/build.toml" >/dev/null
)
LOG_OUT="$(timeout 15 "$LOG_DIR/out/log_test")"
LINE_COUNT="$(printf '%s\n' "$LOG_OUT" | wc -l)"
if [[ "$LINE_COUNT" -ne 5 ]]; then
    echo "FAIL: expected 5 single-line Log outputs, got $LINE_COUNT:" >&2
    printf '%s\n' "$LOG_OUT" >&2
    exit 1
fi
printf '%s\n' "$LOG_OUT" | grep -q '^42$' || { echo "FAIL: Log(42) mismatch" >&2; exit 1; }
printf '%s\n' "$LOG_OUT" | grep -q '^"hello"$' || { echo "FAIL: Log(\"hello\") mismatch" >&2; exit 1; }
printf '%s\n' "$LOG_OUT" | grep -qE '1.*2' || { echo "FAIL: tuple Log mismatch" >&2; exit 1; }
printf '%s\n' "$LOG_OUT" | grep -qE 'a.*1.*hi' || { echo "FAIL: struct Log mismatch" >&2; exit 1; }
printf '%s\n' "$LOG_OUT" | grep -qE ':log_info.*count.*3.*ok' || { echo "FAIL: record Log mismatch" >&2; exit 1; }

FS_DIR="$TMP_DIR/fs_test"
mkdir -p "$FS_DIR"
cat > "$FS_DIR/build.toml" << 'EOF'
binary = "fs_test"
output_dir = "out"
profile = "debug"
target = "native"
sources = ["."]
EOF

PAYLOAD_PATH="$TMP_DIR/payload.txt"
cat > "$FS_DIR/main.hart" << EOF
mod main
use core::*

fun Main () s32 {
    @logger = default_logger
    @fs = fs::default_fs.&
    @heap = heap::default_heap.&
    @src = Src!()
    path = "$PAYLOAD_PATH"
    payload = "hart-fs-roundtrip-0123456789"
    fs::WriteFile(path, payload).Must()
    mut content = fs::ReadFile(path).Must()
    defer heap::VecFree(content.&mut)
    got = heap::VecAsSlice(content)
    if {
        got.len != payload.len => return 1
    }
    repeat got.len using i {
        if {
            got[i] != payload[i] => return 2
        }
    }
    return 0
}
EOF

(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 30 "$STAGE2" build "$FS_DIR/build.toml" >/dev/null
)
timeout 15 "$FS_DIR/out/fs_test"

ERR_DIR="$TMP_DIR/err_union_test"
mkdir -p "$ERR_DIR"
cat > "$ERR_DIR/build.toml" << 'EOF'
binary = "err_union_test"
output_dir = "out"
profile = "debug"
target = "native"
sources = ["."]
EOF

cat > "$ERR_DIR/main.hart" << 'EOF'
mod main
use core::*
use dir

type MyErr :bad or :worse

fun FailWithBad () Result[s32, MyErr] {
    return.(:error, :bad)
}

fun Main () s32 {
    @logger = default_logger
    @fs = fs::default_fs.&
    @heap = heap::default_heap.&
    @src = Src!()
    match FailWithBad() using r {
        s32 => return 1
        Error[MyErr] => :none
    }
    if {
        text::IsAsciiAlpha(65).Not() => return 2
        text::IsAsciiAlpha(97).Not() => return 3
        text::IsAsciiAlnum(97).Not() => return 4
        text::IsAsciiAlpha(48) => return 5
    }
    match dir::Mkdir("/tmp") using mr {
        Error[dir::DirError] => match mr using me {
            (:error, dir::DirError) => match me.1 {
                :already_exists => :none
                else => return 6
            }
            :error => return 7
        }
        else => return 8
    }
    return 0
}
EOF

(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 30 "$STAGE2" build "$ERR_DIR/build.toml" >/dev/null
)
timeout 15 "$ERR_DIR/out/err_union_test"

FMT_FILE="$TMP_DIR/fmt_reg.hart"
printf 'use core::*\n\n\nfun Main () s32 {\n  x=1+2\n  if{\n  x==3=>return 0\n  }\n  return 1\n}\n' > "$FMT_FILE"
if "$STAGE2" fmt --check "$FMT_FILE" >/dev/null 2>&1; then
    echo "FAIL: fmt --check should fail on unformatted file" >&2
    exit 1
fi
"$STAGE2" fmt "$FMT_FILE" >/dev/null
"$STAGE2" fmt --check "$FMT_FILE" >/dev/null

BAD_CALL_DIR="$TMP_DIR/bad_call"
mkdir -p "$BAD_CALL_DIR"
cat > "$BAD_CALL_DIR/build.toml" << 'EOF'
binary = "bad_call"
output_dir = "out"
profile = "debug"
target = "native"
sources = ["."]
EOF

cat > "$BAD_CALL_DIR/main.hart" << 'EOF'
mod main
use core::*

fun TakeInt (x s32) s32 { return x }

fun Main () s32 {
    return TakeInt("oops")
}
EOF

set +e
BAD_OUT="$(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 30 "$STAGE2" build "$BAD_CALL_DIR/build.toml" 2>&1
)"
BAD_RC=$?
set -e
if [[ "$BAD_RC" -ne 1 ]]; then
    echo "FAIL: bad call should exit cleanly with code 1 (not abort), got $BAD_RC:" >&2
    printf '%s\n' "$BAD_OUT" >&2
    exit 1
fi
printf '%s\n' "$BAD_OUT" | grep -q 'argument type mismatch' || { echo "FAIL: missing 'argument type mismatch' log" >&2; printf '%s\n' "$BAD_OUT" >&2; exit 1; }
if printf '%s\n' "$BAD_OUT" | grep -q 'LLVM module verification'; then
    echo "FAIL: LLVM verification error leaked instead of sema error!" >&2
    printf '%s\n' "$BAD_OUT" >&2
    exit 1
fi

UNK_TY_DIR="$TMP_DIR/unk_ty"
mkdir -p "$UNK_TY_DIR"
cat > "$UNK_TY_DIR/build.toml" << 'EOF'
binary = "unk_ty"
output_dir = "out"
profile = "debug"
target = "native"
sources = ["."]
EOF

cat > "$UNK_TY_DIR/main.hart" << 'EOF'
mod main
use core::*
type TypeId usizeee
fun Main () s32 { return 0 }
EOF

set +e
UNK_OUT="$(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 30 "$STAGE2" build "$UNK_TY_DIR/build.toml" 2>&1
)"
UNK_RC=$?
set -e
if [[ "$UNK_RC" -ne 1 ]]; then
    echo "FAIL: unknown type alias should exit cleanly with code 1, got $UNK_RC:" >&2
    printf '%s\n' "$UNK_OUT" >&2
    exit 1
fi
printf '%s\n' "$UNK_OUT" | grep -q 'unknown type' || { echo "FAIL: missing 'unknown type' log" >&2; printf '%s\n' "$UNK_OUT" >&2; exit 1; }
if printf '%s\n' "$UNK_OUT" | grep -q 'LLVM module verification'; then
    echo "FAIL: LLVM verification error leaked on unknown type alias!" >&2
    printf '%s\n' "$UNK_OUT" >&2
    exit 1
fi
echo "  practical & regression tests passed!"

echo "[4/5] Building Stage 3 (build/hart -> build/hart) under default 8 MB stack..."
(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 60 "$STAGE2" build build.toml >/dev/null
)
cp -f build/hart "$STAGE3"

echo "[5/5] Comparing Stage 2 and Stage 3 SHA-256 hashes..."
HASH2="$(sha256sum "$STAGE2" | awk '{print $1}')"
HASH3="$(sha256sum "$STAGE3" | awk '{print $1}')"
echo "  stage2: $HASH2"
echo "  stage3: $HASH3"

if [[ "$HASH2" != "$HASH3" ]]; then
    echo "FAIL: Stage 2 and Stage 3 binary hashes differ!" >&2
    exit 1
fi

echo "PASS: self-host Stage 2 == Stage 3 binary hash match ($HASH2)"
