use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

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

    let bin_path = match hart::driver::compile_project_to(&path, &out_dir) {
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

    let res = hart::driver::compile_project_to(&path, &out_dir);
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
        "captured variable '@impl' is not defined in this scope",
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
    assert!(parse_hart_str("pub fun c_func_name (x s32) s32 from \"c_func_name\"").unwrap_err().contains("must be PascalCase"));

    // Type names must be PascalCase
    assert!(parse_hart_str("type my_type s32").unwrap_err().contains("must be PascalCase"));
    assert!(parse_hart_str("type Box<t> = { val: t }").is_err());

    // Constants, variables, parameters, fields, modules, and atoms must be snake_case
    assert!(parse_hart_str("const MyConst s32 1").unwrap_err().contains("must be snake_case"));
    assert!(parse_hart_str("fun Main () :none { myVar = 1 }").unwrap_err().contains("must be snake_case"));
    assert!(parse_hart_str("fun Main () :none { mut MyVar = 1 }").unwrap_err().contains("must be snake_case"));
    assert!(parse_hart_str("fun Foo (BadParam s32) :none {}").unwrap_err().contains("must be snake_case"));
    assert!(parse_hart_str("type Foo { BadField s32 }").unwrap_err().contains("must be snake_case"));
    assert!(parse_hart_str("mod MyMod").unwrap_err().contains("must be snake_case"));

    // External `from` functions use PascalCase in Hart and a string linker symbol after `from`
    assert!(parse_hart_str("pub fun CFuncName (x s32) s32 from \"c_func_name\"").is_ok());
    // Optional type annotation on const
    assert!(parse_hart_str("const inferred_c 42").is_ok());
    assert!(parse_hart_str("pub const typed_c s32 42").is_ok());
}

#[test]
fn err_diagnostic_preserves_aliases() {
    let dir = temp_out_dir("err_diagnostic_preserves_aliases");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let main_hart = dir.join("main.hart");
    fs::write(
        &main_hart,
        "use std::*\nfun TakeStr (s String) :none {}\nfun Main () :none {\n    TakeStr(123)\n}\n",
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
        "use std::*\nfun Second [A, B](a A, b B) B { return b }\nfun Main () :none {\n    @impl = default_impl.&\n    @src = Src!()\n    Must[String, _](ToString(\"partial_first\", default_to_string_cfg))\n    Must[_, _](ToString(\"explicit_inferred\", default_to_string_cfg))\n    Must(ToString(\"inferred\", default_to_string_cfg))\n    Second[_, s32](\"hi\", 42 as s32)\n}\n",
    )
    .unwrap();
    let out_dir = temp_out_dir("generic_must_out");
    let _ = fs::remove_dir_all(&out_dir);
    let res = hart::driver::compile_project_to(&dir, &out_dir);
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
        "use std::*\ntype Pair [A, B] { first A, second B }\nfun Main () s32 {\n    p = .{ first = 10 as s32, second = \"hi\" } as Pair[s32, String]\n    return p.first\n}\n",
    )
    .unwrap();
    let out_dir = temp_out_dir("generic_type_explicit_out");
    let _ = fs::remove_dir_all(&out_dir);
    let res = hart::driver::compile_project_to(&dir, &out_dir);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(res.is_ok(), "expected generic Pair[s32, String] to compile, got: {:?}", res.err());

    let err_dir = temp_out_dir("generic_type_explicit_arity_err");
    let _ = fs::remove_dir_all(&err_dir);
    fs::create_dir_all(&err_dir).unwrap();
    fs::write(
        err_dir.join("main.hart"),
        "type Pair [A, B] { first A, second B }\nfun Main () s32 {\n    p = .{ first = 10 as s32, second = 20 as s32 } as Pair[s32]\n    return p.first\n}\n",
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
        "use std::*\ntype Pair [A, B] { first A, second B }\nfun Main () s32 {\n    x = 42 as s32\n    ti = x.TypeInfo!()\n    sz = x.SizeOf!()\n    if { sz != (4 as usize) => return 9 else => :none }\n    pti = TypeInfo![Pair[s32, String]]()\n    uti = TypeInfo![s32 or String]()\n    r1 = match ti using v {\n        (:int, IntInfo) => if {\n            v.1.size == (4 as usize) => if {\n                v.1.align == (4 as usize) => if {\n                    v.1.is_signed == :true => 0\n                    else => 4\n                }\n                else => 3\n            }\n            else => 2\n        }\n        else => 1\n    }\n    if { r1 != 0 => return r1 else => :none }\n    r2 = match pti using v {\n        (:struct, StructInfo) => if {\n            v.1.field_count == (2 as usize) => 0\n            else => 6\n        }\n        else => 5\n    }\n    if { r2 != 0 => return r2 else => :none }\n    return match uti using v {\n        (:union, UnionInfo) => if {\n            v.1.variant_count == (2 as usize) => 0\n            else => 8\n        }\n        else => 7\n    }\n}\n",
    )
    .unwrap();
    let out_dir = temp_out_dir("type_info_intrinsic_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = hart::driver::compile_project_to(&dir, &out_dir).expect("expected TypeInfo! test to compile");
    let status = std::process::Command::new("sh")
        .env("HOME", "/tmp")
        .arg(&bin)
        .status()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&out_dir);
    assert!(status.success(), "TypeInfo! runtime check failed with {:?}", status);
}

