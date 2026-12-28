use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);
static SHARED_STD_BUILD: OnceLock<PathBuf> = OnceLock::new();
static SHARED_STD_BUILD_DEBUG: OnceLock<PathBuf> = OnceLock::new();

fn shared_std_build() -> &'static PathBuf {
    SHARED_STD_BUILD.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("hart_test_std_cache_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("main.hart"),
            "use core::*\nfun Main () s32 { return 0 }\n",
        )
        .unwrap();
        let out_dir = dir.join("out");
        hart::driver::compile_project_to(&dir, &out_dir)
            .expect("shared std cache warm-up failed");
        dir.join("build")
    })
}

fn shared_std_build_debug() -> &'static PathBuf {
    SHARED_STD_BUILD_DEBUG.get_or_init(|| {
        let dir =
            std::env::temp_dir().join(format!("hart_test_std_cache_dbg_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("main.hart"),
            "use core::*\nfun Main () s32 { return 0 }\n",
        )
        .unwrap();
        fs::write(
            dir.join("build.toml"),
            "profile = \"debug\"\ntarget = \"native\"\noutput = \"out\"\nbinary = \"main\"\nsources = [\".\"]\n",
        )
        .unwrap();
        let toml_path = hart::config::resolve_build_toml(Some(&dir)).unwrap();
        hart::driver::compile_from_build_toml(&toml_path, false)
            .expect("shared debug std cache warm-up failed");
        dir.join("build")
    })
}

fn copy_cached_file(src: &Path, dst: &Path) {
    if dst.exists() {
        return;
    }
    let _ = fs::copy(src, dst);
}

fn seed_std_build_from(cache: &Path, build_dir: &Path) {
    let _ = fs::create_dir_all(build_dir);
    let Ok(entries) = fs::read_dir(cache) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !(name_str.starts_with("std")
            && (name_str.ends_with(".hart-h") || name_str.ends_with(".fns")))
        {
            continue;
        }
        let src_path = entry.path();
        let dst_path = build_dir.join(&name);
        if src_path.is_dir() {
            let _ = fs::create_dir_all(&dst_path);
            if let Ok(sub_entries) = fs::read_dir(&src_path) {
                for sub in sub_entries.flatten() {
                    let sub_src = sub.path();
                    if sub_src.is_file() {
                        copy_cached_file(&sub_src, &dst_path.join(sub.file_name()));
                    }
                }
            }
        } else if src_path.is_file() {
            copy_cached_file(&src_path, &dst_path);
        }
    }
}

fn seed_std_build(build_dir: &Path) {
    seed_std_build_from(shared_std_build(), build_dir);
}

fn seed_std_build_debug(build_dir: &Path) {
    seed_std_build_from(shared_std_build_debug(), build_dir);
}

fn compile_project_cached(project_dir: &Path, output_dir: &Path) -> Result<PathBuf, String> {
    seed_std_build(&project_dir.join("build"));
    hart::driver::compile_project_to(project_dir, output_dir)
}

fn temp_out_dir(name: &str) -> PathBuf {
    let id = TEST_COUNTER.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!(
        "hart_e2e_{}_{}_{}",
        name,
        std::process::id(),
        id
    ))}

fn assert_dir_ok(rel_dir: &str) {
    let path = Path::new("docs").join(rel_dir);
    let sanitized = rel_dir.replace('/', "_");
    let out_dir = temp_out_dir(&sanitized);
    let _ = fs::remove_dir_all(&out_dir);

    let bin_path = match compile_project_cached(&path, &out_dir) {
        Ok(p) => p,
        Err(err) => {
            let _ = fs::remove_dir_all(&out_dir);
            panic!("expected '{}' to compile cleanly, but failed with:\n{}", rel_dir, err);
        }
    };

    let output = Command::new("sh")
        .env("HOME", std::env::temp_dir())
        .arg(&bin_path)
        .output()
        .unwrap_or_else(|e| panic!("failed to execute '{}': {}", bin_path.display(), e));
    let _ = fs::remove_dir_all(&out_dir);

    assert!(
        output.status.success(),
        "compiled binary for '{}' failed with status {}:\nstdout: {}\nstderr: {}",
        rel_dir,
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );}

fn assert_dir_err(rel_dir: &str, expected_substr: &str) {
    let path = Path::new("docs").join(rel_dir);
    let sanitized = rel_dir.replace('/', "_");
    let out_dir = temp_out_dir(&sanitized);
    let _ = fs::remove_dir_all(&out_dir);

    let res = compile_project_cached(&path, &out_dir);
    let _ = fs::remove_dir_all(&out_dir);

    match res {
        Ok(_) => panic!(
            "expected '{}' to fail with '{}', but it compiled successfully",
            rel_dir, expected_substr
        ),
        Err(err) => {
            assert!(
                err.contains(expected_substr),
                "expected '{}' error containing '{}', got:\n{}",
                rel_dir,
                expected_substr,
                err
            );
        }
    }}

#[test]
fn ok_types() {
    assert_dir_ok("types_and_casting/tests/ok_types");}

#[test]
fn ok_atoms_and_coercion() {
    assert_dir_ok("types_and_casting/tests/ok_atoms_and_coercion");}

#[test]
fn ok_control_flow() {
    assert_dir_ok("control_flow/tests/ok_control_flow");}

#[test]
fn ok_for_and_defer() {
    assert_dir_ok("control_flow/tests/ok_for_and_defer");}

#[test]
fn ok_def_intrinsics() {
    assert_dir_ok("functions_and_intrinsics/tests/ok_def_intrinsics");}

#[test]
fn ok_modules() {
    assert_dir_ok("modules_and_namespaces/tests/ok_modules");}

#[test]
fn ok_escape_safe() {
    assert_dir_ok("escape_analysis/tests/ok_escape_safe");}

#[test]
fn ok_stdcore() {
    assert_dir_ok("stdcore/tests/ok_stdcore");}

#[test]
fn err_impl_uninitialized() {
    assert_dir_err(
        "functions_and_intrinsics/tests/err_impl_uninitialized",
        "captured variable '@logger' is not defined in this scope",
    );}

#[test]
fn err_opaque_deref() {
    assert_dir_err("types_and_casting/tests/err_opaque_deref", "cannot dereference untyped pointer 'opaque.&'");}

#[test]
fn err_if_non_bool() {
    assert_dir_err("control_flow/tests/err_if_non_bool", "condition must evaluate to Bool");}

#[test]
fn err_match_non_exhaustive() {
    assert_dir_err("control_flow/tests/err_match_non_exhaustive", "non-exhaustive match expression");}

#[test]
fn err_break_outside_loop() {
    assert_dir_err("control_flow/tests/err_break_outside_loop", "'break' outside of loop");}

#[test]
fn err_continue_outside_loop() {
    assert_dir_err("control_flow/tests/err_continue_outside_loop", "'continue' outside of loop");}

#[test]
fn err_yield_type_mismatch() {
    assert_dir_err("control_flow/tests/err_yield_type_mismatch", "return type mismatch");}

#[test]
fn err_caller_outside_def() {
    assert_dir_err(
        "functions_and_intrinsics/tests/err_caller_outside_def",
        "unknown identifier '@src'",
    );}

#[test]
fn err_main_is_def() {
    assert_dir_err(
        "functions_and_intrinsics/tests/err_main_is_def",
        "Slice[String]",
    );}

#[test]
fn err_discard_error() {
    assert_dir_err("control_flow/tests/err_discard_error", "may be an error and cannot be discarded");}

#[test]
fn err_immutable_reassign() {
    assert_dir_err("types_and_casting/tests/err_immutable_reassign", "cannot reassign to immutable constant");}

#[test]
fn err_immutable_ptr_write() {
    assert_dir_err("types_and_casting/tests/err_immutable_ptr_write", "cannot mutate through immutable pointer");}

#[test]
fn err_uninitialized_read() {
    assert_dir_err(
        "types_and_casting/tests/err_uninitialized_read",
        "expected '=', found 's32'",
    );}

#[test]
fn err_escape_return() {
    assert_dir_err(
        "escape_analysis/tests/err_escape_return",
        "pointer to local stack variable cannot escape function via return",
    );}

#[test]
fn err_escape_alias() {
    assert_dir_err(
        "escape_analysis/tests/err_escape_alias",
        "pointer to local stack variable cannot escape function via return",
    );}

#[test]
fn err_escape_reassign() {
    assert_dir_err(
        "escape_analysis/tests/err_escape_reassign",
        "pointer to local stack variable cannot escape function via return",
    );}

#[test]
fn err_escape_struct() {
    assert_dir_err(
        "escape_analysis/tests/err_escape_struct",
        "pointer to local stack variable cannot escape function via return",
    );}

#[test]
fn err_escape_tuple() {
    assert_dir_err(
        "escape_analysis/tests/err_escape_tuple",
        "pointer to local stack variable cannot escape function via return",
    );}

