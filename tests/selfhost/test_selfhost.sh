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

if [[ "$BOOTSTRAP" -eq 1 || ! -x "hart" ]]; then
    echo "[1/5] Bootstrapping Stage 1 (bootstrap Rust compiler -> hart)..."
    cargo build --manifest-path bootstrap/Cargo.toml
    timeout 180 ./bootstrap/target/debug/hart build debug.toml
    just embed-assets
    cp -f hart "$TMP_DIR/hart_stage1"

    echo "[2/5] Building Stage 2 (Stage 1 -> hart)..."
    (
        ulimit -s 32768
        ulimit -v "$MAX_VMEM_KB"
        timeout 60 "$TMP_DIR/hart_stage1" build debug.toml >/dev/null
    )
    just embed-assets
    cp -f hart "$STAGE2"
else
    echo "[1/5] Reusing existing ./hart as Stage 2..."
    cp -f hart "$STAGE2"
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

cat > "$SMOKE_DIR/build.release.toml" << 'EOF'
binary = "smoke_rel"
output_dir = "out_rel"
profile = "release"
target = "native"
sources = ["."]
EOF
(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 60 "$STAGE2" run "$SMOKE_DIR/build.release.toml" >/dev/null
)
echo "  smoke + if/Bool regression passed (debug + release)!"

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
    Log(.[1, 2])
    Log(.{ a 1, b "hi" })
    Log(.[:log_info, .{ count 3 }, "ok"])
    Log(@logger logger::NoLogger, "should_not_appear")
    Log(@logger logger::JsonLogger, .{ msg "hi", n 7, ok Cast!(:true)[Bool], err Cast!(.{ error :not_found })[Error[fs::FsError]] })
    return 0
}
EOF

(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 30 "$STAGE2" build "$LOG_DIR/build.toml" >/dev/null
)
LOG_OUT="$(timeout 15 "$LOG_DIR/log_test")"
LINE_COUNT="$(printf '%s\n' "$LOG_OUT" | wc -l)"
if [[ "$LINE_COUNT" -ne 6 ]]; then
    echo "FAIL: expected 6 single-line Log outputs (NoLogger silent, JsonLogger 1 line), got $LINE_COUNT:" >&2
    printf '%s\n' "$LOG_OUT" >&2
    exit 1
fi
printf '%s\n' "$LOG_OUT" | grep -q '^42$' || { echo "FAIL: Log(42) mismatch" >&2; exit 1; }
printf '%s\n' "$LOG_OUT" | grep -q '^"hello"$' || { echo "FAIL: Log(\"hello\") mismatch" >&2; exit 1; }
printf '%s\n' "$LOG_OUT" | grep -qE '1.*2' || { echo "FAIL: tuple Log mismatch" >&2; exit 1; }
printf '%s\n' "$LOG_OUT" | grep -qE 'a.*1.*hi' || { echo "FAIL: struct Log mismatch" >&2; exit 1; }
printf '%s\n' "$LOG_OUT" | grep -qE ':log_info.*count.*3.*ok' || { echo "FAIL: record Log mismatch" >&2; exit 1; }
if printf '%s\n' "$LOG_OUT" | grep -q 'should_not_appear'; then
    echo "FAIL: NoLogger produced output!" >&2
    exit 1
fi
printf '%s\n' "$LOG_OUT" | grep -q '{"msg":"hi","n":7,"ok":true,"err":{"error":"not_found"}}' || { echo "FAIL: JsonLogger mismatch:" >&2; printf '%s\n' "$LOG_OUT" >&2; exit 1; }

# Comprehensive std/core sanity test (heap, text, math, misc, error)
STDCORE_DIR="$TMP_DIR/stdcore_test"
mkdir -p "$STDCORE_DIR"
cat > "$STDCORE_DIR/build.toml" << 'EOF'
binary = "stdcore_test"
output_dir = "out"
profile = "debug"
target = "native"
sources = ["."]
EOF
cat > "$STDCORE_DIR/main.hart" << 'EOF'
mod main
use core::*