#[test]
fn stdcore_must_panic_at_caller() {
    let dir = temp_out_dir("stdcore_must_panic");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        "use std::*\nfun Fail () Result[s64, String] { return .(:error, \"boom\") }\nfun Main () s32 {\n    @impl = default_impl.&\n    @src = Src!()\n    Must(Fail())\n    return 0\n}\n",
    )
    .unwrap();
    let out_dir = temp_out_dir("stdcore_must_panic_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = hart::driver::compile_project_to(&dir, &out_dir).expect("expected stdcore_must_panic to compile");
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
        combined.contains("main.hart") && combined.contains("5") && combined.contains("must failed"),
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
fn struct_compound_field_assignment() {
    let dir = temp_out_dir("struct_compound");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("main.hart"),
        r#"type Inner { a s64, b s64 }
type Outer { count s64, inner Inner }

fun Main () s32 {
    mut o = .{ count = 10, inner = .{ a = 2, b = 3 } } as Outer
    o = .{
        ...o
        count += 5
        inner = .{ ...o.inner, a *= 4 }
    }
    if {
        o.count != 15 => return 1
        o.inner.a != 8 => return 2
        o.inner.b != 3 => return 3
        else => :none
    }
    return 0
}
"#,
    )
    .unwrap();
    let out_dir = temp_out_dir("struct_compound_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = hart::driver::compile_project_to(&dir, &out_dir).expect("expected struct_compound to compile");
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
    @scale = 3 as s32
    sum = 1 as s32
        + 2
        + 3
    bx = .{ x = sum, y = 4 } as Box
    if { bx.x != 6 => return 1 else => :none }

    field_from_cast = (.{ x = 7 as s32, y = 8 as s32 } as Box).x
    if { field_from_cast != 7 => return 2 else => :none }

    sz = (10 as s32).SizeOf!()
    if { sz != (4 as usize) => return 3 else => :none }

    mut count = 0 as s32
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

    applied = Apply(Mul, 4 as s32)
    if { applied != 12 => return 5 else => :none }

    mut b2 = .{ ...bx, x = 20 } as Box
    if { b2.x != 20 => return 6 else => :none }
    if { b2.y != 4 => return 7 else => :none }

    return 0
}
"#,
    )
    .unwrap();
    let out_dir = temp_out_dir("ll1_edge_cases_out");
    let _ = fs::remove_dir_all(&out_dir);
    let bin = hart::driver::compile_project_to(&dir, &out_dir)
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