#[test]
fn err_escape_union() {
    assert_dir_err(
        "escape_analysis/tests/err_escape_union",
        "pointer to local stack variable cannot escape function via return",
    );}

#[test]
fn err_escape_cast() {
    assert_dir_err(
        "escape_analysis/tests/err_escape_cast",
        "pointer to local stack variable cannot escape function via return",
    );}

#[test]
fn err_escape_out_param() {
    assert_dir_err(
        "escape_analysis/tests/err_escape_out_param",
        "cannot store pointer to local stack variable into dereferenced pointer",
    );}

#[test]
fn ok_inline_comments() {
    let src = "fun Add (a # first # i32, b # second # i32) i32 # eol\n {\n    let s = \"a # b\"\n    return a + b # done #\n}";
    let tokens = hart::syntax::Lexer::new(src.to_string())
        .tokenize()
        .expect("inline comments should lex cleanly");
    assert!(tokens.contains(&hart::syntax::Token::Func));
    assert!(tokens.contains(&hart::syntax::Token::Return));
    assert!(tokens.contains(&hart::syntax::Token::Identifier("i32".to_string())));
    assert!(tokens.contains(&hart::syntax::Token::String(b"a # b".to_vec())));
    assert!(!tokens.contains(&hart::syntax::Token::Identifier("first".to_string())));
    assert!(!tokens.contains(&hart::syntax::Token::Identifier("eol".to_string())));
}

fn parse_hart_str(src: &str) -> Result<hart::syntax::ParsedFile, String> {
    let tokens = hart::syntax::Lexer::new(src.to_string()).tokenize()?;
    let mut parser = hart::syntax::Parser::new(tokens);
    parser.parse_file_declarations("test.hart")
}

#[test]
fn err_casing_enforcement() {
    // Functions (including external `from` functions) must be PascalCase
    assert!(parse_hart_str("fun bad_name () :none {}").unwrap_err().contains("must be PascalCase"));
    assert!(parse_hart_str("fun badName () :none {}").unwrap_err().contains("must be PascalCase"));
    assert!(parse_hart_str("fun c_func_name (x s32) s32 from \"c_func_name\"\npub { c_func_name }").unwrap_err().contains("must be PascalCase"));

    // Type names must be PascalCase
    assert!(parse_hart_str("type my_type s32").unwrap_err().contains("must be PascalCase"));
    assert!(parse_hart_str("type Box<t> = { val: t }").is_err());

    // Constants, variables, parameters, fields, modules, and atoms must be snake_case
    assert!(parse_hart_str("const MyConst 1").unwrap_err().contains("must be snake_case"));
    assert!(parse_hart_str("fun Main () :none { myVar = 1 }").unwrap_err().contains("must be snake_case"));
    assert!(parse_hart_str("fun Main () :none { mut MyVar = 1 }").unwrap_err().contains("must be snake_case"));
    assert!(parse_hart_str("fun Foo (BadParam s32) :none {}").unwrap_err().contains("must be snake_case"));
    assert!(parse_hart_str("type Foo { BadField s32 }").unwrap_err().contains("must be snake_case"));
    assert!(parse_hart_str("mod MyMod").unwrap_err().contains("must be snake_case"));

    // External `from` functions use PascalCase in Hart and a string linker symbol after `from`
    assert!(parse_hart_str("fun CFuncName (x s32) s32 from \"c_func_name\"\npub { CFuncName }").is_ok());
    // Constants are always type-inferred
    assert!(parse_hart_str("const inferred_c 42\npub { inferred_c }").is_ok());
    assert!(parse_hart_str("const typed_c s32 42").is_err());
}

#[test]
fn err_diagnostic_preserves_aliases() {
    let dir = temp_out_dir("err_diagnostic_preserves_aliases");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let main_hart = dir.join("main.hart");
    fs::write(
        &main_hart,
        "use core::*\nfun TakeStr (s String) :none {}\nfun Main () :none {\n    TakeStr(123)\n}\n",
    )
    .unwrap();
    let err = hart::driver::check_project(&dir).unwrap_err();
    assert!(
        err.contains("expected String, found s32"),
        "expected alias 'String' in diagnostic, got:\n{}",
        err
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn err_ambiguous_operator_chaining() {
    // Same-operator chaining is allowed
    assert!(parse_hart_str("fun Main () s32 { 1 + 2 + 3 }").is_ok());
    assert!(parse_hart_str("fun Main () s32 { 2 * 3 * 4 }").is_ok());
    assert!(parse_hart_str("fun Main () s32 { (1 + 2) * 3 }").is_ok());
    assert!(parse_hart_str("fun Main () :true or :false { (1 + 2) == 3 }").is_ok());

    // Mixing different operators without parentheses is rejected
    assert!(parse_hart_str("fun Main () s32 { 1 + 2 * 3 }")
        .unwrap_err()
        .contains("ambiguous operator chaining without parentheses"));
    assert!(parse_hart_str("fun Main () s32 { 1 + 2 - 3 }")
        .unwrap_err()
        .contains("ambiguous operator chaining without parentheses"));
    assert!(parse_hart_str("fun Main () s32 { 4 * 2 / 2 }")
        .unwrap_err()
        .contains("ambiguous operator chaining without parentheses"));
    assert!(parse_hart_str("fun Main () :true or :false { 1 + 2 == 3 }")
        .unwrap_err()
        .contains("ambiguous operator chaining without parentheses"));
}

#[test]
fn inferred_variables_and_eq_operator() {
    assert!(parse_hart_str("fun Main () :none { x = 1\n mut y = 2\n y = x }").is_ok());
    assert!(parse_hart_str("fun Main () :true or :false { 1 == 1 }").is_ok());
    assert!(parse_hart_str("fun Main () :none { mut x s32 = 1 }")
        .unwrap_err()
        .contains("expected '=', found 's32'"));
}

#[test]
fn generic_must_explicit_and_inferred() {
    let dir = temp_out_dir("generic_must_explicit_and_inferred");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        "use core::*\nfun Second [A, B] (a A, b B) B { return b }\nfun Main () :none {\n    @logger = default_logger\n    @fs = fs::default_fs.&\n    @heap = heap::default_heap.&\n    @src = Src!()\n    ToString(\"partial_first\").Must()[heap::Vec[u8]]\n    ToString(\"partial_short\").Must()[heap::Vec[u8], _]\n    ToString(\"explicit_inferred\").Must()[_, _]\n    ToString(\"inferred\").Must()\n    Second(\"hi\", 42)[String]\n    Second(\"hi\", 42)[_, s32]\n}\n",
    )
    .unwrap();
    let out_dir = temp_out_dir("generic_must_out");
    let _ = fs::remove_dir_all(&out_dir);
    let res = compile_project_cached(&dir, &out_dir);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(res.is_ok(), "expected Must explicit and inferred to compile, got: {:?}", res.err());
}

#[test]
fn generic_type_explicit() {
    let dir = temp_out_dir("generic_type_explicit");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        "use core::*\ntype Pair [A, B] { first A, second B }\nfun Helper (@src SourceLocation, x s32) s32 { return x }\nfun Main () s32 {\n    p =.{ first 10, second \"hi\" }\n    return p.first\n}\n",
    )
    .unwrap();
    let out_dir = temp_out_dir("generic_type_explicit_out");
    let _ = fs::remove_dir_all(&out_dir);
    let res = compile_project_cached(&dir, &out_dir);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(res.is_ok(), "expected generic Pair[s32, String] to compile, got: {:?}", res.err());

    let err_dir = temp_out_dir("generic_type_explicit_arity_err");
    let _ = fs::remove_dir_all(&err_dir);
    fs::create_dir_all(&err_dir).unwrap();
    fs::write(
        err_dir.join("main.hart"),
        "type Pair [A, B] { first A, second B }\nfun Main () s32 {\n    p = Cast!(.{ first 10, second 20 })[Pair[s32]]\n    return p.first\n}\n",
    )
    .unwrap();
    let err = hart::driver::compile_project(&err_dir).unwrap_err();
    let _ = fs::remove_dir_all(&err_dir);
    assert!(
        err.contains("expects 2 type arguments, found 1"),
        "expected arity error, got: {}",
        err
    );
}