fun Main () s32 {
    @logger = default_logger
    @fs = fs::default_fs.&
    @heap = heap::default_heap.&
    @src = Src!()

    # math: arithmetic & bounds
    if {
        Add(3, 4) != 7 => return 1
        Sub(10, 4) != 6 => return 2
        Mul(6, 7) != 42 => return 3
        Div(20, 4) != 5 => return 4
        Min(3, 9) != 3 => return 5
        Max(3, 9) != 9 => return 6
        Abs(0 - 7) != 7 => return 7
        Clamp(15, 0, 10) != 10 => return 8
        Clamp(0 - 5, 0, 10) != 0 => return 9
    }

    # math: boolean gates
    if {
        Not(:true) => return 10
        Not(:false).Not() => return 11
        And(:true, :false) => return 12
        Or(:false, :true).Not() => return 13
        Xor(:true, :true) => return 14
        Xor(:true, :false).Not() => return 15
        Nand(:true, :true) => return 16
        Nor(:false, :false).Not() => return 17
        Xnor(:false, :false).Not() => return 18
        Implies(:true, :false) => return 19
        Implies(:false, :false).Not() => return 20
    }

    # misc: pointer arithmetic
    raw = heap::Alloc(.{ size Cast!(32)[usize], align Cast!(8)[usize] }).Must(@src Src!())
    defer heap::Dealloc(raw).Discard()
    p0 = raw.ptr.Cast!()[opaque.&]
    p1 = PtrAddBytes(p0, 16)
    if {
        PtrDiffBytes(p1, p0) != 16 => return 21
        PtrSubBytes(p1, 16).Cast!()[usize] != p0.Cast!()[usize] => return 22
    }

    # heap & vec
    mut v = heap::EmptyMutVec()[s64]
    defer heap::MutVecFree(v.&mut)
    heap::VecReserve(v.&mut, 8).Must(@src Src!())
    heap::VecPush(v.&mut, 10).Must(@src Src!())
    heap::VecPush(v.&mut, 20).Must(@src Src!())
    heap::VecPush(v.&mut, 30).Must(@src Src!())
    if {
        v.len != 3 => return 23
    }
    match heap::MutVecGet(v, 1) using g {
        s64 => if { g != 20 => return 24 }
        :none => return 25
    }
    match heap::VecPop(v.&mut) using pv {
        s64 => if { pv != 30 => return 26 }
        :none => return 27
    }
    heap::VecClear(v.&mut)
    if {
        v.len != 0 => return 28
    }
    np = heap::New(99).Must(@src Src!())
    defer heap::Dealloc(np).Discard()
    if {
        np.ptr.* != 99 => return 29
    }
    raw_buf = heap::Alloc(.{ size 64, align 8 }).Must(@src Src!())
    defer heap::Dealloc(raw_buf).Discard()

    # text: comparison, search, slicing, trimming, ASCII, int parse/format
    if {
        text::IsEmpty("").Not() => return 30
        text::Eq("abc", "abc").Not() => return 31
        text::Eq("abc", "abd") => return 32
        text::StartsWith("hart-lang", "hart").Not() => return 33
        text::EndsWith("hart-lang", "lang").Not() => return 34
        text::Contains("hart-lang", "t-l").Not() => return 35
        text::Eq(text::Trim("  hi \t\n"), "hi").Not() => return 36
        text::Eq(text::Take("abcdef", 3), "abc").Not() => return 37
        text::Eq(text::Drop("abcdef", 3), "def").Not() => return 38
        match text::StripPrefix("pre_ok", "pre_") using sp {
            String => text::Eq(sp, "ok").Not()
            :none => :true
        } => return 39
        match text::StripSuffix("ok.hart", ".hart") using ss {
            String => text::Eq(ss, "ok").Not()
            :none => :true
        } => return 40
        text::IsAsciiWhitespace(32).Not() => return 41
        text::IsAsciiDigit(55).Not() => return 42
        text::IsAsciiAlpha(65).Not() => return 43
        text::IsAsciiAlnum(122).Not() => return 44
        text::Count("banana", "an") != 2 => return 45
    }
    match text::IndexOf("abcdef", "cd") using idx {
        usize => if { idx != 2 => return 46 }
        :none => return 47
    }
    match text::LastIndexOf("ababa", "ba") using idx {
        usize => if { idx != 3 => return 48 }
        :none => return 49
    }
    mut ds = text::EmptyMutDynamicString()
    defer text::MutFree(ds.&mut)
    text::Push(ds.&mut, "val=").Must(@src Src!())
    text::PushU64(ds.&mut, 42).Must(@src Src!())
    if {
        text::Eq(text::MutAsString(ds), "val=42").Not() => return 50
    }
    match text::ParseU64("12345") using num {
        u64 => if { num != 12345 => return 51 }
        else => return 52
    }
    match text::ParseS64("-99") using snum {
        s64 => if { snum != (0 - 99) => return 53 }
        else => return 54
    }

    # pretty: ToString
    mut ps = ToString(Cast!(123)[s64]).Must(@src Src!())
    defer heap::VecFree(ps.&mut)
    if {
        text::Contains(heap::VecAsSlice(ps), "123").Not() => return 55
    }

    # fs: AppendToFile + ReadFile
    tmp_p = "/tmp/hart_stdcore_append.txt"
    fs::WriteFile(tmp_p, "hello").Must(@src Src!())
    fs::AppendToFile(tmp_p, " world").Must(@src Src!())
    mut fdata = fs::ReadFile(tmp_p).Must(@src Src!())
    defer heap::VecFree(fdata.&mut)
    if {
        text::Eq(heap::VecAsSlice(fdata), "hello world").Not() => return 56
    }

    return 0
}
EOF
(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 30 "$STAGE2" build "$STDCORE_DIR/build.toml" >/dev/null
)
timeout 15 "$STDCORE_DIR/stdcore_test"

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
timeout 15 "$FS_DIR/fs_test"