#[test]
fn type_info_intrinsic() {
    let dir = temp_out_dir("type_info_intrinsic");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        "use core::*\ntype Pair [A, B] { first A, second B }\nfun Helper (@src SourceLocation, x s32) s32 { return x }\nfun Main () s32 {\n    x = 42\n    ti = x.TypeInfo!()\n    sz = x.LayoutOf!().size\n    if { sz != 4 => return 9 else => :none }\n    l1 = LayoutOf!()[s32]\n    l2 = x.LayoutOf!()\n    if { l1.size != 4 => return 15 else => :none }\n    if { l2.align != 4 => return 16 else => :none }\n    pti = TypeInfo!()[Pair[s32, String]]\n    uti = TypeInfo!()[s32 or String]\n    r1 = match ti using v {\n        (:int, IntInfo) => if {\n            v.1.layout.size == 4 => if {\n                v.1.layout.align == 4 => if {\n                    v.1.is_signed == :true => 0\n                    else => 4\n                }\n                else => 3\n            }\n            else => 2\n        }\n        else => 1\n    }\n    if { r1 != 0 => return r1 else => :none }\n    r2 = match pti using v {\n        (:struct, StructInfo) => if {\n            v.1.fields.len == 2 => 0\n            else => 6\n        }\n        else => 5\n    }\n    if { r2 != 0 => return r2 else => :none }\n    fti = TypeInfo!()[fun(@src SourceLocation, s32, ...) :none]
    r4 = match fti using v {
        (:fun, FunInfo) => if {
            v.1.captured.len != Cast!(1)[usize] => 10
            v.1.params.len != Cast!(1)[usize] => 11
            v.1.is_variadic != :true => 12
            else => 0
        }
        else => 13
    }
    if { r4 != 0 => return r4 else => :none }

    @heap = heap::default_heap.&
    @logger = default_logger
    @fs = fs::default_fs.&
    @src = Src!()
    fn_val = Helper
    mut fn_str = ToString(fn_val).Must()
    if { fn_str.len == Cast!(0)[usize] => return 14 else => :none }
    heap::VecFree(fn_str.&mut)

    return match uti using v {\n        (:union, UnionInfo) => if {\n            v.1.variants.len == Cast!(2)[usize] => 0\n            else => 8\n        }\n        else => 7\n    }\n}\n",
    )
    .unwrap();
    let out_dir = temp_out_dir("type_info_intrinsic_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir).expect("expected TypeInfo test to compile");
    let status = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .status()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(status.success(), "TypeInfo runtime check failed with {:?}", status);
}

#[test]
fn stdcore_must_panic_at_caller() {
    let dir = temp_out_dir("stdcore_must_panic");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        "use core::*\nfun Fail () Result[s64, String] { return .(:error, \"boom\") }\nfun Main () s32 {\n    @logger = default_logger\n    @fs = fs::default_fs.&\n    @heap = heap::default_heap.&\n    @src = Src!()\n    Fail().Must()\n    return 0\n}\n",
    )
    .unwrap();
    let out_dir = temp_out_dir("stdcore_must_panic_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir).expect("expected stdcore_must_panic to compile");
    let output = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(!output.status.success(), "expected Must on Error to abort");
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        combined.contains("main.hart") && combined.contains("7") && combined.contains("must failed"),
        "expected propagated @src location in output, got:\n{}",
        combined
    );
}

#[test]
fn err_captured_not_in_scope() {
    let dir = temp_out_dir("captured_uninit");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"fun UseVal (@x s64) s64 { return @x }

fun Main () :none {
    if {
        1 == 1 => {
            @x = 5
            :none
        }
        else => :none
    }
    res = UseVal()
    return :none
}
"#,
    )
    .unwrap();
    let res = hart::driver::check_project(&dir);
    let _ = fs::remove_dir_all(&dir);
    let err = res.expect_err("expected missing captured variable error");
    assert!(
        err.contains("captured variable '@x' is not defined in this scope"),
        "unexpected error: {}",
        err
    );
}

#[test]
fn err_struct_compound_field_assignment() {
    let dir = temp_out_dir("err_struct_compound");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"type Outer { count s64 }

fun Main () s32 {
    mut o = .{ count 10 } as Outer
    o = .{
        ...o
        count += 5
    }
    return 0
}
"#,
    )
    .unwrap();
    let res = hart::driver::check_project(&dir);
    let _ = fs::remove_dir_all(&dir);
    assert!(res.is_err(), "expected compound field assignment in struct literal to fail");
}

#[test]
fn ll1_parser_and_syntax_edge_cases() {
    let dir = temp_out_dir("ll1_edge_cases");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"type Box { x s32, y s32 }
type NumOrText s32
    or String

fun Apply (@scale s32, f fun(@scale s32, s32) s32, v s32) s32 {
    return f(v)
}

fun Mul (@scale s32, v s32) s32 {
    return v * @scale
}

fun Main () s32 {
    @scale = 3
    sum = 1
        + 2
        + 3
    bx =.{ x sum, y 4 }
    if { bx.x != 6 => return 1 else => :none }

    field_from_cast =.{ x 7, y 8 }.x
    if { field_from_cast != 7 => return 2 else => :none }

    sz = 10.LayoutOf!().size
    if { sz != 4 => return 3 else => :none }

    mut count = 0
    repeat 3 {
        count += 1
    }
    while count < 5 {
        count += 1
    }
    until count >= 7 {
        count += 1
    }
    if { count != 7 => return 4 else => :none }

    applied = Apply(Mul, 4)
    if { applied != 12 => return 5 else => :none }

    mut b2 =.{ ...bx, x 20 }
    if { b2.x != 20 => return 6 else => :none }
    if { b2.y != 4 => return 7 else => :none }

    casted_2arg = Cast!(count)[s64, s32]
    if { casted_2arg != 7 => return 8 else => :none }

    return 0
}
"#,
    )
    .unwrap();
    let out_dir = temp_out_dir("ll1_edge_cases_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected ll1_parser_and_syntax_edge_cases to compile");
    let status = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .status()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert_eq!(status.code(), Some(0));
}

#[test]
fn index_mutation_and_mutability_errors() {
    let dir = temp_out_dir("index_mutation_ok");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use core::*

fun Main () s32 {
    mut arr = .[1, 2, 3]
    arr[1] = 20
    arr[2] += 7
    if { arr[0] != 1 => return 1 else => :none }
    if { arr[1] != 20 => return 2 else => :none }
    if { arr[2] != 10 => return 3 else => :none }

    mut s =.{ ptr arr[0].&mut, len Cast!(3)[usize] }
    s[0] = 99
    s[2] -= 2
    if { arr[0] != 99 => return 4 else => :none }
    if { arr[2] != 8 => return 5 else => :none }

    return 0
}
"#,
    )
    .unwrap();
    let out_dir = temp_out_dir("index_mutation_ok_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected index_mutation_ok to compile");
    let status = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .status()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert_eq!(status.code(), Some(0));

    let err_cases = [
        (
            "immutable_array_index",
            r#"fun Main () s32 {
    arr = .[1, 2, 3]
    arr[0] = 5
    return 0
}
"#,
        ),
        (
            "immutable_slice_index",
            r#"use core::*

fun Main () s32 {
    arr = .[1, 2, 3]
    s =.{ ptr arr[0].&, len Cast!(3)[usize] }
    s[0] = 5
    return 0
}
"#,
        ),
    ];

    for (name, src) in err_cases {
        let err_dir = temp_out_dir(&format!("index_mut_err_{}", name));
        let _ = fs::remove_dir_all(&err_dir);
        fs::create_dir_all(&err_dir).unwrap();
        fs::write(err_dir.join("main.hart"), src).unwrap();
        let err = hart::driver::check_project(&err_dir)
            .expect_err(&format!("expected {} to fail", name));
        let _ = fs::remove_dir_all(&err_dir);
        assert!(
            err.contains("main.hart:") && err.contains(": error:"),
            "expected spanned error for {}, got: {}",
            name,
            err
        );
    }
}

#[test]
fn error_diagnostics_report_line_and_col() {
    let cases = [
        (
            "bad_main_return",
            r#"fun Main () u64 {
    return 0
}
"#,
            "main.hart:2:",
        ),
        (
            "poly_arity_error",
            r#"fun Id[T] (x T) T {
    return x
}

fun Main () s32 {
    _ = Id(1)[s32, s32]
    return 0
}
"#,
            "main.hart:6:",
        ),
    ];

    for (name, src, expected_prefix) in cases {
        let dir = temp_out_dir(&format!("diag_{}", name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.hart"), src).unwrap();
        let out_dir = temp_out_dir(&format!("diag_{}_out", name));
        let _ = fs::remove_dir_all(&out_dir);
        let err = compile_project_cached(&dir, &out_dir)
            .expect_err(&format!("expected {} to fail", name));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&out_dir);
        assert!(
            err.contains(expected_prefix) && err.contains(": error:"),
            "expected '{}' and ': error:' for {}, got: {}",
            expected_prefix,
            name,
            err
        );
    }
}

#[test]
fn independent_module_headers_and_objects() {
    let dir = temp_out_dir("indep_mods");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("helper.hart"),
        r#"mod mymod

pub {
    AddOne,
    offset,
}

const offset 1

fun AddOne (x s32) s32 {
    return x + offset
}
"#,
    )
    .unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use core::*
use mymod::*

fun Main () s32 {
    v = AddOne(41)
    if { v != 42 => return 1 else => :none }
    return 0
}
"#,
    )
    .unwrap();

    let out_dir = temp_out_dir("indep_mods_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected independent modules to compile and link");

    let mods_dir = dir.join("build");
    assert!(mods_dir.join("mymod.hart-h").is_file());
    assert!(mods_dir.join("mymod.fns").join("AddOne.x86_64.o").is_file() || mods_dir.join("mymod.fns").join("AddOne.x86_64.bc").is_file());
    assert!(mods_dir.join("mymod.fns").join("AddOne.aarch64.o").is_file() || mods_dir.join("mymod.fns").join("AddOne.aarch64.bc").is_file());
    assert!(mods_dir.join("main.hart-h").is_file());
    assert!(mods_dir.join("main.fns").join("Main.x86_64.o").is_file() || mods_dir.join("main.fns").join("Main.x86_64.bc").is_file());
    assert!(mods_dir.join("main.fns").join("Main.aarch64.o").is_file() || mods_dir.join("main.fns").join("Main.aarch64.bc").is_file());
    assert!(mods_dir.join("core__libc.hart-h").is_file());

    let mymod_hdr = fs::read_to_string(mods_dir.join("mymod.hart-h")).unwrap();
    assert!(mymod_hdr.contains("mod mymod"));
    assert!(mymod_hdr.contains("const offset s32"));
    assert!(mymod_hdr.contains("fun AddOne (x s32) s32"));
    assert!(!mymod_hdr.contains("return x + offset"));
    assert!(!mymod_hdr.contains("from "));

    let libc_hdr = fs::read_to_string(mods_dir.join("core__libc.hart-h")).unwrap();
    assert!(!libc_hdr.contains("from "));

    let main_hdr = fs::read_to_string(mods_dir.join("main.hart-h")).unwrap();
    assert!(!main_hdr.contains("fun AddOne"));
    assert!(!main_hdr.contains("return 0"));

    let status = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .status()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert_eq!(status.code(), Some(0));
}

#[test]
fn err_duplicate_use() {
    let dir1 = temp_out_dir("dup_use_exact");
    let _ = fs::remove_dir_all(&dir1);
    fs::create_dir_all(&dir1).unwrap();
    fs::write(dir1.join("main.hart"), "use core::*\nuse core::*\nfun Main () :none {}\n").unwrap();
    let err1 = hart::driver::check_project(&dir1).expect_err("expected duplicate use error");
    let _ = fs::remove_dir_all(&dir1);
    assert!(err1.contains("duplicate 'use core::*' directive"), "unexpected error: {}", err1);

    let dir2 = temp_out_dir("dup_use_submodule");
    let _ = fs::remove_dir_all(&dir2);
    fs::create_dir_all(&dir2).unwrap();
    fs::write(dir2.join("main.hart"), "use core::*\nuse core::libc\nfun Main () :none {}\n").unwrap();
    let err2 = hart::driver::check_project(&dir2).expect_err("expected duplicate submodule use error");
    let _ = fs::remove_dir_all(&dir2);
    assert!(err2.contains("duplicate 'use core::libc' directive"), "unexpected error: {}", err2);
}

#[test]
fn ufcs_enforcement_and_cast_source_check() {
    let cases = [
        (
            "ufcs_call",
            "fun Bar () s32 { 1 }\nfun Foo (x s32) s32 { x }\nfun Main () s32 { return Foo(Bar()) }\n",
            "use UFCS instead",
        ),
        (
            "ufcs_cast",
            "fun Bar () s32 { 1 }\nfun Main () s64 { return Cast!(Bar())[s64] }\n",
            "use UFCS instead",
        ),
        (
            "ufcs_sizeof",
            "fun Bar () s32 { 1 }\nfun Main () usize { return LayoutOf!(Bar()).size }\n",
            "use UFCS instead",
        ),
        (
            "cast_source_mismatch",
            "fun Main () s64 { x = 1\n return Cast!(x)[s64, u8] }\n",
            "type mismatch",
        ),
        (
            "redundant_cast_same_type",
            "fun Main () s32 { x = 1\n return Cast!(x)[s32] }\n",
            "redundant cast",
        ),
        (
            "redundant_cast_default_int",
            "fun Main () s32 { return Cast!(1)[s32] }\n",
            "redundant cast",
        ),
        (
            "redundant_cast_structural",
            "type Point { x s32, y s32 }\nfun Main () s32 {\n p = Cast!(.{ x 1, y 2 })[Point]\n return p.x\n}\n",
            "redundant cast",
        ),
        (
            "redundant_cast_two_arg",
            "fun Main () s32 { x = 1\n return Cast!(x)[s32, s32] }\n",
            "redundant cast",
        ),
        (
            "redundant_cast_union_lift",
            "type Flag :true or :false\nfun AcceptFlag () Flag { return Cast!(:true)[Flag] }\nfun Main () s32 {\n f = AcceptFlag()\n return 0\n}\n",
            "redundant cast",
        ),
        (
            "redundant_cast_mut_to_const_ptr",
            "fun AcceptPtr (dummy s32, p s32.&) s32 { p.* }\nfun Main () s32 {\n mut x = 5\n return AcceptPtr(0, Cast!(x.&mut)[s32.&])\n}\n",
            "redundant cast",
        ),
        (
            "redundant_cast_contextual_int",
            "fun AcceptUsize (dummy s32, n usize) usize { n }\nfun Main () s32 {\n n = AcceptUsize(0, Cast!(7)[usize])\n return 0\n}\n",
            "redundant cast",
        ),
    ];

    for (name, src, expected_substr) in cases {
        let dir = temp_out_dir(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.hart"), src).unwrap();
        let err = hart::driver::check_project(&dir)
            .expect_err(&format!("expected '{}' to fail", name));
        let _ = fs::remove_dir_all(&dir);
        assert!(
            err.contains(expected_substr),
            "case '{}' expected '{}', got: {}",
            name,
            expected_substr,
            err
        );
    }
}

#[test]
fn struct_positional_implicit_coercion() {
    let dir = temp_out_dir("struct_positional_implicit_coercion");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use core::*

type NamedA { a s32, b s32.&mut }
type NamedB { x s64, y s32.& }

fun TakeB (b NamedB) s64 {
    return b.x + Cast!(b.y.*)[s64]
}

fun TakeHeapPtr (hp heap::HeapPtr[s64]) s64 {
    return hp.ptr.*
}

fun Main () s32 {
    @heap = heap::default_heap.&
    @logger = default_logger
    @fs = fs::default_fs.&
    @src = Src!()

    mut v = 10
    na =.{ a 5, b v.&mut }
    res = TakeB(na)
    if { res != 15 => return 1 else => :none }

    mhp = heap::New(42)[s64].Must()
    if { TakeHeapPtr(mhp) != 42 => return 2 else => :none }
    heap::Dealloc(mhp).Must()

    return 0
}
"#,
    )
    .unwrap();
    let out_dir = temp_out_dir("struct_positional_implicit_coercion_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected struct_positional_implicit_coercion to compile");
    let status = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .status()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert_eq!(status.code(), Some(0));
}