ERR_DIR="$TMP_DIR/err_union_test"
mkdir -p "$ERR_DIR"
cat > "$ERR_DIR/build.toml" << EOF
binary = "err_union_test"
output_dir = "out"
profile = "debug"
target = "native"
sources = [".", "$ROOT_DIR/std/provisional/dir"]
EOF

cat > "$ERR_DIR/main.hart" << 'EOF'
mod main
use core::*
use dir

type MyErr :bad or :worse

fun FailWithBad () Result[s32, MyErr] {
    return.{ error :bad }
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
            ErrorWithReason[dir::DirError] => match me.error {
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
timeout 15 "$ERR_DIR/err_union_test"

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

# Tuples removed regression: reject tuple literals .(...) and tuple types (A, B)
NO_TUP_EXPR_DIR="$TMP_DIR/no_tup_expr"
mkdir -p "$NO_TUP_EXPR_DIR"
cat > "$NO_TUP_EXPR_DIR/build.toml" << 'EOF'
binary = "no_tup_expr"
output_dir = "out"
profile = "debug"
target = "native"
sources = ["."]
EOF
cat > "$NO_TUP_EXPR_DIR/main.hart" << 'EOF'
mod main
use core::*
fun Main () s32 {
    x = .(1, 2)
    return 0
}
EOF
set +e
TUP_E_OUT="$(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 30 "$STAGE2" check "$NO_TUP_EXPR_DIR/build.toml" 2>&1
)"
TUP_E_RC=$?
set -e
if [[ "$TUP_E_RC" -ne 1 ]]; then
    echo "FAIL: tuple literal should fail cleanly with exit 1, got $TUP_E_RC:" >&2
    printf '%s\n' "$TUP_E_OUT" >&2
    exit 1
fi
printf '%s\n' "$TUP_E_OUT" | grep -q 'tuples have been removed' || { echo "FAIL: missing tuple literal removal diagnostic:" >&2; printf '%s\n' "$TUP_E_OUT" >&2; exit 1; }

NO_TUP_TY_DIR="$TMP_DIR/no_tup_ty"
mkdir -p "$NO_TUP_TY_DIR"
cat > "$NO_TUP_TY_DIR/build.toml" << 'EOF'
binary = "no_tup_ty"
output_dir = "out"
profile = "debug"
target = "native"
sources = ["."]
EOF
cat > "$NO_TUP_TY_DIR/main.hart" << 'EOF'
mod main
use core::*
type Pair (s64, s64)
fun Main () s32 { return 0 }
EOF
set +e
TUP_T_OUT="$(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 30 "$STAGE2" check "$NO_TUP_TY_DIR/build.toml" 2>&1
)"
TUP_T_RC=$?
set -e
if [[ "$TUP_T_RC" -ne 1 ]]; then
    echo "FAIL: tuple type should fail cleanly with exit 1, got $TUP_T_RC:" >&2
    printf '%s\n' "$TUP_T_OUT" >&2
    exit 1
fi
printf '%s\n' "$TUP_T_OUT" | grep -q 'tuples have been removed' || { echo "FAIL: missing tuple type removal diagnostic:" >&2; printf '%s\n' "$TUP_T_OUT" >&2; exit 1; }

# Multiple single-field struct variants in a union (EmitStructExpr field-name regression)
TAG_UNION_DIR="$TMP_DIR/tag_union"
mkdir -p "$TAG_UNION_DIR"
cat > "$TAG_UNION_DIR/build.toml" << 'EOF'
binary = "tag_union"
output_dir = "out"
profile = "debug"
target = "native"
sources = ["."]
EOF
cat > "$TAG_UNION_DIR/main.hart" << 'EOF'
mod main
use core::*
type Item :empty or { num s64 } or { text String } or { flag Bool }
fun Classify (it Item) s32 {
    return match it {
        :empty => 1
        { num s64 } => 2
        { text String } => 3
        { flag Bool } => 4
    }
}
fun Main () s32 {
    if {
        Classify(:empty) != 1 => return 1
        Classify(.{ num 7 }) != 2 => return 2
        Classify(.{ text "hi" }) != 3 => return 3
        Classify(.{ flag :true }) != 4 => return 4
    }
    return 0
}
EOF
(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 30 "$STAGE2" build "$TAG_UNION_DIR/build.toml" >/dev/null
)
timeout 15 "$TAG_UNION_DIR/tag_union"
echo "  practical & regression tests passed!"

echo "[4/5] Building Stage 3 (./hart -> ./hart) under default 8 MB stack..."
rm -rf build/cache
(
    ulimit -s "$DEFAULT_STACK_KB"
    ulimit -v "$MAX_VMEM_KB"
    timeout 60 "$STAGE2" build debug.toml >/dev/null
)
just embed-assets
cp -f hart "$STAGE3"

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