#[test]
fn build_toml_project_management() {
    let dir = temp_out_dir("build_toml_proj");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::create_dir_all(dir.join("entry")).unwrap();

    fs::write(
        dir.join("src/util.hart"),
        r#"mod util

pub {
    Double,
}

fun Double (x s32) s32 {
    return x * 2
}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("entry/main.hart"),
        r#"use util::*

fun Main () s32 {
    if { Double(21) != 42 => return 1 else => :none }
    return 0
}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("build.toml"),
        r#"output = "dist"
binary = "app_bin"
native = true
opt_level = "aggressive"
sources = ["src", "entry"]
"#,
    )
    .unwrap();

    let toml_path = hart::config::resolve_build_toml(Some(&dir)).expect("expected build.toml");
    let bin = hart::driver::compile_from_build_toml(&toml_path, false)
        .expect("expected build.toml project to compile");
    assert_eq!(bin, dir.join("dist").join("app_bin"));
    assert!(bin.is_file());

    let status = std::process::Command::new(&bin)
        .env("HOME", "/tmp")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(0));

    // File path in sources must be rejected (directories only)
    fs::write(
        dir.join("build.toml"),
        r#"sources = ["entry/main.hart"]
"#,
    )
    .unwrap();
    let file_err = hart::driver::compile_from_build_toml(&toml_path, false)
        .expect_err("expected file path in sources to be rejected");
    assert!(file_err.contains("must be a directory"));

    // Test profile = "debug" and profile = "release"
    fs::write(
        dir.join("build.toml"),
        r#"profile = "debug"
output = "dist_debug"
binary = "app_dbg"
sources = ["src", "entry"]
"#,
    )
    .unwrap();
    let cfg_dbg = hart::config::BuildConfig::from_file(&toml_path).unwrap();
    assert_eq!(cfg_dbg.profile, hart::config::BuildProfile::Debug);
    assert!(cfg_dbg.native);
    let bin_dbg = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    assert_eq!(
        std::process::Command::new(&bin_dbg)
            .env("HOME", "/tmp")
            .status()
            .unwrap()
            .code(),
        Some(0)
    );

    fs::write(
        dir.join("build.toml"),
        r#"profile = "release"
output = "dist_rel"
binary = "app_rel"
sources = ["src", "entry"]
"#,
    )
    .unwrap();
    let cfg_rel = hart::config::BuildConfig::from_file(&toml_path).unwrap();
    assert_eq!(cfg_rel.profile, hart::config::BuildProfile::Release);
    assert!(!cfg_rel.native);
    let bin_rel = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    assert_eq!(
        std::process::Command::new("sh")
            .env("HOME", "/tmp")
            .arg(&bin_rel)
            .status()
            .unwrap()
            .code(),
        Some(0)
    );

    // Test explicit target options: x86_64, aarch64, both, native
    fs::write(
        dir.join("build.toml"),
        r#"profile = "debug"
target = "x86_64"
output = "dist_x86"
binary = "app_x86"
sources = ["src", "entry"]
"#,
    )
    .unwrap();
    let cfg_x86 = hart::config::BuildConfig::from_file(&toml_path).unwrap();
    assert_eq!(cfg_x86.target, hart::config::BuildTarget::X86_64);
    let _bin_x86 = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    assert!(dir.join("build").join("main.fns").join("Main.x86_64.o").is_file());
    assert!(!dir.join("build").join("main.fns").join("Main.aarch64.o").is_file());

    fs::write(
        dir.join("build.toml"),
        r#"profile = "debug"
target = "aarch64"
output = "dist_arm"
binary = "app_arm"
sources = ["src", "entry"]
"#,
    )
    .unwrap();
    let cfg_arm = hart::config::BuildConfig::from_file(&toml_path).unwrap();
    assert_eq!(cfg_arm.target, hart::config::BuildTarget::Aarch64);
    let _bin_arm = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    assert!(dir.join("build").join("main.fns").join("Main.aarch64.o").is_file());
    assert!(!dir.join("build").join("main.fns").join("Main.x86_64.o").is_file());

    fs::write(
        dir.join("build.toml"),
        r#"profile = "debug"
target = "both"
output = "dist_both"
binary = "app_both"
sources = ["src", "entry"]
"#,
    )
    .unwrap();
    let cfg_both = hart::config::BuildConfig::from_file(&toml_path).unwrap();
    assert_eq!(cfg_both.target, hart::config::BuildTarget::Both);
    let _bin_both = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    assert!(dir.join("build").join("main.fns").join("Main.x86_64.o").is_file());
    assert!(dir.join("build").join("main.fns").join("Main.aarch64.o").is_file());

    fs::write(
        dir.join("build.toml"),
        r#"profile = "release"
target = "native"
output = "dist_nat"
binary = "app_nat"
sources = ["src", "entry"]
"#,
    )
    .unwrap();
    let cfg_nat = hart::config::BuildConfig::from_file(&toml_path).unwrap();
    assert_eq!(cfg_nat.target, hart::config::BuildTarget::Native);

    let empty_dir = temp_out_dir("build_toml_missing");
    let _ = fs::remove_dir_all(&empty_dir);
    fs::create_dir_all(&empty_dir).unwrap();
    let missing_err = hart::config::resolve_build_toml(Some(&empty_dir))
        .expect_err("expected missing build.toml to error");
    assert!(missing_err.contains("missing 'build.toml'"));

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&empty_dir);
}

#[test]
fn incremental_compilation_caches_unchanged_modules() {
    let dir = temp_out_dir("inc_comp");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    fs::write(
        dir.join("helper.hart"),
        r#"mod mymod

pub {
    AddTen,
}

fun AddTen (x s32) s32 {
    return x + 10
}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("main.hart"),
        r#"use mymod::*

fun Main () s32 {
    return AddTen(32)
}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("build.toml"),
        r#"profile = "debug"
output = "out"
binary = "inc_bin"
sources = ["."]
"#,
    )
    .unwrap();

    let toml_path = hart::config::resolve_build_toml(Some(&dir)).unwrap();
    let bin = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    let mods_dir = dir.join("build");
    let helper_obj = mods_dir.join("mymod.fns").join("AddTen.x86_64.o");
    let main_obj = mods_dir.join("main.fns").join("Main.x86_64.o");

    assert!(helper_obj.is_file());
    assert!(main_obj.is_file());
    assert!(mods_dir.join("mymod.fns").join("AddTen.fp").is_file());
    assert!(mods_dir.join(".link.fp").is_file());

    let mtime_helper_1 = fs::metadata(&helper_obj).unwrap().modified().unwrap();
    let mtime_main_1 = fs::metadata(&main_obj).unwrap().modified().unwrap();
    let mtime_bin_1 = fs::metadata(&bin).unwrap().modified().unwrap();

    std::thread::sleep(std::time::Duration::from_millis(20));

    // Rebuild with no changes: both .o files and bin must be untouched
    let bin2 = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    assert_eq!(bin2, bin);
    assert_eq!(fs::metadata(&helper_obj).unwrap().modified().unwrap(), mtime_helper_1);
    assert_eq!(fs::metadata(&main_obj).unwrap().modified().unwrap(), mtime_main_1);
    assert_eq!(fs::metadata(&bin).unwrap().modified().unwrap(), mtime_bin_1);

    std::thread::sleep(std::time::Duration::from_millis(20));

    // Edit only main.hart: mymod.x86_64.o must remain cached, main.x86_64.o and bin must update
    fs::write(
        dir.join("main.hart"),
        r#"use mymod::*

fun Main () s32 {
    return AddTen(33)
}
"#,
    )
    .unwrap();
    let bin3 = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    assert_eq!(fs::metadata(&helper_obj).unwrap().modified().unwrap(), mtime_helper_1);
    assert_ne!(fs::metadata(&main_obj).unwrap().modified().unwrap(), mtime_main_1);
    assert_ne!(fs::metadata(&bin3).unwrap().modified().unwrap(), mtime_bin_1);

    let status = std::process::Command::new(&bin3)
        .env("HOME", "/tmp")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(43));

    // Add a second function to main.hart, build, then edit ONLY Main:
    // KeepMe must remain cached while Main updates (function-level caching).
    fs::write(
        dir.join("main.hart"),
        r#"use mymod::*

fun KeepMe (x s32) s32 {
    return x + 1
}

fun Main () s32 {
    return AddTen(33).KeepMe()
}
"#,
    )
    .unwrap();
    let _ = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    let keep_obj = mods_dir.join("main.fns").join("KeepMe.x86_64.o");
    let mtime_keep_1 = fs::metadata(&keep_obj).unwrap().modified().unwrap();
    let mtime_main_2 = fs::metadata(&main_obj).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));

    fs::write(
        dir.join("main.hart"),
        r#"use mymod::*

fun KeepMe (x s32) s32 {
    return x + 1
}

fun Main () s32 {
    return AddTen(34).KeepMe()
}
"#,
    )
    .unwrap();
    let bin4 = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    assert_eq!(fs::metadata(&keep_obj).unwrap().modified().unwrap(), mtime_keep_1);
    assert_ne!(fs::metadata(&main_obj).unwrap().modified().unwrap(), mtime_main_2);
    let status4 = std::process::Command::new(&bin4)
        .env("HOME", "/tmp")
        .status()
        .unwrap();
    assert_eq!(status4.code(), Some(45));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rigorous_recursion_control_flow_and_defer() {
    let dir = temp_out_dir("rig_ctrl_rec");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use core::*

fun Fact (n s64) s64 {
    if { n <= 1 => return 1 else => :none }
    return n * Fact(n - 1)
}

fun IsEven (n s64) Bool {
    if { n == 0 => return :true else => :none }
    return IsOdd(n - 1)
}

fun IsOdd (n s64) Bool {
    if { n == 0 => return :false else => :none }
    return IsEven(n - 1)
}

fun DeferOrder (log heap::MutVec[s32].&mut, @heap heap::Heap.&) s32 {
    defer heap::VecPush(log, 3).Discard()
    {
        defer heap::VecPush(log, 1).Discard()
        defer heap::VecPush(log, 2).Discard()
    }
    return 7
}

fun Main () s32 {
    @heap = heap::default_heap.&
    if { Fact(6) != 720 => return 1 else => :none }
    e10 = IsEven(10)
    if { Not(e10) => return 2 else => :none }
    if { IsOdd(10) => return 2 else => :none }
    o9 = IsOdd(9)
    if { Not(o9) => return 3 else => :none }
    if { IsEven(9) => return 3 else => :none }

    mut sum = 0
    for .[1, 2, 3, 4, 5, 6, 7, 8, 9] using idx {
        if { idx == 3 => continue else => :none }
        if { idx == 8 => break else => :none }
        sum += idx
    }
    if { sum != 25 => return 4 else => :none }

    mut log = heap::EmptyMutVec()[s32]
    defer heap::MutVecFree(log.&mut)
    r = DeferOrder(log.&mut)
    if { r != 7 => return 5 else => :none }
    if { log.len != Cast!(3)[usize] => return 6 else => :none }
    s = heap::MutVecAsSlice(log)
    if { s[0] != 2 => return 7 else => :none }
    if { s[1] != 1 => return 7 else => :none }
    if { s[2] != 3 => return 7 else => :none }

    return 0
}
"#,
    )
    .unwrap();
    let out_dir = temp_out_dir("rig_ctrl_rec_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected rigorous_recursion_control_flow_and_defer to compile");
    let status = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .status()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert_eq!(status.code(), Some(0));
}

#[test]
fn rigorous_numeric_casts_and_pointers() {
    let dir = temp_out_dir("rig_nums");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"fun Main () s32 {
    a = Cast!(250)[u8]
    b = Cast!(10)[u8]
    wide = Cast!(a)[u16] + Cast!(b)[u16]
    if { wide != Cast!(260)[u16] => return 1 else => :none }

    neg = Cast!(-42)[s8]
    if { Cast!(neg)[s64] != -42 => return 2 else => :none }

    u32_v = Cast!(100000)[u32]
    if { Cast!(u32_v)[u64] != Cast!(100000)[u64] => return 3 else => :none }

    s16_v = Cast!(-300)[s16]
    if { Cast!(s16_v)[s32] != -300 => return 4 else => :none }

    mut x = Cast!(123)[s64]
    addr = x.&.Cast!()[usize]
    back = addr.Cast!()[s64.&]
    if { back.* != 123 => return 5 else => :none }

    return 0
}
"#,
    )
    .unwrap();
    let out_dir = temp_out_dir("rig_nums_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected rigorous_numeric_casts_and_pointers to compile");
    let status = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .status()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert_eq!(status.code(), Some(0));
}

#[test]
fn rigorous_function_pointers_captures_and_unions() {
    let dir = temp_out_dir("rig_fn_union");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use core::*

type ScaleCfg { factor s32 }
type OkVal { val s32 }
type WarnVal { msg String }
type Outcome OkVal or WarnVal or :empty

fun Scale (@cfg ScaleCfg.&, x s32) s32 {
    return x * @cfg.*.factor
}

fun Apply (@cfg ScaleCfg.&, f fun(@cfg ScaleCfg.&, s32) s32, x s32) s32 {
    return f(x)
}

fun Classify (n s32) Outcome {
    if { n > 0 => return.{ val n } else => :none }
    if { n < 0 => return.{ msg "neg" } else => :none }
    return :empty
}

fun Fallible (flag Bool) Result[s32, :bad_input] {
    if { Not(flag) => return .(:error, :bad_input) else => :none }
    return 99
}

fun Main () s32 {
    cfg_val =.{ factor 3 }
    @cfg = cfg_val.&
    if { Apply(Scale, 7) != 21 => return 1 else => :none }

    five = 5
    c1 = match Classify(five) using v {
        OkVal => v.val
        WarnVal => -1
        :empty => 0
    }
    if { c1 != 5 => return 2 else => :none }

    neg_one = -1
    c2 = match Classify(neg_one) using w {
        OkVal => 0
        WarnVal => if { w.msg.len == 3 => 11 else => 0 }
        :empty => 0
    }
    if { c2 != 11 => return 3 else => :none }

    ok_val = match Fallible(:true) using v {
        Error[:bad_input] => -1
        else => v
    }
    if { ok_val != 99 => return 4 else => :none }

    err_val = match Fallible(:false) using v {
        Error[:bad_input] => 42
        else => v
    }
    if { err_val != 42 => return 5 else => :none }

    return 0
}
"#,
    )
    .unwrap();
    let out_dir = temp_out_dir("rig_fn_union_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected rigorous_function_pointers_captures_and_unions to compile");
    let status = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .status()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert_eq!(status.code(), Some(0));
}

#[test]
fn rigorous_cte_spread_and_main_args() {
    let dir = temp_out_dir("rig_cte_args");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use core::*

const base_arr .[10, 20]
const full_arr .[...base_arr, 30, 40]

fun Main (args Slice[String]) s32 {
    mut buf = Cast!(full_arr)[[4]s64]
    if { buf[0] != 10 => return 1 else => :none }
    if { buf[3] != 40 => return 1 else => :none }

    t1 = .(1, 2)
    t2 = .(...t1, 3)
    if { ((t2.0 + t2.1) + t2.2) != 6 => return 2 else => :none }

    if { args.len != Cast!(3)[usize] => return 3 else => :none }
    if { args[1].len != Cast!(5)[usize] => return 4 else => :none }
    if { args[2].len != Cast!(3)[usize] => return 5 else => :none }

    return 0
}
"#,
    )
    .unwrap();
    let out_dir = temp_out_dir("rig_cte_args_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected rigorous_cte_spread_and_main_args to compile");
    let status = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .arg("hello")
        .arg("abc")
        .status()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert_eq!(status.code(), Some(0));
}

#[test]
fn rigorous_negative_error_matrix() {
    let cases = [
        (
            "recursive_value_type",
            r#"type Loop { next Loop }
fun Main () s32 { return 0 }
"#,
        ),
        (
            "assign_to_const",
            r#"const x 5
fun Main () s32 {
    x = 6
    return 0
}
"#,
        ),
        (
            "missing_return_non_none",
            r#"fun Bad () s32 {
    _ = 1 + 2
}
fun Main () s32 { return Bad() }
"#,
        ),
        (
            "wrong_arity",
            r#"fun Pair (a s32, b s32) s32 { return a + b }
fun Main () s32 { return Pair(1) }
"#,
        ),
        (
            "non_int_index",
            r#"fun Main () s32 {
    arr = .[1, 2, 3]
    return Cast!(arr["x"])[s32]
}
"#,
        ),
    ];

    for (name, src) in cases {
        let dir = temp_out_dir(&format!("rig_neg_{}", name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.hart"), src).unwrap();
        let err = hart::driver::check_project(&dir)
            .expect_err(&format!("expected negative case '{}' to fail", name));
        let _ = fs::remove_dir_all(&dir);
        assert!(
            err.contains("error:"),
            "expected 'error:' in diagnostic for '{}', got: {}",
            name,
            err
        );
    }

    // Private symbol across modules must be rejected
    let mod_dir = temp_out_dir("rig_neg_priv_mod");
    let _ = fs::remove_dir_all(&mod_dir);
    fs::create_dir_all(&mod_dir).unwrap();
    fs::write(
        mod_dir.join("secret.hart"),
        r#"mod secret
pub { PublicFn }
fun PrivateFn () s32 { return 1 }
fun PublicFn () s32 { return PrivateFn() }
"#,
    )
    .unwrap();
    fs::write(
        mod_dir.join("main.hart"),
        r#"use secret::PrivateFn
fun Main () s32 { return PrivateFn() }
"#,
    )
    .unwrap();
    let priv_err = hart::driver::check_project(&mod_dir)
        .expect_err("expected private cross-module call to fail");
    let _ = fs::remove_dir_all(&mod_dir);
    assert!(priv_err.contains("error:"), "got: {}", priv_err);
}

#[test]
fn incremental_invalidates_dependents_on_header_change() {
    let dir = temp_out_dir("inc_hdr_inval");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("helper.hart"),
        r#"mod mymod
pub { Value }
fun Value () u64 { return 10 }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use mymod::*
fun Main () s32 { return Value().Cast!()[s32] }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("build.toml"),
        r#"profile = "debug"
output = "out"
binary = "app"
sources = ["."]
"#,
    )
    .unwrap();

    let toml_path = hart::config::resolve_build_toml(Some(&dir)).unwrap();
    seed_std_build_debug(&dir.join("build"));
    let bin1 = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    let mods_dir = dir.join("build");
    let helper_obj = mods_dir.join("mymod.fns").join("Value.x86_64.o");
    let main_obj = mods_dir.join("main.fns").join("Main.x86_64.o");
    let mtime_helper_1 = fs::metadata(&helper_obj).unwrap().modified().unwrap();
    let mtime_main_1 = fs::metadata(&main_obj).unwrap().modified().unwrap();
    assert_eq!(
        std::process::Command::new(&bin1)
            .env("HOME", "/tmp")
            .status()
            .unwrap()
            .code(),
        Some(10)
    );

    std::thread::sleep(std::time::Duration::from_millis(20));

    // Change only mymod::Value's body (same signature () s16):
    // Value.x86_64.o must recompile, but caller Main.x86_64.o must stay cached!
    fs::write(
        dir.join("helper.hart"),
        r#"mod mymod
pub { Value }
fun Value () u64 { return 20 }
"#,
    )
    .unwrap();
    let bin_body_edit = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    let mtime_helper_body = fs::metadata(&helper_obj).unwrap().modified().unwrap();
    assert_ne!(mtime_helper_body, mtime_helper_1);
    assert_eq!(fs::metadata(&main_obj).unwrap().modified().unwrap(), mtime_main_1);
    assert_eq!(
        std::process::Command::new(&bin_body_edit)
            .env("HOME", "/tmp")
            .status()
            .unwrap()
            .code(),
        Some(20)
    );

    std::thread::sleep(std::time::Duration::from_millis(20));

    // Change mymod's exported signature (s32 -> s64) so mymod.hart-h changes;
    // BOTH mymod.fns/Value.x86_64.o and dependent main.fns/Main.x86_64.o must recompile.
    fs::write(
        dir.join("helper.hart"),
        r#"mod mymod
pub { Value }
fun Value () s64 { return 22 }
"#,
    )
    .unwrap();

    let bin2 = hart::driver::compile_from_build_toml(&toml_path, false).unwrap();
    assert_ne!(fs::metadata(&helper_obj).unwrap().modified().unwrap(), mtime_helper_body);
    assert_ne!(fs::metadata(&main_obj).unwrap().modified().unwrap(), mtime_main_1);
    assert_eq!(
        std::process::Command::new(&bin2)
            .env("HOME", "/tmp")
            .status()
            .unwrap()
            .code(),
        Some(22)
    );

    let _ = fs::remove_dir_all(&dir);
}


#[test]
fn struct_reorder_rejected() {
    let err_dir = temp_out_dir("struct_reorder_err");
    let _ = fs::remove_dir_all(&err_dir);
    fs::create_dir_all(&err_dir).unwrap();
    fs::write(
        err_dir.join("main.hart"),
        r#"type SwappedA { a s32, b String }
type SwappedB { b String, a s32 }

fun TakeB (x SwappedB) s32 { return x.a }

fun Main () s32 {
    v = Cast!(.{ a Cast!(1)[s32], b "hi" })[SwappedA]
    return TakeB(v)
}
"#,
    )
    .unwrap();
    let err = hart::driver::check_project(&err_dir)
        .expect_err("expected reordered struct coercion to fail");
    let _ = fs::remove_dir_all(&err_dir);
    assert!(err.contains("error:"), "got: {}", err);

    let cast_err_dir = temp_out_dir("struct_reorder_cast_err");
    let _ = fs::remove_dir_all(&cast_err_dir);
    fs::create_dir_all(&cast_err_dir).unwrap();
    fs::write(
        cast_err_dir.join("main.hart"),
        r#"type SwappedA { a s32, b String }
type SwappedB { b String, a s32 }

fun Main () s32 {
    v = Cast!(.{ a Cast!(1)[s32], b "hi" })[SwappedA]
    b = Cast!(v)[SwappedB]
    return b.a
}
"#,
    )
    .unwrap();
    let cast_err = hart::driver::check_project(&cast_err_dir)
        .expect_err("expected reordered struct Cast to fail");
    let _ = fs::remove_dir_all(&cast_err_dir);
    assert!(cast_err.contains("error:"), "got: {}", cast_err);
}

#[test]
fn logger_disables_colors_when_not_tty() {
    let dir = temp_out_dir("logger_tty_colors");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use core::*

type Item {
    a s32
    b Bool
}

fun Main () s32 {
    @fs = fs::default_fs.&
    @heap = heap::default_heap.&
    @logger = default_logger

    item = Cast!(.{ a 42, b :true })[Item]
    Log(item)
    return 0
}
"#,
    )
    .unwrap();
    let out_dir = temp_out_dir("logger_tty_colors_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected logger tty colors test to compile");
    let out = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(out.status.success(), "logger tty colors runtime failed: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains('\x1b'),
        "expected no ANSI color escapes when stdout is piped, got: {:?}",
        stdout
    );
    assert!(stdout.contains("a 42") && stdout.contains("b :true"), "got: {:?}", stdout);
}

#[test]
fn hart_fmt_enforces_style_guide() {
    let input = r#"use core::*

# keep this comment
fun Main () s32 {
  x=0.Cast!()[usize]
  if {
    x == 0 => y = 1
    else => :none
  }
  m = match x {
    0 => 1
    else => :none
  }
  p = Cast!(x.&)[opaque.&]
  r = Must(ReadFile("a.txt"))
  return 0
}
"#;
    let formatted = hart::fmt::format_hart_source(input);
    let expected = r#"use core::*

# keep this comment
fun Main () s32 {
    x = Cast!(0)[usize]
    if {
        x == 0 => y = 1
    }
    m = match x {
        0 => 1
        else => :none
    }
    p = x.&.Cast!()[opaque.&]
    r = ReadFile("a.txt").Must()
    return 0
}
"#;
    assert_eq!(formatted, expected);
    assert_eq!(hart::fmt::format_hart_source(&formatted), formatted, "formatter must be idempotent");
}

#[test]
fn contextual_integer_typing() {
    let dir = temp_out_dir("contextual_int");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use core::*

type Nums {
    small u8
    big u64
}

fun TakeU8 (x u8) u8 { return x + (1 + 2) }
fun TakeU64 (x u64) u64 { return x }
fun RetU8 (cond Bool) u8 {
    return if {
        cond => 10 + 20
        else => 250
    }
}
fun SumU8Slice (s Slice[u8]) u8 {
    mut total = Cast!(0)[u8]
    repeat s.len using i {
        total += s[i]
    }
    return total
}

fun Main () s32 {
    a = TakeU8(10 + 20)
    if { a != 33 => return 1 else => :none }

    b = TakeU64(5000000000 + 1000000000)
    if { b != 6000000000 => return 2 else => :none }

    c = RetU8(:true)
    if { c != 30 => return 3 else => :none }
    if { (10 + 20) != c => return 4 else => :none }

    n = Cast!(.{ small 200, big 5000000000 })[Nums]
    if { n.small != 200 => return 5 else => :none }
    if { n.big != 5000000000 => return 6 else => :none }

    s = Cast!(.[1, 2, 3, 4])[Slice[u8]].SumU8Slice()
    if { s != 10 => return 7 else => :none }

    return 0
}
"#,
    )
    .unwrap();
    let out_dir = temp_out_dir("contextual_int_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected contextual integer typing test to compile");
    let status = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .status()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(status.success(), "contextual integer typing runtime failed: {:?}", status);

    let err_dir = temp_out_dir("contextual_int_overflow_err");
    let _ = fs::remove_dir_all(&err_dir);
    fs::create_dir_all(&err_dir).unwrap();
    fs::write(
        err_dir.join("main.hart"),
        r#"fun TakeU8 (x u8) u8 { return x }
fun Main () s32 {
    TakeU8(300)
    return 0
}
"#,
    )
    .unwrap();
    let err = hart::driver::check_project(&err_dir)
        .expect_err("expected out-of-range literal 300 for u8 to fail");
    let _ = fs::remove_dir_all(&err_dir);
    assert!(err.contains("error:"), "got: {}", err);
}

#[test]
fn std_hashmap_operations() {
    let dir = temp_out_dir("std_hashmap");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use core::*

fun Main () s32 {
    @heap = heap::default_heap.&
    mut smap = hash::EmptyMap()[String, s64]
    defer hash::MapFree(smap.&mut)

    hash::MapInsert(smap.&mut, "alpha", 10).Discard()
    hash::MapInsert(smap.&mut, "beta", 20).Discard()
    hash::MapInsert(smap.&mut, "alpha", 99).Discard()

    if { smap.len != 2 => return 1 else => :none }
    if { hash::MapContains(smap, "alpha") != :true => return 2 else => :none }
    if { hash::MapContains(smap, "missing") != :false => return 3 else => :none }

    match hash::MapGet(smap, "alpha") using v {
        :none => return 4
        else => {
            if { v != 99 => return 5 else => :none }
        }
    }

    match hash::MapRemove(smap.&mut, "beta") using v {
        :none => return 6
        else => {
            if { v != 20 => return 7 else => :none }
        }
    }
    if { smap.len != 1 => return 8 else => :none }
    if { hash::MapContains(smap, "beta") != :false => return 9 else => :none }

    mut imap = hash::EmptyMap()[s64, s64]
    defer hash::MapFree(imap.&mut)
    repeat 25 using i {
        k = Cast!(i)[s64]
        hash::MapInsert(imap.&mut, k, k * 10).Discard()
    }
    if { imap.len != 25 => return 10 else => :none }
    if { imap.cap <= 16 => return 11 else => :none }

    repeat 25 using i {
        k = Cast!(i)[s64]
        match hash::MapGet(imap, k) using v {
            :none => return 12
            else => {
                if { v != (k * 10) => return 13 else => :none }
            }
        }
    }

    return 0
}
"#,
    )
    .unwrap();
    let out_dir = temp_out_dir("std_hashmap_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected std_hashmap_operations to compile");
    let output = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(
        output.status.success(),
        "std_hashmap_operations runtime failed: {:?}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn precomp_autolink() {
    let dir = temp_out_dir("precomp_autolink");
    let _ = fs::remove_dir_all(&dir);
    let precomp_dir = dir.join("precomp");
    fs::create_dir_all(&precomp_dir).unwrap();

    let c_src = dir.join("helper.c");
    fs::write(
        &c_src,
        "#include <stdint.h>\nint32_t hart_test_add(int32_t a, int32_t b) { return a + b + 42; }\n",
    )
    .unwrap();

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cosmo_bin = manifest_dir.join("vendor/cosmocc/bin");
    for (cc_name, obj_name) in [
        ("x86_64-unknown-cosmo-cc", "helper.x86_64.o"),
        ("aarch64-unknown-cosmo-cc", "helper.aarch64.o"),
    ] {
        let cc = cosmo_bin.join(cc_name);
        let obj = precomp_dir.join(obj_name);
        let out = std::process::Command::new(&cc)
            .env("HOME", "/tmp")
            .args(["-O2", "-c"])
            .arg(&c_src)
            .arg("-o")
            .arg(&obj)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "failed to compile {} with {}: {}",
            obj_name,
            cc_name,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fs::write(
        dir.join("main.hart"),
        r#"fun HartTestAdd (a s32, b s32) s32 from "hart_test_add"

fun Main () s32 {
    res = HartTestAdd(10, 8)
    if {
        res != 60 => return 1
        else => return 0
    }
}
"#,
    )
    .unwrap();

    let out_dir = temp_out_dir("precomp_autolink_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected precomp_autolink to compile");
    let output = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(
        output.status.success(),
        "precomp_autolink runtime failed: {:?}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn std_json_and_toml() {
    let dir = temp_out_dir("std_json_toml");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r##"use core::*

fun Main () s32 {
    @logger = default_logger
    @fs = fs::default_fs.&
    @heap = heap::default_heap.&
    @src = Src!()

    # JSON parse + get + stringify + free
    mut j = json::Parse("{\"name\":\"hart\",\"ver\":1,\"ok\":true,\"nums\":[10,20]}").Must()
    match j using v {
        heap::MutHeapPtr[json::JsonObject] => {
            match json::GetField(v.ptr.*, "name") using f {
                :none => return 1
                else => match f using fv {
                    text::DynamicString => {
                        fv_s = text::AsString(fv)
                        if {
                            text::Eq(fv_s, "hart").Not() => return 2
                        }
                    }
                    else => return 3
                }
            }
            match json::GetField(v.ptr.*, "ver") using f {
                :none => return 4
                else => match f using fv {
                    s64 => if { fv != 1 => return 5 }
                    else => return 6
                }
            }
        }
        else => return 7
    }
    mut s_json = json::Stringify(j).Must()
    s_json_str = text::AsString(s_json)
    if {
        text::Contains(s_json_str, "\"name\":\"hart\"").Not() => return 8
    }
    text::Free(s_json.&mut)
    json::Free(j.&mut)

    # TOML parse + section + dotted key + array + free
    toml_src = "# config\nprofile = \"debug\"\n[build]\ncount = 1_000\nflags = [true, false]\n"
    mut tbl = toml::Parse(toml_src).Must()
    match toml::Get(tbl, "profile") using v {
        :none => return 10
        else => match v using tv {
            text::DynamicString => {
                tv_s = text::AsString(tv)
                if {
                    text::Eq(tv_s, "debug").Not() => return 11
                }
            }
            else => return 12
        }
    }
    match toml::Get(tbl, "build") using v {
        :none => return 13
        else => match v using tv {
            heap::MutHeapPtr[toml::TomlTable] => {
                match toml::Get(tv.ptr.*, "count") using cv {
                    :none => return 14
                    else => match cv using ctv {
                        s64 => if { ctv != 1000 => return 15 }
                        else => return 16
                    }
                }
            }
            else => return 17
        }
    }
    toml::Free(tbl.&mut)

    return 0
}
"##,
    )
    .unwrap();

    let out_dir = temp_out_dir("std_json_toml_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected std_json_and_toml to compile");
    let output = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(
        output.status.success(),
        "std_json_and_toml runtime failed: {:?}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn selfhost_regression_if_bool_atoms() {
    let dir = temp_out_dir("reg_if_bool_atoms");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use core::*

type Entry {
    kind u8
    is_dir Bool
}

fun Classify (d_type u8) Bool {
    return if {
        d_type == 4 => :true
        else => :false
    }
}

fun Main () s32 {
    e_dir = .{ kind Cast!(4)[u8], is_dir if { 4 == 4 => :true else => :false } }
    e_file = .{ kind Cast!(8)[u8], is_dir Classify(8) }
    if {
        e_dir.is_dir != :true => return 1
        e_file.is_dir != :false => return 2
        Classify(4) != :true => return 3
        Classify(1) != :false => return 4
    }
    return 0
}
"#,
    )
    .unwrap();

    let out_dir = temp_out_dir("reg_if_bool_atoms_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected selfhost_regression_if_bool_atoms to compile");
    let output = Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(
        output.status.success(),
        "selfhost_regression_if_bool_atoms failed: {:?}",
        output.status
    );
}

#[test]
fn selfhost_regression_single_line_log_and_type_info() {
    let dir = temp_out_dir("reg_oneline_log");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use core::*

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
"#,
    )
    .unwrap();

    let out_dir = temp_out_dir("reg_oneline_log_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected selfhost_regression_single_line_log_and_type_info to compile");
    let output = Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(output.status.success(), "run failed: {:?}", output.status);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 5, "expected 1 line per Log call, got:\n{stdout}");
    assert_eq!(lines[0], "42");
    assert_eq!(lines[1], "\"hello\"");
    assert!(lines[2].contains('1') && lines[2].contains('2'), "tuple line: {}", lines[2]);
    assert!(
        lines[3].contains('a') && lines[3].contains('1') && lines[3].contains("hi"),
        "struct line: {}",
        lines[3]
    );
    assert!(
        lines[4].contains(":log_info") && lines[4].contains("count") && lines[4].contains('3') && lines[4].contains("ok"),
        "record line: {}",
        lines[4]
    );
}

#[test]
fn selfhost_regression_union_canonical_order() {
    let dir = temp_out_dir("reg_union_order");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"use core::*

type AB (:a, s32) or (:b, s32)
type BA (:b, s32) or (:a, s32)

fun ReadAB (v AB) s32 {
    return match v using m {
        (:a, s32) => m.1 + 10
        (:b, s32) => m.1 + 20
    }
}

fun Main () s32 {
    v1 = Cast!(.(:a, 5))[BA]
    v2 = Cast!(.(:b, 7))[BA]
    if {
        ReadAB(v1) != 15 => return 1
        ReadAB(v2) != 27 => return 2
    }
    return 0
}
"#,
    )
    .unwrap();

    let out_dir = temp_out_dir("reg_union_order_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected selfhost_regression_union_canonical_order to compile");
    let output = Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(
        output.status.success(),
        "selfhost_regression_union_canonical_order failed: {:?}",
        output.status
    );
}

#[test]
fn selfhost_regression_fs_read_write_roundtrip() {
    let dir = temp_out_dir("reg_fs_rt");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let target_file = dir.join("payload.txt");
    let target_str = target_file.to_string_lossy();
    fs::write(
        dir.join("main.hart"),
        format!(
            r#"use core::*

fun Main () s32 {{
    @logger = default_logger
    @fs = fs::default_fs.&
    @heap = heap::default_heap.&
    @src = Src!()
    path = "{target_str}"
    payload = "hart-selfhost-fs-roundtrip-0123456789"
    fs::WriteFile(path, payload).Must()
    mut content = fs::ReadFile(path).Must()
    defer heap::VecFree(content.&mut)
    got = heap::VecAsSlice(content)
    if {{
        got.len != payload.len => return 1
    }}
    repeat got.len using i {{
        if {{
            got[i] != payload[i] => return 2
        }}
    }}
    return 0
}}
"#
        ),
    )
    .unwrap();

    let out_dir = temp_out_dir("reg_fs_rt_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = compile_project_cached(&dir, &out_dir)
        .expect("expected selfhost_regression_fs_read_write_roundtrip to compile");
    let output = Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(
        output.status.success(),
        "selfhost_regression_fs_read_write_roundtrip failed: {:?}",
        output.status
    );
}
