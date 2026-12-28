use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use inkwell::OptimizationLevel;
use inkwell::context::Context;
use inkwell::targets::{CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetTriple};

use crate::codegen::Codegen;
use crate::sema::{Checker, ModuleResolver};
use crate::syntax::{
    CallOverride, CompiledModule, Definition, Expression, ExternalFunction, IfArm, Lexer, LogicalModule,
    MatchArm, Parameter, Parser, Signature, SourceFile, StructFieldInit, Type, TypeAlias,
    UseDirective, format_error,
};

pub const X86_64_TARGET_TRIPLE: &str = "x86_64-unknown-linux-musl";
pub const AARCH64_TARGET_TRIPLE: &str = "aarch64-unknown-linux-musl";

fn format_duration(d: std::time::Duration) -> String {
    let nanos = d.as_nanos();
    if nanos < 1_000 {
        format!("{}ns", nanos)
    } else if nanos < 1_000_000 {
        format!("{:.2}µs", d.as_secs_f64() * 1_000_000.0)
    } else if nanos < 1_000_000_000 {
        format!("{:.2}ms", d.as_secs_f64() * 1_000.0)
    } else {
        format!("{:.2}s", d.as_secs_f64())
    }
}

fn run_tool_command(
    cmd_path: &Path,
    args: &[&str],
    tmp_dir: &str,
) -> std::io::Result<std::process::ExitStatus> {
    match Command::new(cmd_path)
        .env("TMPDIR", tmp_dir)
        .args(args)
        .status()
    {
        Err(err) if err.raw_os_error() == Some(8) => {
            // Exec format error: try executing via `sh` (common for APE binaries on Linux when binfmt_misc is not active)
            Command::new("sh")
                .arg(cmd_path)
                .env("TMPDIR", tmp_dir)
                .args(args)
                .status()
        }
        res => res,
    }
}

pub fn get_hart_home_dir() -> Option<PathBuf> {
    if let Some(hart_home) = env::var_os("HART_HOME") {
        return Some(PathBuf::from(hart_home));
    }
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(|home| PathBuf::from(home).join(".hart"))
}

fn get_cosmocc_dir() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("HART_COSMOCC") {
        let p = PathBuf::from(path);
        if p.join("bin").join("apelink").exists() {
            return Ok(p);
        }
    }
    if let Some(hart_home) = get_hart_home_dir() {
        let p = hart_home.join("cosmocc");
        if p.join("bin").join("apelink").exists() {
            return Ok(p);
        }
    }
    let local_cosmo = env::var_os("HOME")
        .map(|h| PathBuf::from(h).join(".local").join("opt").join("cosmocc"));
    if let Some(p) = local_cosmo {
        if p.join("bin").join("apelink").exists() {
            return Ok(p);
        }
    }
    let vendor_cosmo = PathBuf::from("vendor").join("cosmocc");
    if vendor_cosmo.join("bin").join("apelink").exists() {
        return Ok(vendor_cosmo);
    }
    Err("could not find Cosmopolitan toolchain ('cosmocc'). Ensure it is installed in '~/.hart/cosmocc' or '~/.local/opt/cosmocc'.".to_string())
}

include!(concat!(env!("OUT_DIR"), "/embedded_std.rs"));

fn detect_elf_or_ar_arch(path: &Path, bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 20 && &bytes[0..4] == b"\x7fELF" {
        let e_machine = u16::from_le_bytes([bytes[18], bytes[19]]);
        return match e_machine {
            62 => Some("x86_64"),
            183 => Some("aarch64"),
            _ => None,
        };
    }
    if bytes.len() >= 8 && &bytes[0..8] == b"!<arch>\n" {
        if let Some(pos) = bytes.windows(4).position(|w| w == b"\x7fELF") {
            if let Some(arch) = detect_elf_or_ar_arch(path, &bytes[pos..]) {
                return Some(arch);
            }
        }
        let name = path.to_string_lossy();
        if name.contains("x86_64") {
            return Some("x86_64");
        }
        if name.contains("aarch64") {
            return Some("aarch64");
        }
    }
    None
}

fn collect_precomp_dir_objs(
    dir: &Path,
    embedded_names: &HashSet<String>,
    x86_out: &mut Vec<PathBuf>,
    aarch64_out: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_precomp_dir_objs(&path, embedded_names, x86_out, aarch64_out)?;
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("o") | Some("a")
        ) {
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if embedded_names.contains(&file_name) {
                continue;
            }
            let bytes = fs::read(&path).map_err(|e| {
                format!("failed to read precomp object '{}': {}", path.display(), e)
            })?;
            match detect_elf_or_ar_arch(&path, &bytes) {
                Some("x86_64") => x86_out.push(path),
                Some("aarch64") => aarch64_out.push(path),
                _ => {}
            }
        }
    }
    Ok(())
}

fn scan_precomp_dirs_recursive(
    dir: &Path,
    seen_dirs: &mut HashSet<PathBuf>,
    embedded_names: &HashSet<String>,
    x86_out: &mut Vec<PathBuf>,
    aarch64_out: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    let mut subdirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();
    for sub in subdirs {
        let name = sub.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name == "build" || name.starts_with('.') {
            continue;
        }
        if name == "precomp" {
            if seen_dirs.insert(sub.clone()) {
                collect_precomp_dir_objs(&sub, embedded_names, x86_out, aarch64_out)?;
            }
        } else {
            scan_precomp_dirs_recursive(&sub, seen_dirs, embedded_names, x86_out, aarch64_out)?;
        }
    }
    Ok(())
}

fn collect_precomp_objects(
    source_paths: &[PathBuf],
    mods_dir: &Path,
) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
    let mut x86_out = Vec::new();
    let mut aarch64_out = Vec::new();
    let mut embedded_names = HashSet::new();

    if !EMBEDDED_PRECOMP_FILES.is_empty() {
        let embedded_dir = mods_dir.join("precomp");
        fs::create_dir_all(&embedded_dir).map_err(|e| {
            format!("failed to create '{}': {}", embedded_dir.display(), e)
        })?;
        for (rel_path, bytes) in EMBEDDED_PRECOMP_FILES {
            let dest = embedded_dir.join(rel_path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| {
                    format!("failed to create '{}': {}", parent.display(), e)
                })?;
            }
            let needs_write = match fs::read(&dest) {
                Ok(existing) => existing != *bytes,
                Err(_) => true,
            };
            if needs_write {
                fs::write(&dest, bytes).map_err(|e| {
                    format!("failed to write '{}': {}", dest.display(), e)
                })?;
            }
            if let Some(name) = Path::new(rel_path).file_name().and_then(|n| n.to_str()) {
                embedded_names.insert(name.to_string());
            }
            match detect_elf_or_ar_arch(&dest, bytes) {
                Some("x86_64") => x86_out.push(dest),
                Some("aarch64") => aarch64_out.push(dest),
                _ => {}
            }
        }
    }

    let mut seen_dirs = HashSet::new();
    for src_path in source_paths {
        let base_dir = if src_path.is_file() {
            src_path.parent().unwrap_or(src_path.as_path())
        } else {
            src_path.as_path()
        };
        scan_precomp_dirs_recursive(
            base_dir,
            &mut seen_dirs,
            &embedded_names,
            &mut x86_out,
            &mut aarch64_out,
        )?;
    }

    Ok((x86_out, aarch64_out))
}

pub fn discover_logical_modules(dirs: &[PathBuf]) -> Result<Vec<LogicalModule>, String> {
    let mut hart_files = Vec::new();
    let mut visited_dirs = Vec::new();

    fn collect_hart_files(
        dir: &Path,
        files: &mut Vec<PathBuf>,
        visited: &mut Vec<PathBuf>,
    ) -> Result<(), String> {
        let canonical = dir.canonicalize().map_err(|e| e.to_string())?;
        if visited.contains(&canonical) {
            return Ok(());
        }
        visited.push(canonical);

        let entries =
            fs::read_dir(dir).map_err(|e| format!("cannot read '{}': {}", dir.display(), e))?;

        let mut subdirs = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name != "build" && !name.starts_with('.') {
                    subdirs.push(path);
                }
            } else if path.extension().and_then(|e| e.to_str()) == Some("hart") {
                files.push(path);
            }
        }

        subdirs.sort();
        for subdir in subdirs {
            collect_hart_files(&subdir, files, visited)?;
        }

        Ok(())
    }

    for path in dirs {
        if path.is_dir() {
            collect_hart_files(path, &mut hart_files, &mut visited_dirs)?;
        } else {
            return Err(format!("source path '{}' must be a directory", path.display()));
        }
    }

    hart_files.sort();
    {
        let mut seen = HashSet::new();
        hart_files.retain(|p| {
            let key = p.canonicalize().unwrap_or_else(|_| p.clone());
            seen.insert(key)
        });
    }

    // Map named module -> (Vec<UseDirective> uses, PathBuf first_dir, Vec<SourceFile>)
    let mut named_modules: HashMap<
        String,
        (
            Vec<UseDirective>,
            PathBuf,
            Vec<SourceFile>,
        ),
    > = HashMap::new();
    let mut unnamed_modules: Vec<LogicalModule> = Vec::new();

    let mut sources: Vec<(PathBuf, String)> = EMBEDDED_STD_FILES
        .iter()
        .map(|(path, content)| (PathBuf::from(path), (*content).to_string()))
        .collect();

    for path in hart_files {
        let code = fs::read_to_string(&path)
            .map_err(|e| format!("failed to read '{}': {}", path.display(), e))?;
        sources.push((path, code));
    }

    let mut parsed_slots: Vec<Option<(PathBuf, crate::syntax::ParsedFile)>> =
        vec![None; sources.len()];
    let next_src = std::sync::atomic::AtomicUsize::new(0);
    let parse_workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(sources.len().max(1));
    let first_parse_err: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let slot_mutexes: Vec<std::sync::Mutex<()>> = (0..sources.len()).map(|_| std::sync::Mutex::new(())).collect();
    let parsed_ptr = parsed_slots.as_mut_ptr() as usize;

    std::thread::scope(|s| {
        for _ in 0..parse_workers {
            std::thread::Builder::new()
                .stack_size(16 * 1024 * 1024)
                .spawn_scoped(s, || loop {
                    if first_parse_err.lock().unwrap().is_some() {
                        break;
                    }
                    let i = next_src.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= sources.len() {
                        break;
                    }
                    let (ref path, ref code) = sources[i];
                    let res = (|| -> Result<crate::syntax::ParsedFile, String> {
                        let (tokens, spans) =
                            Lexer::new_with_file(code.clone(), path.display().to_string())
                                .tokenize_with_spans()?;
                        let mut parser = Parser::new_with_spans(tokens, spans);
                        parser
                            .parse_file_declarations(&path.display().to_string())
                            .map_err(|error| format_error(parser.current_span(), &error))
                    })();
                    match res {
                        Ok(pf) => {
                            let _g = slot_mutexes[i].lock().unwrap();
                            unsafe {
                                *((parsed_ptr as *mut Option<(PathBuf, crate::syntax::ParsedFile)>)
                                    .add(i)) = Some((path.clone(), pf));
                            }
                        }
                        Err(e) => {
                            let mut g = first_parse_err.lock().unwrap();
                            if g.is_none() {
                                *g = Some(e);
                            }
                            break;
                        }
                    }
                })
                .unwrap();
        }
    });
    if let Some(err) = first_parse_err.into_inner().unwrap() {
        return Err(err);
    }

    for (path, parsed_file) in parsed_slots.into_iter().flatten() {

        match parsed_file.module_name {
            Some(name) => {
                let entry = named_modules
                    .entry(name)
                    .or_insert_with(|| (Vec::new(), path.clone(), Vec::new()));
                entry.0.extend(parsed_file.uses);
                entry.2.push(parsed_file.source_file);
            }
            None => {
                unnamed_modules.push(LogicalModule {
                    name: None,
                    dir_path: path.parent().unwrap_or(Path::new("")).display().to_string(),
                    source_files: vec![parsed_file.source_file],
                    uses: parsed_file.uses,
                });
            }
        }
    }

    let mut result = Vec::new();
    let mut named_keys: Vec<String> = named_modules.keys().cloned().collect();
    named_keys.sort();

    let project_dir_prefix = dirs.last().map(|d| d.display().to_string()).unwrap_or_default();
    let (project_unnamed, std_unnamed): (Vec<_>, Vec<_>) = unnamed_modules
        .into_iter()
        .partition(|m| !project_dir_prefix.is_empty() && m.dir_path.starts_with(&project_dir_prefix));

    result.extend(std_unnamed);

    for name in named_keys {
        let (uses, first_path, files) = named_modules.remove(&name).unwrap();
        result.push(LogicalModule {
            name: Some(name),
            dir_path: first_path
                .parent()
                .unwrap_or(Path::new(""))
                .display()
                .to_string(),
            source_files: files,
            uses,
        });
    }

    result.extend(project_unnamed);

    Ok(result)
}

fn canonicalize_type(ty: &Type, checker: &Checker) -> Result<Type, String> {
    checker.resolve_type(ty)
}

fn canonicalize_signature(sig: &Signature, checker: &Checker) -> Result<Signature, String> {
    let mut resolved_params = Vec::with_capacity(sig.parameters.len());
    for p in &sig.parameters {
        resolved_params.push(Parameter {
            name: p.name.clone(),
            ty: canonicalize_type(&p.ty, checker)?,
        });
    }

    let mut resolved_captured = Vec::with_capacity(sig.captured.len());
    for cap in &sig.captured {
        resolved_captured.push(Parameter {
            name: cap.name.clone(),
            ty: canonicalize_type(&cap.ty, checker)?,
        });
    }

    let resolved_ret = canonicalize_type(sig.return_type.as_ref(), checker)?;
    Ok(Signature {
        captured: resolved_captured,
        parameters: resolved_params,
        return_type: Box::new(resolved_ret),
        is_variadic: sig.is_variadic,
    })
}

fn canonicalize_expression(expr: &Expression, checker: &Checker) -> Result<Expression, String> {
    match expr {
        Expression::Spanned { expression, span } => Ok(Expression::Spanned {
            expression: Box::new(
                canonicalize_expression(expression, checker)
                    .map_err(|error| format_error(span, &error))?,
            ),
            span: span.clone(),
        }),
        Expression::Integer(v) => Ok(Expression::Integer(*v)),
        Expression::String(v) => Ok(Expression::String(v.clone())),
        Expression::Symbol(v) => Ok(Expression::Symbol(v.clone())),
        Expression::Identifier(name) => Ok(Expression::Identifier(name.clone())),
        Expression::Array(elements) => {
            let mut resolved = Vec::with_capacity(elements.len());
            for el in elements {
                resolved.push(canonicalize_expression(el, checker)?);
            }
            Ok(Expression::Array(resolved))
        }
        Expression::Struct(fields) => {
            let mut resolved = Vec::with_capacity(fields.len());
            for f in fields {
                resolved.push(StructFieldInit {
                    name: f.name.clone(),
                    value: canonicalize_expression(&f.value, checker)?,
                });
            }
            Ok(Expression::Struct(resolved))
        }
        Expression::Spread(expr) => {
            Ok(Expression::Spread(Box::new(canonicalize_expression(expr, checker)?)))
        }
        Expression::Tuple(elements) => {
            let mut resolved = Vec::with_capacity(elements.len());
            for el in elements {
                resolved.push(canonicalize_expression(el, checker)?);
            }
            Ok(Expression::Tuple(resolved))
        }
        Expression::Binary {
            left,
            operator,
            right,
        } => Ok(Expression::Binary {
            left: Box::new(canonicalize_expression(left, checker)?),
            operator: operator.clone(),
            right: Box::new(canonicalize_expression(right, checker)?),
        }),
        Expression::Comparison {
            left,
            operator,
            right,
        } => Ok(Expression::Comparison {
            left: Box::new(canonicalize_expression(left, checker)?),
            operator: operator.clone(),
            right: Box::new(canonicalize_expression(right, checker)?),
        }),
        Expression::Cast { expression, ty, .. } => Ok(Expression::Cast {
            expression: Box::new(canonicalize_expression(expression, checker)?),
            ty: canonicalize_type(ty, checker)?,
            is_explicit: false,
        }),
        Expression::CastCall { expression, target, source, is_ufcs } => Ok(Expression::CastCall {
            expression: Box::new(canonicalize_expression(expression, checker)?),
            target: canonicalize_type(target, checker)?,
            source: match source {
                Some(src) => Some(canonicalize_type(src, checker)?),
                None => None,
            },
            is_ufcs: *is_ufcs,
        }),
        Expression::Call { target, type_arguments, arguments, overrides } => {
            let mut resolved_args = Vec::with_capacity(arguments.len());
            for arg in arguments {
                resolved_args.push(canonicalize_expression(arg, checker)?);
            }
            let mut resolved_overrides = Vec::with_capacity(overrides.len());
            for ov in overrides {
                resolved_overrides.push(CallOverride {
                    name: ov.name.clone(),
                    value: canonicalize_expression(&ov.value, checker)?,
                });
            }
            Ok(Expression::Call {
                target: Box::new(canonicalize_expression(target, checker)?),
                type_arguments: type_arguments.clone(),
                arguments: resolved_args,
                overrides: resolved_overrides,
            })
        }
        Expression::Index { expression, index } => Ok(Expression::Index {
            expression: Box::new(canonicalize_expression(expression, checker)?),
            index: Box::new(canonicalize_expression(index, checker)?),
        }),
        Expression::Member { expression, field } => Ok(Expression::Member {
            expression: Box::new(canonicalize_expression(expression, checker)?),
            field: field.clone(),
        }),
        Expression::AddressOf { expression, is_mut } => Ok(Expression::AddressOf {
            expression: Box::new(canonicalize_expression(expression, checker)?),
            is_mut: *is_mut,
        }),
        Expression::Dereference(e) => Ok(Expression::Dereference(Box::new(
            canonicalize_expression(e, checker)?,
        ))),
        Expression::Block(exprs) => {
            let mut resolved = Vec::with_capacity(exprs.len());
            for e in exprs {
                resolved.push(canonicalize_expression(e, checker)?);
            }
            Ok(Expression::Block(resolved))
        }
        Expression::Defer(e) => Ok(Expression::Defer(Box::new(canonicalize_expression(
            e, checker,
        )?))),
        Expression::Discard(e) => Ok(Expression::Discard(Box::new(canonicalize_expression(
            e, checker,
        )?))),
        Expression::Return(e) => Ok(Expression::Return(Box::new(canonicalize_expression(
            e, checker,
        )?))),
        Expression::Yield(e) => Ok(Expression::Yield(Box::new(canonicalize_expression(
            e, checker,
        )?))),
        Expression::Break => Ok(Expression::Break),
        Expression::Continue => Ok(Expression::Continue),
        Expression::Let { name, value } => Ok(Expression::Let {
            name: name.clone(),
            value: Box::new(canonicalize_expression(value, checker)?),
        }),
        Expression::Var { name, ty, value } => {
            let resolved_ty = match ty {
                Some(t) => Some(canonicalize_type(t, checker)?),
                None => None,
            };
            let resolved_val = match value {
                Some(v) => Some(Box::new(canonicalize_expression(v, checker)?)),
                None => None,
            };
            Ok(Expression::Var {
                name: name.clone(),
                ty: resolved_ty,
                value: resolved_val,
            })
        }
        Expression::Assign { target, value } => Ok(Expression::Assign {
            target: Box::new(canonicalize_expression(target, checker)?),
            value: Box::new(canonicalize_expression(value, checker)?),
        }),
        Expression::Repeat {
            count,
            binder,
            body,
        } => Ok(Expression::Repeat {
            count: Box::new(canonicalize_expression(count, checker)?),
            binder: binder.clone(),
            body: Box::new(canonicalize_expression(body, checker)?),
        }),
        Expression::RepeatWhile {
            condition,
            binder,
            body,
        } => Ok(Expression::RepeatWhile {
            condition: Box::new(canonicalize_expression(condition, checker)?),
            binder: binder.clone(),
            body: Box::new(canonicalize_expression(body, checker)?),
        }),
        Expression::RepeatUntil {
            condition,
            binder,
            body,
        } => Ok(Expression::RepeatUntil {
            condition: Box::new(canonicalize_expression(condition, checker)?),
            binder: binder.clone(),
            body: Box::new(canonicalize_expression(body, checker)?),
        }),
        Expression::For {
            iterable,
            binder,
            body,
        } => Ok(Expression::For {
            iterable: Box::new(canonicalize_expression(iterable, checker)?),
            binder: binder.clone(),
            body: Box::new(canonicalize_expression(body, checker)?),
        }),
        Expression::If { arms } => {
            let mut resolved_arms = Vec::with_capacity(arms.len());
            for arm in arms {
                let cond = match &arm.condition {
                    crate::syntax::IfCondition::Expression(e) => {
                        crate::syntax::IfCondition::Expression(canonicalize_expression(e, checker)?)
                    }
                    crate::syntax::IfCondition::Else => crate::syntax::IfCondition::Else,
                };
                let body = Box::new(canonicalize_expression(&arm.body, checker)?);
                resolved_arms.push(IfArm {
                    condition: cond,
                    body,
                });
            }
            Ok(Expression::If {
                arms: resolved_arms,
            })
        }
        Expression::Match {
            target,
            binding_name,
            arms,
        } => {
            let resolved_target = canonicalize_expression(target, checker)?;
            let mut resolved_arms = Vec::with_capacity(arms.len());
            for arm in arms {
                let variant_type = match &arm.variant_type {
                    Some(ty) => Some(canonicalize_type(ty, checker)?),
                    None => None,
                };
                resolved_arms.push(MatchArm {
                    variant_type,
                    body: Box::new(canonicalize_expression(&arm.body, checker)?),
                });
            }
            Ok(Expression::Match {
                target: Box::new(resolved_target),
                binding_name: binding_name.clone(),
                arms: resolved_arms,
            })
        }
        Expression::LayoutOf(ty) => Ok(Expression::LayoutOf(canonicalize_type(ty, checker)?)),
        Expression::TypeInfo(ty) => Ok(Expression::TypeInfo(canonicalize_type(ty, checker)?)),
        Expression::AsTypeOf { expression, target } => Ok(Expression::AsTypeOf {
            expression: Box::new(canonicalize_expression(expression, checker)?),
            target: Box::new(canonicalize_expression(target, checker)?),
        }),
        Expression::Slice(expr) => Ok(Expression::Slice(Box::new(canonicalize_expression(expr, checker)?))),
        Expression::Src { line, file } => Ok(Expression::Src {
            line: *line,
            file: file.clone(),
        }),
        Expression::Function { signature, body } => {
            let mut captured = Vec::with_capacity(signature.captured.len());
            for cap in &signature.captured {
                captured.push(Parameter {
                    name: cap.name.clone(),
                    ty: canonicalize_type(&cap.ty, checker)?,
                });
            }
            let mut params = Vec::with_capacity(signature.parameters.len());
            for p in &signature.parameters {
                params.push(Parameter {
                    name: p.name.clone(),
                    ty: canonicalize_type(&p.ty, checker)?,
                });
            }
            Ok(Expression::Function {
                signature: Signature {
                    captured,
                    parameters: params,
                    return_type: Box::new(canonicalize_type(&signature.return_type, checker)?),
                    is_variadic: signature.is_variadic,
                },
                body: Box::new(canonicalize_expression(body, checker)?),
            })
        }
    }
}

fn insert_qualified_global_def(
    global_resolved_definitions: &mut HashMap<String, Type>,
    module_name: Option<&str>,
    def_name: &str,
    ty: Type,
) {
    global_resolved_definitions.insert(def_name.to_string(), ty.clone());
    if let Some(name) = module_name {
        let segments: Vec<&str> = name.split("::").collect();
        for start in 0..segments.len() {
            let qualified = format!("{}::{}", segments[start..].join("::"), def_name);
            global_resolved_definitions.insert(qualified, ty.clone());
        }
    }
}

fn canonicalize_module_aliases(
    modules: &mut [crate::syntax::LogicalModule],
    module_scopes: &mut [crate::sema::ModuleScope],
) {
    for _ in 0..3 {
        let mut shared_canonical_targets: HashMap<(String, String), Type> = HashMap::new();
        for (module, scope) in modules.iter().zip(module_scopes.iter()) {
            let checker = Checker::new(scope);
            let mut alias_keys: Vec<&String> = scope.type_aliases.keys().collect();
            alias_keys.sort();
            for name in alias_keys {
                let prov = &scope.type_aliases[name];
                if !prov.item.type_parameters.is_empty() {
                    continue;
                }
                if module.source_files.iter().any(|f| f.file_path == prov.originating_file) {
                    if let Ok(target) = canonicalize_type(&prov.item.target, &checker) {
                        shared_canonical_targets.entry((prov.originating_file.clone(), name.clone())).or_insert(target);
                    }
                }
            }
            let mut home_keys: Vec<&String> = scope.home_type_aliases.keys().collect();
            home_keys.sort();
            for name in home_keys {
                let prov = &scope.home_type_aliases[name];
                if !prov.item.type_parameters.is_empty() {
                    continue;
                }
                if module.source_files.iter().any(|f| f.file_path == prov.originating_file) {
                    if let Ok(target) = canonicalize_type(&prov.item.target, &checker) {
                        shared_canonical_targets.entry((prov.originating_file.clone(), name.clone())).or_insert(target);
                    }
                }
            }
            for file in &module.source_files {
                for alias in &file.type_aliases {
                    if let Ok(target) = canonicalize_type(&alias.target, &checker) {
                        shared_canonical_targets.entry((file.file_path.clone(), alias.name.clone())).or_insert(target);
                    }
                }
            }
        }

        for (module, scope) in modules.iter_mut().zip(module_scopes.iter_mut()) {
            for (name, prov) in scope.type_aliases.iter_mut() {
                if let Some(target) = shared_canonical_targets.get(&(prov.originating_file.clone(), name.clone())) {
                    prov.item.target = target.clone();
                }
            }
            for (name, prov) in scope.home_type_aliases.iter_mut() {
                if let Some(target) = shared_canonical_targets.get(&(prov.originating_file.clone(), name.clone())) {
                    prov.item.target = target.clone();
                }
            }
            for file in &mut module.source_files {
                for alias in &mut file.type_aliases {
                    if let Some(target) = shared_canonical_targets.get(&(file.file_path.clone(), alias.name.clone())) {
                        alias.target = target.clone();
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompileOptions {
    pub target: crate::config::BuildTarget,
    pub binary_name: String,
    pub opt_level: OptimizationLevel,
    pub profile: crate::config::BuildProfile,
    pub build_dir: Option<PathBuf>,
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self {
            target: crate::config::BuildTarget::Both,
            binary_name: "main".to_string(),
            opt_level: OptimizationLevel::Default,
            profile: crate::config::BuildProfile::Release,
            build_dir: None,
        }
    }
}

fn compute_module_waves(modules: &[LogicalModule]) -> Vec<(Vec<usize>, bool)> {
    let n = modules.len();
    let mut mod_name_to_idx: HashMap<&str, usize> = HashMap::new();
    for (idx, m) in modules.iter().enumerate() {
        if let Some(name) = &m.name {
            mod_name_to_idx.insert(name.as_str(), idx);
        }
    }

    let mut deps: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (idx, m) in modules.iter().enumerate() {
        let mut seen = HashSet::new();
        for u in &m.uses {
            let full = u.path.join("::");
            if let Some(&dep) = mod_name_to_idx.get(full.as_str()) {
                if dep != idx && seen.insert(dep) {
                    deps[idx].push(dep);
                }
            }
            if !u.is_glob && u.path.len() > 1 {
                let parent = u.path[..u.path.len() - 1].join("::");
                if let Some(&dep) = mod_name_to_idx.get(parent.as_str()) {
                    if dep != idx && seen.insert(dep) {
                        deps[idx].push(dep);
                    }
                }
            }
        }
    }

    // Tarjan's strongly connected components
    struct Tarjan<'a> {
        deps: &'a [Vec<usize>],
        index: usize,
        indices: Vec<Option<usize>>,
        lowlink: Vec<usize>,
        on_stack: Vec<bool>,
        stack: Vec<usize>,
        sccs: Vec<Vec<usize>>,
    }
    impl<'a> Tarjan<'a> {
        fn visit(&mut self, v: usize) {
            self.indices[v] = Some(self.index);
            self.lowlink[v] = self.index;
            self.index += 1;
            self.stack.push(v);
            self.on_stack[v] = true;

            for &w in &self.deps[v] {
                if self.indices[w].is_none() {
                    self.visit(w);
                    self.lowlink[v] = self.lowlink[v].min(self.lowlink[w]);
                } else if self.on_stack[w] {
                    self.lowlink[v] = self.lowlink[v].min(self.indices[w].unwrap());
                }
            }

            if self.lowlink[v] == self.indices[v].unwrap() {
                let mut scc = Vec::new();
                while let Some(w) = self.stack.pop() {
                    self.on_stack[w] = false;
                    scc.push(w);
                    if w == v {
                        break;
                    }
                }
                scc.sort_unstable();
                self.sccs.push(scc);
            }
        }
    }

    let mut tarjan = Tarjan {
        deps: &deps,
        index: 0,
        indices: vec![None; n],
        lowlink: vec![0; n],
        on_stack: vec![false; n],
        stack: Vec::new(),
        sccs: Vec::new(),
    };
    for v in 0..n {
        if tarjan.indices[v].is_none() {
            tarjan.visit(v);
        }
    }

    let sccs = tarjan.sccs;
    let num_sccs = sccs.len();
    let mut comp_of = vec![0usize; n];
    for (cid, scc) in sccs.iter().enumerate() {
        for &v in scc {
            comp_of[v] = cid;
        }
    }

    let mut comp_deps: Vec<HashSet<usize>> = vec![HashSet::new(); num_sccs];
    let mut comp_dependents: Vec<Vec<usize>> = vec![Vec::new(); num_sccs];
    for (cid, scc) in sccs.iter().enumerate() {
        for &v in scc {
            for &d in &deps[v] {
                let dc = comp_of[d];
                if dc != cid && comp_deps[cid].insert(dc) {
                    comp_dependents[dc].push(cid);
                }
            }
        }
    }

    let mut in_degree: Vec<usize> = comp_deps.iter().map(|d| d.len()).collect();
    let mut current: Vec<usize> = (0..num_sccs).filter(|&c| in_degree[c] == 0).collect();
    let mut waves = Vec::new();

    while !current.is_empty() {
        let mut acyclic_mods = Vec::new();
        let mut next = Vec::new();
        for &cid in &current {
            if sccs[cid].len() > 1 {
                waves.push((sccs[cid].clone(), true));
            } else {
                acyclic_mods.extend_from_slice(&sccs[cid]);
            }
            for &dep_cid in &comp_dependents[cid] {
                in_degree[dep_cid] -= 1;
                if in_degree[dep_cid] == 0 {
                    next.push(dep_cid);
                }
            }
        }
        if !acyclic_mods.is_empty() {
            waves.push((acyclic_mods, false));
        }
        current = next;
    }

    waves
}

pub fn check_project(project_dir: &Path) -> Result<(), String> {
    let search_dirs = vec![project_dir.to_path_buf()];

    let mut modules = discover_logical_modules(&search_dirs)?;
    if modules.is_empty() {
        return Err("no .hart modules found to compile".to_string());
    }

    let resolver = ModuleResolver::new();
    let mut module_scopes = resolver.resolve_modules(&modules)?;
    canonicalize_module_aliases(&mut modules, &mut module_scopes);

    let waves = compute_module_waves(&modules);
    let mut module_slots: Vec<Option<LogicalModule>> = modules.into_iter().map(Some).collect();
    let mut global_resolved_definitions: HashMap<String, Type> = HashMap::new();

    for (wave, is_cyclic) in waves {
        if is_cyclic {
            for _ in 0..10 {
                let mut progress = false;
                for &idx in &wave {
                    let module = module_slots[idx].as_mut().unwrap();
                    let scope = &module_scopes[idx];
                    let mut checker = Checker::new(scope);
                    checker.resolved_definitions.clone_from(&global_resolved_definitions);
                    for file in &mut module.source_files {
                        checker.current_file_path = file.file_path.clone();
                        for def in &file.definitions {
                            let full_key = match &module.name {
                                Some(name) => format!("{}::{}", name, def.name),
                                None => def.name.clone(),
                            };
                            if !def.is_polymorphic
                                && def.signature.is_none()
                                && !global_resolved_definitions.contains_key(&full_key)
                            {
                                if let Ok(ty) = checker.resolve_definition(&def.name) {
                                    insert_qualified_global_def(
                                        &mut global_resolved_definitions,
                                        module.name.as_deref(),
                                        &def.name,
                                        ty,
                                    );
                                    progress = true;
                                }
                            }
                        }
                    }
                }
                if !progress {
                    break;
                }
            }
            for idx in wave {
                let mut module = module_slots[idx].take().unwrap();
                let scope = &module_scopes[idx];
                let mut checker = Checker::new(scope);
                checker.resolved_definitions.clone_from(&global_resolved_definitions);
                for file in &mut module.source_files {
                    checker.check_file(file)?;
                }
                for (k, v) in checker.resolved_definitions {
                    global_resolved_definitions.insert(k, v);
                }
                module_slots[idx] = Some(module);
            }
        } else {
            let mut wave_modules: Vec<(usize, LogicalModule)> = wave
                .iter()
                .map(|&idx| (idx, module_slots[idx].take().unwrap()))
                .collect();

            let wave_results: Vec<Result<(usize, LogicalModule, HashMap<String, Type>), String>> =
                std::thread::scope(|s| {
                    let mut handles = Vec::with_capacity(wave_modules.len());
                    for (idx, mut module) in wave_modules.drain(..) {
                        let scope = &module_scopes[idx];
                        let shared_globals = &global_resolved_definitions;
                        handles.push(
                            std::thread::Builder::new()
                                .stack_size(32 * 1024 * 1024)
                                .spawn_scoped(s, move || {
                                    let mut checker = Checker::new(scope);
                                    checker.resolved_definitions.clone_from(shared_globals);
                                    for file in &mut module.source_files {
                                        checker.check_file(file)?;
                                    }
                                    Ok((idx, module, checker.resolved_definitions))
                                })
                                .unwrap(),
                        );
                    }
                    handles.into_iter().map(|h| h.join().unwrap()).collect()
                });

            for res in wave_results {
                let (idx, module, resolved_defs) = res?;
                for (k, v) in resolved_defs {
                    global_resolved_definitions.insert(k, v);
                }
                module_slots[idx] = Some(module);
            }
        }
    }

    Ok(())
}

pub fn compile_project(project_dir: &Path) -> Result<(), String> {
    compile_project_to_with_options(project_dir, Path::new("."), &CompileOptions::default()).map(|_| ())
}

pub fn compile_project_with_options(project_dir: &Path, options: &CompileOptions) -> Result<(), String> {
    compile_project_to_with_options(project_dir, Path::new("."), options).map(|_| ())
}

pub fn compile_project_to(project_dir: &Path, output_dir: &Path) -> Result<PathBuf, String> {
    compile_project_to_with_options(project_dir, output_dir, &CompileOptions::default())
}

pub fn compile_from_build_toml(toml_path: &Path, native_override: bool) -> Result<PathBuf, String> {
    let target_override = if native_override {
        Some(crate::config::BuildTarget::Native)
    } else {
        None
    };
    compile_from_build_toml_with_overrides(toml_path, target_override, None)
}

pub fn compile_from_build_toml_with_overrides(
    toml_path: &Path,
    target_override: Option<crate::config::BuildTarget>,
    profile_override: Option<crate::config::BuildProfile>,
) -> Result<PathBuf, String> {
    let cfg = crate::config::BuildConfig::from_file(toml_path)?;
    let (profile, opt_level) = match profile_override {
        Some(crate::config::BuildProfile::Debug) => {
            (crate::config::BuildProfile::Debug, OptimizationLevel::None)
        }
        Some(crate::config::BuildProfile::Release) => (
            crate::config::BuildProfile::Release,
            OptimizationLevel::Aggressive,
        ),
        None => (cfg.profile, cfg.opt_level),
    };
    let target = if let Some(t) = target_override {
        t
    } else if let Some(p) = profile_override {
        if cfg.target_explicit {
            cfg.target
        } else {
            match p {
                crate::config::BuildProfile::Debug => crate::config::BuildTarget::Native,
                crate::config::BuildProfile::Release => crate::config::BuildTarget::Both,
            }
        }
    } else {
        cfg.target
    };
    let options = CompileOptions {
        target,
        binary_name: cfg.binary_name,
        opt_level,
        profile,
        build_dir: Some(cfg.root_dir.join("build")),
    };
    compile_paths_to_with_options(&cfg.source_dirs, &cfg.output_dir, &options)
}

pub fn compile_project_to_with_options(
    project_dir: &Path,
    output_dir: &Path,
    options: &CompileOptions,
) -> Result<PathBuf, String> {
    let mut opts = options.clone();
    if opts.build_dir.is_none() {
        opts.build_dir = Some(project_dir.join("build"));
    }
    compile_paths_to_with_options(&[project_dir.to_path_buf()], output_dir, &opts)
}

pub fn compile_paths_to_with_options(
    source_paths: &[PathBuf],
    output_dir: &Path,
    options: &CompileOptions,
) -> Result<PathBuf, String> {
    fs::create_dir_all(output_dir).map_err(|e| format!("failed to create output dir: {}", e))?;
    let total_start = Instant::now();

    let step_start = Instant::now();
    let mut modules = discover_logical_modules(source_paths)?;

    if modules.is_empty() {
        return Err("no .hart modules found to compile".to_string());
    }
    println!("  [1/6] Parse & discover modules   ({})", format_duration(step_start.elapsed()));

    let step_start = Instant::now();
    let resolver = ModuleResolver::new();
    let mut module_scopes = resolver.resolve_modules(&modules)?;
    println!("  [2/6] Resolve module scopes      ({})", format_duration(step_start.elapsed()));

    let step_start = Instant::now();
    canonicalize_module_aliases(&mut modules, &mut module_scopes);
    println!("  [3/6] Specialise & monomorphize  ({})", format_duration(step_start.elapsed()));

    let step_start = Instant::now();
    let mut file_to_mod_name: HashMap<String, Option<String>> = HashMap::new();
    let mut file_to_mod_idx: HashMap<String, usize> = HashMap::new();
    for (mod_idx, module) in modules.iter().enumerate() {
        for file in &module.source_files {
            file_to_mod_name.insert(file.file_path.clone(), module.name.clone());
            file_to_mod_idx.insert(file.file_path.clone(), mod_idx);
        }
    }

    let mods_dir = options
        .build_dir
        .clone()
        .unwrap_or_else(|| output_dir.join("build"));
    fs::create_dir_all(&mods_dir)
        .map_err(|e| format!("failed to create build state dir: {}", e))?;

    struct Fnv1a(u64);
    impl Fnv1a {
        fn new() -> Self {
            Self(0xcbf29ce484222325)
        }
        fn write_bytes(&mut self, bytes: &[u8]) {
            for &b in bytes {
                self.0 ^= b as u64;
                self.0 = self.0.wrapping_mul(0x100000001b3);
            }
            self.0 ^= 0xff;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
        fn write_str(&mut self, s: &str) {
            self.write_bytes(s.as_bytes());
        }
        fn finish_hex(self) -> String {
            format!("{:016x}", self.0)
        }
    }

    let sanitize_unit_stem = |name: &str| -> String {
        let s: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
            .collect();
        if s.len() <= 120 {
            s
        } else {
            let mut h = Fnv1a::new();
            h.write_str(name);
            format!("{}_{}", &s[..80], h.finish_hex())
        }
    };

    let collect_referenced_identifiers = |expr: &Expression| -> std::collections::BTreeSet<String> {
        fn walk(e: &Expression, out: &mut std::collections::BTreeSet<String>) {
            match e {
                Expression::Spanned { expression, .. } => walk(expression, out),
                Expression::Identifier(name) => {
                    out.insert(name.clone());
                }
                Expression::Binary { left, right, .. }
                | Expression::Comparison { left, right, .. } => {
                    walk(left, out);
                    walk(right, out);
                }
                Expression::Cast { expression, .. }
                | Expression::Dereference(expression)
                | Expression::Defer(expression)
                | Expression::Discard(expression)
                | Expression::Return(expression)
                | Expression::Yield(expression)
                | Expression::Spread(expression)
                | Expression::Slice(expression) => walk(expression, out),
                Expression::AsTypeOf { expression, target } => {
                    walk(expression, out);
                    walk(target, out);
                }
                Expression::CastCall { expression, .. } => walk(expression, out),
                Expression::Call {
                    target,
                    arguments,
                    overrides,
                    ..
                } => {
                    walk(target, out);
                    for a in arguments {
                        walk(a, out);
                    }
                    for ov in overrides {
                        walk(&ov.value, out);
                    }
                }
                Expression::Index { expression, index } => {
                    walk(expression, out);
                    walk(index, out);
                }
                Expression::Member { expression, .. }
                | Expression::AddressOf { expression, .. } => walk(expression, out),
                Expression::Block(exprs)
                | Expression::Array(exprs)
                | Expression::Tuple(exprs) => {
                    for x in exprs {
                        walk(x, out);
                    }
                }
                Expression::Struct(fields) => {
                    for f in fields {
                        walk(&f.value, out);
                    }
                }
                Expression::Let { value, .. } => walk(value, out),
                Expression::Var { value, .. } => {
                    if let Some(v) = value {
                        walk(v, out);
                    }
                }
                Expression::Assign { target, value } => {
                    walk(target, out);
                    walk(value, out);
                }
                Expression::If { arms } => {
                    for arm in arms {
                        if let crate::syntax::IfCondition::Expression(cond) = &arm.condition {
                            walk(cond, out);
                        }
                        walk(&arm.body, out);
                    }
                }
                Expression::Match { target, arms, .. } => {
                    walk(target, out);
                    for arm in arms {
                        walk(&arm.body, out);
                    }
                }
                Expression::Repeat { count, body, .. } => {
                    walk(count, out);
                    walk(body, out);
                }
                Expression::RepeatWhile { condition, body, .. }
                | Expression::RepeatUntil { condition, body, .. } => {
                    walk(condition, out);
                    walk(body, out);
                }
                Expression::For { iterable, body, .. } => {
                    walk(iterable, out);
                    walk(body, out);
                }
                Expression::Function { body, .. } => walk(body, out),
                Expression::Integer(_)
                | Expression::String(_)
                | Expression::Symbol(_)
                | Expression::Break
                | Expression::Continue
                | Expression::LayoutOf(_)
                | Expression::TypeInfo(_)
                | Expression::Src { .. } => {}
            }
        }
        let mut out = std::collections::BTreeSet::new();
        walk(expr, &mut out);
        out
    };

    let hash_expr_ignoring_spans = |h: &mut Fnv1a, expr: &Expression| {
        fn walk_hash(h: &mut Fnv1a, e: &Expression) {
            match e {
                Expression::Spanned { expression, .. } => walk_hash(h, expression),
                Expression::Integer(v) => h.write_str(&format!("I:{}", v)),
                Expression::String(v) => {
                    h.write_str("S:");
                    h.write_bytes(v);
                }
                Expression::Symbol(s) => h.write_str(&format!("Sym:{}", s)),
                Expression::Identifier(s) => h.write_str(&format!("Id:{}", s)),
                Expression::Array(items) => {
                    h.write_str("Arr[");
                    for x in items {
                        walk_hash(h, x);
                    }
                    h.write_str("]");
                }
                Expression::Tuple(items) => {
                    h.write_str("Tup(");
                    for x in items {
                        walk_hash(h, x);
                    }
                    h.write_str(")");
                }
                Expression::Struct(fields) => {
                    h.write_str("Struct{");
                    for f in fields {
                        h.write_str(f.name.as_deref().unwrap_or("_"));
                        walk_hash(h, &f.value);
                    }
                    h.write_str("}");
                }
                Expression::Spread(x) => {
                    h.write_str("Spread");
                    walk_hash(h, x);
                }
                Expression::Slice(x) => {
                    h.write_str("Slice");
                    walk_hash(h, x);
                }
                Expression::Member { expression, field } => {
                    h.write_str(&format!("Mem:{}:", field));
                    walk_hash(h, expression);
                }
                Expression::Index { expression, index } => {
                    h.write_str("Idx");
                    walk_hash(h, expression);
                    walk_hash(h, index);
                }
                Expression::AddressOf { expression, is_mut } => {
                    h.write_str(&format!("Addr:{}:", is_mut));
                    walk_hash(h, expression);
                }
                Expression::Dereference(x) => {
                    h.write_str("Deref");
                    walk_hash(h, x);
                }
                Expression::Cast { expression, ty, .. } => {
                    h.write_str(&format!("Cast:{:?}", ty));
                    walk_hash(h, expression);
                }
                Expression::CastCall {
                    expression,
                    target,
                    source,
                    is_ufcs,
                } => {
                    h.write_str(&format!("CC:{:?}:{:?}:{}", target, source, is_ufcs));
                    walk_hash(h, expression);
                }
                Expression::Call {
                    target,
                    type_arguments,
                    arguments,
                    overrides,
                } => {
                    h.write_str(&format!("Call:{:?}", type_arguments));
                    walk_hash(h, target);
                    for a in arguments {
                        walk_hash(h, a);
                    }
                    for ov in overrides {
                        h.write_str(&ov.name);
                        walk_hash(h, &ov.value);
                    }
                }
                Expression::Binary {
                    left,
                    operator,
                    right,
                } => {
                    h.write_str(&format!("Bin:{:?}", operator));
                    walk_hash(h, left);
                    walk_hash(h, right);
                }
                Expression::Comparison {
                    left,
                    operator,
                    right,
                } => {
                    h.write_str(&format!("Cmp:{:?}", operator));
                    walk_hash(h, left);
                    walk_hash(h, right);
                }
                Expression::Block(items) => {
                    h.write_str("Blk{");
                    for x in items {
                        walk_hash(h, x);
                    }
                    h.write_str("}");
                }
                Expression::Defer(x) => {
                    h.write_str("Defer");
                    walk_hash(h, x);
                }
                Expression::Discard(x) => {
                    h.write_str("Discard");
                    walk_hash(h, x);
                }
                Expression::Return(x) => {
                    h.write_str("Ret");
                    walk_hash(h, x);
                }
                Expression::Yield(x) => {
                    h.write_str("Yield");
                    walk_hash(h, x);
                }
                Expression::Break => h.write_str("Break"),
                Expression::Continue => h.write_str("Cont"),
                Expression::If { arms } => {
                    h.write_str("If{");
                    for arm in arms {
                        match &arm.condition {
                            crate::syntax::IfCondition::Expression(c) => walk_hash(h, c),
                            crate::syntax::IfCondition::Else => h.write_str("Else"),
                        }
                        walk_hash(h, &arm.body);
                    }
                    h.write_str("}");
                }
                Expression::Match {
                    target,
                    binding_name,
                    arms,
                } => {
                    h.write_str(&format!("Match:{}", binding_name));
                    walk_hash(h, target);
                    for arm in arms {
                        h.write_str(&format!("Arm:{:?}", arm.variant_type));
                        walk_hash(h, &arm.body);
                    }
                    h.write_str("}");
                }
                Expression::Let { name, value } => {
                    h.write_str(&format!("Let:{}", name));
                    walk_hash(h, value);
                }
                Expression::Var { name, ty, value } => {
                    h.write_str(&format!("Var:{}:{:?}", name, ty));
                    if let Some(v) = value {
                        walk_hash(h, v);
                    }
                }
                Expression::Assign { target, value } => {
                    h.write_str("Assign");
                    walk_hash(h, target);
                    walk_hash(h, value);
                }
                Expression::Repeat {
                    count,
                    binder,
                    body,
                } => {
                    h.write_str(&format!("Rep:{:?}", binder));
                    walk_hash(h, count);
                    walk_hash(h, body);
                }
                Expression::RepeatWhile {
                    condition,
                    binder,
                    body,
                } => {
                    h.write_str(&format!("While:{:?}", binder));
                    walk_hash(h, condition);
                    walk_hash(h, body);
                }
                Expression::RepeatUntil {
                    condition,
                    binder,
                    body,
                } => {
                    h.write_str(&format!("Until:{:?}", binder));
                    walk_hash(h, condition);
                    walk_hash(h, body);
                }
                Expression::For {
                    iterable,
                    binder,
                    body,
                } => {
                    h.write_str(&format!("For:{:?}", binder));
                    walk_hash(h, iterable);
                    walk_hash(h, body);
                }
                Expression::AsTypeOf { expression, target } => {
                    h.write_str("AsTypeOf");
                    walk_hash(h, expression);
                    walk_hash(h, target);
                }
                Expression::LayoutOf(ty) => h.write_str(&format!("LayoutOf:{:?}", ty)),
                Expression::TypeInfo(ty) => h.write_str(&format!("TypeInfo:{:?}", ty)),
                Expression::Src { line, file } => h.write_str(&format!("Src:{}:{}", file, line)),
                Expression::Function { signature, body } => {
                    h.write_str(&format!("Fn:{:?}", signature));
                    walk_hash(h, body);
                }
            }
        }
        walk_hash(h, expr);
    };

    let mut module_stems: Vec<String> = Vec::with_capacity(modules.len());
    let mut sema_mod_name_to_idx: HashMap<String, usize> = HashMap::new();
    {
        let mut u_idx = 0usize;
        for (i, m) in modules.iter().enumerate() {
            let stem = crate::header::module_stem(m.name.as_deref(), u_idx);
            if m.name.is_none() {
                u_idx += 1;
            }
            if let Some(name) = &m.name {
                sema_mod_name_to_idx.insert(name.clone(), i);
            }
            module_stems.push(stem);
        }
    }
    let sema_cached_count = std::sync::atomic::AtomicUsize::new(0);
    let sema_total_count = std::sync::atomic::AtomicUsize::new(0);

    let waves = compute_module_waves(&modules);
    let mut module_slots: Vec<Option<LogicalModule>> = modules.into_iter().map(Some).collect();
    let mut compiled_slots: Vec<Option<CompiledModule>> = (0..module_slots.len()).map(|_| None).collect();
    let mut global_resolved_definitions: HashMap<String, Type> = HashMap::new();
    let mut pending_specialized: Vec<(usize, String, Definition)> = Vec::new();
    let mut has_main = false;

    for (wave, is_cyclic) in waves {
        let check_and_canonicalize_with_checker =
            |idx: usize,
             mut module: LogicalModule,
             mut checker: Checker|
             -> Result<
                (
                    usize,
                    HashMap<String, Type>,
                    Vec<(String, Definition)>,
                    CompiledModule,
                    bool,
                ),
                String,
            > {
                let scope = &module_scopes[idx];
                let fns_dir = mods_dir.join(format!("{}.fns", module_stems[idx]));
                let _ = fs::create_dir_all(&fns_dir);

                let mut scope_base_hasher = Fnv1a::new();
                scope_base_hasher.write_str(env!("CARGO_PKG_VERSION"));
                scope_base_hasher.write_str(module.name.as_deref().unwrap_or(""));
                {
                    let mut aliases: Vec<(&String, &TypeAlias)> = scope
                        .type_aliases
                        .iter()
                        .map(|(k, p)| (k, &p.item))
                        .collect();
                    aliases.sort_by(|a, b| a.0.cmp(b.0));
                    for (k, a) in aliases {
                        scope_base_hasher.write_str(&format!("ta:{}:{}:{:?}:{:?}", k, a.is_pub, a.type_parameters, a.target));
                    }
                    let mut home_aliases: Vec<(&String, &TypeAlias)> = scope
                        .home_type_aliases
                        .iter()
                        .map(|(k, p)| (k, &p.item))
                        .collect();
                    home_aliases.sort_by(|a, b| a.0.cmp(b.0));
                    for (k, a) in home_aliases {
                        scope_base_hasher.write_str(&format!("hta:{}:{}:{:?}:{:?}", k, a.is_pub, a.type_parameters, a.target));
                    }
                    let mut exts: Vec<(&String, &ExternalFunction)> = scope
                        .extern_functions
                        .iter()
                        .map(|(k, p)| (k, &p.item))
                        .collect();
                    exts.sort_by(|a, b| a.0.cmp(b.0));
                    for (k, e) in exts {
                        scope_base_hasher.write_str(&format!("ext:{}:{}:{:?}", k, e.link_name, e.signature));
                    }
                }
                let scope_base_fp = scope_base_hasher.finish_hex();

                for file in &mut module.source_files {
                    let mut miss_indices: Vec<(usize, String, String)> = Vec::new();
                    for (def_idx, def) in file.definitions.iter_mut().enumerate() {
                        if def.is_polymorphic || (def.signature.is_none() && def.name != "Main") {
                            continue;
                        }
                        sema_total_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let mut sh = Fnv1a::new();
                        sh.write_str(&scope_base_fp);
                        sh.write_str(&file.file_path);
                        sh.write_str(&format!("def:{}:{}:{:?}:", def.is_pub, def.name, def.signature));
                        hash_expr_ignoring_spans(&mut sh, &def.value);
                        for r in collect_referenced_identifiers(&def.value) {
                            if let Some(prov) = scope.definitions.get(r.as_str()) {
                                sh.write_str(&format!(
                                    "sd:{}:{}:{}:{:?}:{:?}",
                                    r, prov.item.is_pub, prov.item.name, prov.item.signature, prov.item.const_type
                                ));
                                if prov.item.signature.is_none() {
                                    hash_expr_ignoring_spans(&mut sh, &prov.item.value);
                                }
                            }
                            if let Some((mod_part, sym_part)) = r.rsplit_once("::") {
                                if let Some(&t_idx) = sema_mod_name_to_idx.get(mod_part) {
                                    let t_scope = &module_scopes[t_idx];
                                    if let Some(prov) = t_scope.definitions.get(sym_part) {
                                        sh.write_str(&format!(
                                            "qd:{}:{}:{:?}:{:?}",
                                            r, prov.item.is_pub, prov.item.signature, prov.item.const_type
                                        ));
                                        if prov.item.signature.is_none() {
                                            hash_expr_ignoring_spans(&mut sh, &prov.item.value);
                                        }
                                    }
                                    if let Some(prov) = t_scope.extern_functions.get(sym_part) {
                                        sh.write_str(&format!(
                                            "qe:{}:{}:{:?}",
                                            r, prov.item.link_name, prov.item.signature
                                        ));
                                    }
                                }
                            }
                        }
                        let sema_fp = sh.finish_hex();
                        let fn_stem = sanitize_unit_stem(&def.name);
                        let sema_fp_path = fns_dir.join(format!("{}.sema.fp", fn_stem));
                        let sema_json_path = fns_dir.join(format!("{}.sema.json", fn_stem));
                        let mut hit = false;
                        if fs::read_to_string(&sema_fp_path).ok().as_deref() == Some(sema_fp.as_str()) {
                            if let Ok(json_str) = fs::read_to_string(&sema_json_path) {
                                if let Ok((cached_def, cached_ty, cached_specs)) =
                                    serde_json::from_str::<(
                                        Definition,
                                        Option<Type>,
                                        Vec<(String, Definition)>,
                                    )>(&json_str)
                                {
                                    *def = cached_def;
                                    checker.checked_bodies.insert(def.name.clone());
                                    if let Some(ty) = cached_ty {
                                        checker.resolved_definitions.insert(def.name.clone(), ty);
                                    }
                                    for (_, spec_def) in &cached_specs {
                                        if let Some(sig) = &spec_def.signature {
                                            checker.resolved_definitions.entry(spec_def.name.clone()).or_insert_with(|| {
                                                Type::Function {
                                                    captured: sig.captured.clone(),
                                                    parameters: sig.parameters.iter().map(|p| p.ty.clone()).collect(),
                                                    return_type: sig.return_type.clone(),
                                                    is_variadic: sig.is_variadic,
                                                }
                                            });
                                        }
                                    }
                                    checker.specialized_definitions.extend(cached_specs);
                                    sema_cached_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                    hit = true;
                                }
                            }
                        }
                        if !hit {
                            miss_indices.push((def_idx, fn_stem, sema_fp));
                        }
                    }

                    checker.check_file(file)?;
                    for (def_idx, fn_stem, sema_fp) in miss_indices {
                        let def = &file.definitions[def_idx];
                        let resolved_ty = checker.resolved_definitions.get(&def.name).cloned();
                        let spawned_specs = checker
                            .spawned_specs_by_def
                            .get(&def.name)
                            .cloned()
                            .unwrap_or_default();
                        if let Ok(json_str) = serde_json::to_string(&(def, resolved_ty, spawned_specs)) {
                            let sema_json_path = fns_dir.join(format!("{}.sema.json", fn_stem));
                            let sema_fp_path = fns_dir.join(format!("{}.sema.fp", fn_stem));
                            let _ = fs::write(&sema_json_path, json_str);
                            let _ = fs::write(&sema_fp_path, sema_fp);
                        }
                    }
                }

                let mut compiled_definitions: Vec<Definition> = Vec::new();
                let mut compiled_externs: Vec<ExternalFunction> = Vec::new();
                let mut compiled_aliases: HashMap<String, TypeAlias> = HashMap::new();
                let mut seen_extern_names: HashSet<String> = HashSet::new();
                let mut seen_def_names: HashSet<String> = HashSet::new();
                let mut mod_has_main = false;

                let mut scope_alias_keys: Vec<&String> = scope.type_aliases.keys().collect();
                scope_alias_keys.sort();
                for alias_name in scope_alias_keys {
                    let prov = &scope.type_aliases[alias_name];
                    if !prov.item.type_parameters.is_empty() {
                        continue;
                    }
                    let mut resolved_alias = prov.item.clone();
                    if let Ok(target) = canonicalize_type(&prov.item.target, &checker) {
                        resolved_alias.target = target;
                    }
                    compiled_aliases
                        .entry(alias_name.clone())
                        .or_insert(resolved_alias);
                }
                let mut home_alias_keys: Vec<&String> = scope.home_type_aliases.keys().collect();
                home_alias_keys.sort();
                for alias_name in home_alias_keys {
                    let prov = &scope.home_type_aliases[alias_name];
                    let mut resolved_alias = prov.item.clone();
                    if let Ok(target) = canonicalize_type(&prov.item.target, &checker) {
                        resolved_alias.target = target;
                    }
                    compiled_aliases
                        .entry(alias_name.clone())
                        .or_insert(resolved_alias);
                }

                for file in &module.source_files {
                    for alias in &file.type_aliases {
                        let mut resolved_alias = alias.clone();
                        if let Ok(target) = canonicalize_type(&alias.target, &checker) {
                            resolved_alias.target = target;
                        }
                        compiled_aliases
                            .entry(alias.name.clone())
                            .or_insert(resolved_alias);
                    }
                    for def in &file.definitions {
                        if def.is_polymorphic {
                            continue;
                        }
                        let mut def_sig = def.signature.clone();
                        if let Some(sig) = &mut def_sig {
                            if *sig.return_type == Type::Inferred {
                                if let Some(Type::Function { return_type, .. }) =
                                    checker.resolved_definitions.get(&def.name)
                                {
                                    *sig.return_type = *return_type.clone();
                                }
                            }
                        }
                        let resolved_sig = def_sig
                            .as_ref()
                            .map(|s| canonicalize_signature(s, &checker))
                            .transpose()?;
                        let resolved_value = canonicalize_expression(&def.value, &checker)?;

                        if def.name == "Main" {
                            fn first_expr_span(expr: &Expression) -> Option<&crate::syntax::Span> {
                                match expr {
                                    Expression::Spanned { span, .. } => Some(span),
                                    Expression::Function { body, .. } => first_expr_span(body),
                                    Expression::Block(stmts) => {
                                        stmts.iter().find_map(first_expr_span)
                                    }
                                    _ => None,
                                }
                            }
                            let format_main_error = |msg: String| -> String {
                                if let Some(span) = first_expr_span(&def.value) {
                                    format_error(span, &msg)
                                } else {
                                    format!("{}: error: {}", file.file_path, msg)
                                }
                            };
                            if let Some(sig) = &resolved_sig {
                                if sig.parameters.len() > 1 {
                                    return Err(format_main_error(
                                        "entry point 'Main' accepts either no arguments or a single argument typed 'Slice[String]'".to_string(),
                                    ));
                                }
                                if let Some(param) = sig.parameters.first() {
                                    let is_slice_of_string = checker
                                        .is_slice_type(&param.ty)
                                        .unwrap_or(false)
                                        && checker
                                            .slice_element_type(&param.ty)
                                            .and_then(|elem| checker.is_string_type(&elem))
                                            .unwrap_or(false);
                                    if !is_slice_of_string {
                                        return Err(format_main_error(format!(
                                            "entry point 'Main' parameter must be typed 'Slice[String]', found {}",
                                            param.ty
                                        )));
                                    }
                                }
                                let ret = &sig.return_type;
                                if **ret != Type::S32
                                    && !matches!(**ret, Type::Symbol(ref name) if name == "none")
                                {
                                    return Err(format_main_error(format!(
                                        "entry point 'Main' must return 's32' or ':none', found {}",
                                        ret
                                    )));
                                }
                            }
                            mod_has_main = true;
                            if !seen_def_names.insert("Main".to_string()) {
                                continue;
                            }
                            compiled_definitions.push(Definition {
                                name: "Main".to_string(),
                                signature: resolved_sig,
                                const_type: None,
                                value: resolved_value,
                                is_polymorphic: false,
                                type_parameters: Vec::new(),
                                is_pub: def.is_pub,
                            });
                            continue;
                        }

                        if !seen_def_names.insert(def.name.clone()) {
                            continue;
                        }

                        let resolved_const_ty = match def
                            .const_type
                            .as_ref()
                            .map(|t| canonicalize_type(t, &checker))
                            .transpose()?
                        {
                            Some(ty) if ty != Type::Inferred => Some(ty),
                            _ if def.signature.is_none() => checker
                                .resolved_definitions
                                .get(&def.name)
                                .map(|t| canonicalize_type(t, &checker))
                                .transpose()?,
                            other => other,
                        };

                        compiled_definitions.push(Definition {
                            name: def.name.clone(),
                            signature: resolved_sig,
                            const_type: resolved_const_ty,
                            value: resolved_value,
                            is_polymorphic: false,
                            type_parameters: Vec::new(),
                            is_pub: def.is_pub,
                        });
                    }

                    for ext in &file.extern_functions {
                        if !seen_extern_names.insert(ext.name.clone()) {
                            continue;
                        }
                        let resolved_sig = canonicalize_signature(&ext.signature, &checker)
                            .map_err(|error| format_error(&ext.span, &error))?;
                        compiled_externs.push(ExternalFunction {
                            name: ext.name.clone(),
                            link_name: ext.link_name.clone(),
                            signature: resolved_sig,
                            span: ext.span.clone(),
                            is_pub: ext.is_pub,
                        });
                    }
                }

                let mut symbol_origins: HashMap<String, (Option<String>, String)> =
                    HashMap::new();
                for (in_scope_name, prov) in &scope.definitions {
                    let target_mod = file_to_mod_name
                        .get(&prov.originating_file)
                        .cloned()
                        .unwrap_or(None);
                    symbol_origins.insert(
                        in_scope_name.clone(),
                        (target_mod, prov.item.name.clone()),
                    );
                }
                for (in_scope_name, prov) in &scope.extern_functions {
                    let target_mod = file_to_mod_name
                        .get(&prov.originating_file)
                        .cloned()
                        .unwrap_or(None);
                    symbol_origins.insert(
                        in_scope_name.clone(),
                        (target_mod, prov.item.name.clone()),
                    );
                }

                let mut sorted_compiled_aliases: Vec<TypeAlias> =
                    compiled_aliases.into_values().collect();
                sorted_compiled_aliases.sort_by(|a, b| {
                    a.name
                        .cmp(&b.name)
                        .then_with(|| format!("{:?}", a).cmp(&format!("{:?}", b)))
                });

                let compiled = CompiledModule {
                    name: module.name.clone(),
                    extern_functions: compiled_externs,
                    definitions: compiled_definitions,
                    type_aliases: sorted_compiled_aliases,
                    symbol_origins,
                };

                Ok((
                    idx,
                    checker.resolved_definitions,
                    checker.specialized_definitions,
                    compiled,
                    mod_has_main,
                ))
            };

        let check_and_canonicalize =
            |idx: usize,
             module: LogicalModule,
             shared_globals: &HashMap<String, Type>|
             -> Result<
                (
                    usize,
                    HashMap<String, Type>,
                    Vec<(String, Definition)>,
                    CompiledModule,
                    bool,
                ),
                String,
            > {
                let mut checker = Checker::new(&module_scopes[idx]);
                checker.resolved_definitions.clone_from(shared_globals);
                check_and_canonicalize_with_checker(idx, module, checker)
            };

        let wave_modules: Vec<(usize, LogicalModule)> = wave
            .iter()
            .map(|&idx| (idx, module_slots[idx].take().unwrap()))
            .collect();

        if is_cyclic {
            let mut checkers: Vec<Checker> = wave_modules
                .iter()
                .map(|(idx, _)| {
                    let mut c = Checker::new(&module_scopes[*idx]);
                    c.resolved_definitions.clone_from(&global_resolved_definitions);
                    c
                })
                .collect();

            for _ in 0..10 {
                let mut progress = false;
                for (pos, (_idx, module)) in wave_modules.iter().enumerate() {
                    let checker = &mut checkers[pos];
                    for (k, v) in &global_resolved_definitions {
                        checker.resolved_definitions.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                    for file in &module.source_files {
                        checker.current_file_path = file.file_path.clone();
                        for def in &file.definitions {
                            let full_key = match &module.name {
                                Some(name) => format!("{}::{}", name, def.name),
                                None => def.name.clone(),
                            };
                            if !def.is_polymorphic
                                && def.signature.is_none()
                                && !global_resolved_definitions.contains_key(&full_key)
                            {
                                if let Ok(ty) = checker.resolve_definition(&def.name) {
                                    insert_qualified_global_def(
                                        &mut global_resolved_definitions,
                                        module.name.as_deref(),
                                        &def.name,
                                        ty,
                                    );
                                    progress = true;
                                }
                            }
                        }
                    }
                }
                if !progress {
                    break;
                }
            }

            let wave_results: Vec<
                Result<
                    (
                        usize,
                        HashMap<String, Type>,
                        Vec<(String, Definition)>,
                        CompiledModule,
                        bool,
                    ),
                    String,
                >,
            > = std::thread::scope(|s| {
                let mut handles = Vec::with_capacity(wave_modules.len());
                for ((idx, module), mut checker) in wave_modules.into_iter().zip(checkers.into_iter()) {
                    let shared_globals = &global_resolved_definitions;
                    let work = &check_and_canonicalize_with_checker;
                    handles.push(
                        std::thread::Builder::new()
                            .stack_size(32 * 1024 * 1024)
                            .spawn_scoped(s, move || {
                                for (k, v) in shared_globals {
                                    checker
                                        .resolved_definitions
                                        .entry(k.clone())
                                        .or_insert_with(|| v.clone());
                                }
                                work(idx, module, checker)
                            })
                            .unwrap(),
                    );
                }
                handles.into_iter().map(|h| h.join().unwrap()).collect()
            });

            for res in wave_results {
                let (idx, resolved_defs, spec_defs, compiled, mod_has_main) = res?;
                for (k, v) in resolved_defs {
                    global_resolved_definitions.insert(k, v);
                }
                for (orig_file, spec_def) in spec_defs {
                    pending_specialized.push((idx, orig_file, spec_def));
                }
                if mod_has_main {
                    has_main = true;
                }
                compiled_slots[idx] = Some(compiled);
            }
        } else {
            let wave_results: Vec<
                Result<
                    (
                        usize,
                        HashMap<String, Type>,
                        Vec<(String, Definition)>,
                        CompiledModule,
                        bool,
                    ),
                    String,
                >,
            > = std::thread::scope(|s| {
                let mut handles = Vec::with_capacity(wave_modules.len());
                for (idx, module) in wave_modules {
                    let shared_globals = &global_resolved_definitions;
                    let work = &check_and_canonicalize;
                    handles.push(
                        std::thread::Builder::new()
                            .stack_size(32 * 1024 * 1024)
                            .spawn_scoped(s, move || work(idx, module, shared_globals))
                            .unwrap(),
                    );
                }
                handles.into_iter().map(|h| h.join().unwrap()).collect()
            });

            for res in wave_results {
                let (idx, resolved_defs, spec_defs, compiled, mod_has_main) = res?;
                for (k, v) in resolved_defs {
                    global_resolved_definitions.insert(k, v);
                }
                for (orig_file, spec_def) in spec_defs {
                    pending_specialized.push((idx, orig_file, spec_def));
                }
                if mod_has_main {
                    has_main = true;
                }
                compiled_slots[idx] = Some(compiled);
            }
        }
    }

    if !pending_specialized.is_empty() {
        let mut checker_cache: HashMap<usize, Checker> = HashMap::new();
        for (_caller_idx, orig_file, spec_def) in pending_specialized {
            if let Some(&orig_mod_idx) = file_to_mod_idx.get(&orig_file) {
                let checker = checker_cache.entry(orig_mod_idx).or_insert_with(|| {
                    let mut c = Checker::new(&module_scopes[orig_mod_idx]);
                    c.resolved_definitions.clone_from(&global_resolved_definitions);
                    c
                });
                let orig_mod = compiled_slots[orig_mod_idx].as_mut().unwrap();
                if !orig_mod.definitions.iter().any(|d| d.name == spec_def.name) {
                    let resolved_sig = spec_def
                        .signature
                        .as_ref()
                        .map(|s| canonicalize_signature(s, checker))
                        .transpose()?;
                    let resolved_value = canonicalize_expression(&spec_def.value, checker)?;
                    orig_mod.definitions.push(Definition {
                        name: spec_def.name.clone(),
                        signature: resolved_sig,
                        const_type: spec_def.const_type.clone(),
                        value: resolved_value,
                        is_polymorphic: false,
                        type_parameters: Vec::new(),
                        is_pub: spec_def.is_pub,
                    });
                }
                let orig_mod_name = file_to_mod_name.get(&orig_file).cloned().unwrap_or(None);
                for mod_slot in compiled_slots.iter_mut().flatten() {
                    mod_slot
                        .symbol_origins
                        .entry(spec_def.name.clone())
                        .or_insert_with(|| (orig_mod_name.clone(), spec_def.name.clone()));
                }
            }
        }
    }

    let compiled_modules: Vec<CompiledModule> = compiled_slots
        .into_iter()
        .map(|m| m.unwrap())
        .collect();
    println!(
        "  [4/6] Type check                 ({}, {}/{} fns cached)",
        format_duration(step_start.elapsed()),
        sema_cached_count.load(std::sync::atomic::Ordering::Relaxed),
        sema_total_count.load(std::sync::atomic::Ordering::Relaxed)
    );

    let step_start = Instant::now();

    if !has_main {
        return Err("error: missing entry point 'main'".to_string());
    }

    let mut headers = Vec::with_capacity(compiled_modules.len());
    let mut header_texts = Vec::with_capacity(compiled_modules.len());
    let mut unnamed_idx = 0usize;
    for m in &compiled_modules {
        let stem = crate::header::module_stem(m.name.as_deref(), unnamed_idx);
        if m.name.is_none() {
            unnamed_idx += 1;
        }
        let header = crate::header::ModuleHeader::from_compiled_module(m, &stem);
        let header_text = header.format_hart_header();
        let header_path = mods_dir.join(format!("{}.hart-h", stem));
        let needs_header_write = fs::read_to_string(&header_path).ok().as_deref() != Some(&header_text);
        if needs_header_write {
            fs::write(&header_path, &header_text)
                .map_err(|e| format!("failed to write '{}': {}", header_path.display(), e))?;
        }
        header_texts.push(header_text);
        headers.push(header);
    }

    let external_headers = crate::header::build_header_lookup(&headers);

    let (build_x86, build_aarch64) = match options.target {
        crate::config::BuildTarget::Native => {
            (cfg!(target_arch = "x86_64"), cfg!(target_arch = "aarch64"))
        }
        crate::config::BuildTarget::X86_64 => (true, false),
        crate::config::BuildTarget::Aarch64 => (false, true),
        crate::config::BuildTarget::Both => (true, true),
    };

    let mut header_text_by_mod: HashMap<&str, &str> = HashMap::new();
    for (hdr, txt) in headers.iter().zip(header_texts.iter()) {
        if let Some(name) = &hdr.module_name {
            header_text_by_mod.insert(name.as_str(), txt.as_str());
        }
    }

    let has_lld = std::process::Command::new("ld.lld")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    let use_thinlto = options.profile == crate::config::BuildProfile::Release && has_lld;
    let artifact_ext = if use_thinlto { "bc" } else { "o" };

    enum TaskKind {
        ModuleConsts,
        Function(String),
    }

    struct CodegenTask {
        mod_idx: usize,
        kind: TaskKind,
        fp: String,
        fp_path: PathBuf,
        out_x86: PathBuf,
        out_aarch64: PathBuf,
    }

    let mut tasks: Vec<CodegenTask> = Vec::new();
    let mut unit_fps: Vec<String> = Vec::new();

    for (idx, m) in compiled_modules.iter().enumerate() {
        let fns_dir = mods_dir.join(format!("{}.fns", headers[idx].stem));
        fs::create_dir_all(&fns_dir).map_err(|e| {
            format!(
                "failed to create function cache directory '{}': {}",
                fns_dir.display(),
                e
            )
        })?;

        let mut ctx_hasher = Fnv1a::new();
        ctx_hasher.write_str(env!("CARGO_PKG_VERSION"));
        ctx_hasher.write_str(&format!(
            "{:?}|{:?}|{}|{}|{}",
            options.profile, options.opt_level, use_thinlto, build_x86, build_aarch64
        ));
        ctx_hasher.write_str(m.name.as_deref().unwrap_or(""));
        ctx_hasher.write_str(&headers[idx].stem);
        ctx_hasher.write_str(&headers[idx].init_symbol);
        for ef in &m.extern_functions {
            ctx_hasher.write_str(&format!("ef:{}:{}:{}:{:?}", ef.is_pub, ef.name, ef.link_name, ef.signature));
        }

        let mut sorted_aliases: Vec<&TypeAlias> = m.type_aliases.iter().collect();
        sorted_aliases.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| format!("{:?}", a).cmp(&format!("{:?}", b)))
        });
        for a in sorted_aliases {
            ctx_hasher.write_str(&format!(
                "{}:{:?}:{:?}:{}",
                a.name, a.type_parameters, a.target, a.is_pub
            ));
        }

        // Hash imported modules' type aliases (NOT their full function or global lists)
        let mut dep_mods: Vec<&str> = m
            .symbol_origins
            .values()
            .filter_map(|(tm, _)| tm.as_deref())
            .filter(|tm| m.name.as_deref() != Some(*tm))
            .collect();
        dep_mods.sort_unstable();
        dep_mods.dedup();
        for dm in dep_mods {
            if let Some(eh) = external_headers.get(dm) {
                ctx_hasher.write_str(dm);
                let mut eh_aliases: Vec<&TypeAlias> = eh.type_aliases.iter().collect();
                eh_aliases.sort_by(|a, b| {
                    a.name
                        .cmp(&b.name)
                        .then_with(|| format!("{:?}", a).cmp(&format!("{:?}", b)))
                });
                for a in eh_aliases {
                    ctx_hasher.write_str(&format!(
                        "{}:{:?}:{:?}:{}",
                        a.name, a.type_parameters, a.target, a.is_pub
                    ));
                }
            }
        }

        // Collect own constants and own function signatures separately
        let mut own_sigs: HashMap<&str, (bool, &Option<Signature>)> = HashMap::new();
        let mut own_consts: HashMap<&str, &Definition> = HashMap::new();
        let mut all_own_consts: Vec<&Definition> = Vec::new();
        let mut init_refs = std::collections::BTreeSet::new();
        for d in &m.definitions {
            if d.name != "Main" && d.signature.is_none() {
                own_consts.insert(d.name.as_str(), d);
                all_own_consts.push(d);
                for r in collect_referenced_identifiers(&d.value) {
                    init_refs.insert(r);
                }
            } else if d.signature.is_some() {
                own_sigs.insert(d.name.as_str(), (d.is_pub, &d.signature));
            }
        }
        let mod_base_fp = ctx_hasher.finish_hex();

        let hash_referenced_sigs = |h: &mut Fnv1a, refs: &std::collections::BTreeSet<String>| {
            for r in refs {
                if let Some((is_pub, sig)) = own_sigs.get(r.as_str()) {
                    h.write_str(&format!("own:{}:{}:{:?}", r, is_pub, sig));
                }
                if let Some(cd) = own_consts.get(r.as_str()) {
                    h.write_str(&format!("ownconst:{}:{}:{:?}", cd.is_pub, cd.name, cd.const_type));
                    hash_expr_ignoring_spans(h, &cd.value);
                }
                if let Some((target_mod, orig)) = m.symbol_origins.get(r.as_str()) {
                    h.write_str(&format!(
                        "orig:{}:{}:{}",
                        r,
                        target_mod.as_deref().unwrap_or(""),
                        orig
                    ));
                    if let Some(tm) = target_mod.as_deref() {
                        if let Some(eh) = external_headers.get(tm) {
                            if let Some(hf) = eh.functions.iter().find(|f| f.name == *orig) {
                                h.write_str(&format!(
                                    "extfn:{}:{}:{}:{:?}",
                                    tm, hf.name, hf.link_name, hf.signature
                                ));
                            }
                            if let Some(hg) = eh.globals.iter().find(|g| g.name == *orig) {
                                h.write_str(&format!(
                                    "extg:{}:{}:{}:{:?}",
                                    tm, hg.name, hg.link_name, hg.ty
                                ));
                            }
                        }
                    }
                }
                if let Some((mod_part, sym_part)) = r.rsplit_once("::") {
                    if let Some(eh) = external_headers.get(mod_part) {
                        if let Some(hf) = eh.functions.iter().find(|f| f.name == sym_part) {
                            h.write_str(&format!(
                                "qual:{}:{}:{}:{:?}",
                                mod_part, hf.name, hf.link_name, hf.signature
                            ));
                        }
                        if let Some(hg) = eh.globals.iter().find(|g| g.name == sym_part) {
                            h.write_str(&format!(
                                "qualg:{}:{}:{}:{:?}",
                                mod_part, hg.name, hg.link_name, hg.ty
                            ));
                        }
                    }
                }
            }
        };

        let mut expected_files: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();

        // 1. ModuleConsts unit (only if this module actually defines constants)
        if !all_own_consts.is_empty() {
            let mut h = Fnv1a::new();
            h.write_str(&mod_base_fp);
            for cd in &all_own_consts {
                h.write_str(&format!("const:{}:{}:{:?}", cd.is_pub, cd.name, cd.const_type));
                hash_expr_ignoring_spans(&mut h, &cd.value);
            }
            hash_referenced_sigs(&mut h, &init_refs);
            h.write_str("__consts");
            let fp = h.finish_hex();
            let fp_path = fns_dir.join("__consts.fp");
            let out_x86 = fns_dir.join(format!("__consts.x86_64.{}", artifact_ext));
            let out_aarch64 = fns_dir.join(format!("__consts.aarch64.{}", artifact_ext));
            expected_files.insert(fp_path.clone());
            if build_x86 {
                expected_files.insert(out_x86.clone());
            }
            if build_aarch64 {
                expected_files.insert(out_aarch64.clone());
            }
            unit_fps.push(fp.clone());
            tasks.push(CodegenTask {
                mod_idx: idx,
                kind: TaskKind::ModuleConsts,
                fp,
                fp_path,
                out_x86,
                out_aarch64,
            });
        }

        // 2. Per-function units
        for d in &m.definitions {
            if d.signature.is_none() && d.name != "Main" {
                continue;
            }
            let mut h = Fnv1a::new();
            h.write_str(&mod_base_fp);
            let fn_refs = collect_referenced_identifiers(&d.value);
            hash_referenced_sigs(&mut h, &fn_refs);
            h.write_str("fn:");
            h.write_str(&format!("{}:{}:{:?}:", d.is_pub, d.name, d.signature));
            hash_expr_ignoring_spans(&mut h, &d.value);
            let fp = h.finish_hex();
            let stem = sanitize_unit_stem(&d.name);
            let fp_path = fns_dir.join(format!("{}.fp", stem));
            let out_x86 = fns_dir.join(format!("{}.x86_64.{}", stem, artifact_ext));
            let out_aarch64 = fns_dir.join(format!("{}.aarch64.{}", stem, artifact_ext));
            expected_files.insert(fp_path.clone());
            if build_x86 {
                expected_files.insert(out_x86.clone());
            }
            if build_aarch64 {
                expected_files.insert(out_aarch64.clone());
            }
            unit_fps.push(fp.clone());
            tasks.push(CodegenTask {
                mod_idx: idx,
                kind: TaskKind::Function(d.name.clone()),
                fp,
                fp_path,
                out_x86,
                out_aarch64,
            });
        }

        if let Ok(entries) = fs::read_dir(&fns_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                let is_sema = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map_or(false, |n| n.ends_with(".sema.fp") || n.ends_with(".sema.json"));
                if !is_sema && !expected_files.contains(&p) {
                    let _ = fs::remove_file(p);
                }
            }
        }
    }

    let mut stale_indices = Vec::new();
    for (task_idx, t) in tasks.iter().enumerate() {
        let is_cached = fs::read_to_string(&t.fp_path).ok().as_deref() == Some(t.fp.as_str())
            && (!build_x86 || t.out_x86.is_file())
            && (!build_aarch64 || t.out_aarch64.is_file());
        if !is_cached {
            stale_indices.push(task_idx);
        }
    }

    let cached_count = tasks.len() - stale_indices.len();

    let emit_debug_info = options.profile == crate::config::BuildProfile::Debug;

    let main_span = compiled_modules
        .iter()
        .flat_map(|m| m.definitions.iter())
        .find(|definition| definition.name == "Main")
        .and_then(|definition| match &definition.value {
            Expression::Spanned { span, .. } => Some(span),
            _ => None,
        });

    if !stale_indices.is_empty() {
        Target::initialize_all(&InitializationConfig::default());

        let next_pos = std::sync::atomic::AtomicUsize::new(0);
        let num_workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(stale_indices.len());

        let first_err: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

        std::thread::scope(|scope| {
            for _ in 0..num_workers {
                std::thread::Builder::new()
                    .stack_size(32 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                let x86_tm = if build_x86 {
                    let x86_triple = TargetTriple::create(X86_64_TARGET_TRIPLE);
                    let x86_target = match Target::from_triple(&x86_triple) {
                        Ok(t) => t,
                        Err(e) => {
                            let mut guard = first_err.lock().unwrap();
                            if guard.is_none() {
                                *guard = Some(format!(
                                    "failed to initialize target '{}': {}",
                                    X86_64_TARGET_TRIPLE, e
                                ));
                            }
                            return;
                        }
                    };
                    match x86_target.create_target_machine(
                        &x86_triple,
                        "generic",
                        "",
                        options.opt_level,
                        RelocMode::Static,
                        CodeModel::Default,
                    ) {
                        Some(tm) => Some(tm),
                        None => {
                            let mut guard = first_err.lock().unwrap();
                            if guard.is_none() {
                                *guard = Some(format!(
                                    "failed to create target machine for '{}'",
                                    X86_64_TARGET_TRIPLE
                                ));
                            }
                            return;
                        }
                    }
                } else {
                    None
                };

                let aarch64_tm = if build_aarch64 {
                    let aarch64_triple = TargetTriple::create(AARCH64_TARGET_TRIPLE);
                    let aarch64_target = match Target::from_triple(&aarch64_triple) {
                        Ok(t) => t,
                        Err(e) => {
                            let mut guard = first_err.lock().unwrap();
                            if guard.is_none() {
                                *guard = Some(format!(
                                    "failed to initialize target '{}': {}",
                                    AARCH64_TARGET_TRIPLE, e
                                ));
                            }
                            return;
                        }
                    };
                    match aarch64_target.create_target_machine(
                        &aarch64_triple,
                        "generic",
                        "",
                        options.opt_level,
                        RelocMode::Static,
                        CodeModel::Default,
                    ) {
                        Some(tm) => Some(tm),
                        None => {
                            let mut guard = first_err.lock().unwrap();
                            if guard.is_none() {
                                *guard = Some(format!(
                                    "failed to create target machine for '{}'",
                                    AARCH64_TARGET_TRIPLE
                                ));
                            }
                            return;
                        }
                    }
                } else {
                    None
                };

                loop {
                    if first_err.lock().unwrap().is_some() {
                        break;
                    }
                    let pos = next_pos.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if pos >= stale_indices.len() {
                        break;
                    }
                    let task_idx = stale_indices[pos];
                    let task = &tasks[task_idx];
                    let m = &compiled_modules[task.mod_idx];
                    let hdr = &headers[task.mod_idx];
                    let unit = match &task.kind {
                        TaskKind::ModuleConsts => crate::codegen::CodegenUnit::ModuleConsts,
                        TaskKind::Function(name) => crate::codegen::CodegenUnit::Function(name.as_str()),
                    };

                    let res: Result<(), String> = (|| {
                        if let Some(x86_tm) = &x86_tm {
                            let context_x86 = Context::create();
                            let codegen_x86 = Codegen::with_debug_info(
                                &context_x86,
                                &format!("{}_x86", hdr.stem),
                                x86_tm,
                                emit_debug_info,
                            );
                            let mod_x86 = codegen_x86.generate_single_module_unit(
                                m,
                                hdr,
                                &external_headers,
                                unit,
                            )?;
                            if options.profile == crate::config::BuildProfile::Release {
                                if let Err(err) = mod_x86.verify() {
                                    let message = format!(
                                        "LLVM verification failed (x86_64) in module '{}': {}",
                                        hdr.stem, err
                                    );
                                    return Err(main_span.map_or(message.clone(), |span| format_error(span, &message)));
                                }
                            }
                            if use_thinlto {
                                if !mod_x86.write_bitcode_to_path(&task.out_x86) {
                                    return Err(format!(
                                        "failed to write x86_64 bitcode for '{}'",
                                        hdr.stem
                                    ));
                                }
                            } else {
                                x86_tm
                                    .write_to_file(&mod_x86, FileType::Object, &task.out_x86)
                                    .map_err(|err| {
                                        format!("failed to write x86_64 object file for '{}': {}", hdr.stem, err)
                                    })?;
                            }
                        }

                        if let Some(aarch64_tm) = &aarch64_tm {
                            let context_aarch64 = Context::create();
                            let codegen_aarch64 = Codegen::with_debug_info(
                                &context_aarch64,
                                &format!("{}_aarch64", hdr.stem),
                                aarch64_tm,
                                emit_debug_info,
                            );
                            let unit_aarch64 = match &task.kind {
                                TaskKind::ModuleConsts => crate::codegen::CodegenUnit::ModuleConsts,
                                TaskKind::Function(name) => crate::codegen::CodegenUnit::Function(name.as_str()),
                            };
                            let mod_aarch64 = codegen_aarch64.generate_single_module_unit(
                                m,
                                hdr,
                                &external_headers,
                                unit_aarch64,
                            )?;
                            if options.profile == crate::config::BuildProfile::Release {
                                if let Err(err) = mod_aarch64.verify() {
                                    let message = format!(
                                        "LLVM verification failed (aarch64) in module '{}': {}",
                                        hdr.stem, err
                                    );
                                    return Err(main_span.map_or(message.clone(), |span| format_error(span, &message)));
                                }
                            }
                            if use_thinlto {
                                if !mod_aarch64.write_bitcode_to_path(&task.out_aarch64) {
                                    return Err(format!(
                                        "failed to write aarch64 bitcode for '{}'",
                                        hdr.stem
                                    ));
                                }
                            } else {
                                aarch64_tm
                                    .write_to_file(&mod_aarch64, FileType::Object, &task.out_aarch64)
                                    .map_err(|err| {
                                        format!("failed to write aarch64 object file for '{}': {}", hdr.stem, err)
                                    })?;
                            }
                        }

                        fs::write(&task.fp_path, &task.fp)
                            .map_err(|e| format!("failed to write '{}': {}", task.fp_path.display(), e))?;

                        Ok(())
                    })();

                    if let Err(err) = res {
                        let mut guard = first_err.lock().unwrap();
                        if guard.is_none() {
                            *guard = Some(err);
                        }
                        break;
                    }
                }
            })
            .unwrap();
        }
    });

        if let Some(err) = first_err.into_inner().unwrap() {
            return Err(err);
        }
    }

    println!(
        "  [5/6] Code generation            ({}, {}/{} fns cached)",
        format_duration(step_start.elapsed()),
        cached_count,
        tasks.len()
    );

    let step_start = Instant::now();
    let bin_path = output_dir.join(&options.binary_name);
    let (precomp_x86, precomp_aarch64) = collect_precomp_objects(source_paths, &mods_dir)?;
    let mut link_hasher = Fnv1a::new();
    link_hasher.write_str(&format!(
        "{:?}|{:?}|{}|{}|{}",
        options.profile, options.target, options.binary_name, build_x86, build_aarch64
    ));
    for fp in &unit_fps {
        link_hasher.write_str(fp);
    }
    for p in precomp_x86.iter().chain(precomp_aarch64.iter()) {
        link_hasher.write_str(&p.to_string_lossy());
        if let Ok(bytes) = fs::read(p) {
            link_hasher.write_bytes(&bytes);
        }
    }
    let obj_paths_x86: Vec<PathBuf> = tasks.iter().map(|t| t.out_x86.clone()).collect();
    let obj_paths_aarch64: Vec<PathBuf> = tasks.iter().map(|t| t.out_aarch64.clone()).collect();
    let link_fp = link_hasher.finish_hex();
    let link_fp_path = mods_dir.join(".link.fp");

    if stale_indices.is_empty()
        && bin_path.is_file()
        && fs::read_to_string(&link_fp_path).ok().as_deref() == Some(link_fp.as_str())
    {
        println!(
            "  [6/6] Linking                    ({}, cached)",
            format_duration(step_start.elapsed())
        );
        println!("Finished build in {}", format_duration(total_start.elapsed()));
        return Ok(bin_path);
    }

    let cosmo_dir = get_cosmocc_dir()?;
    let cosmo_bin = cosmo_dir.join("bin");

    let x86_cc = cosmo_bin.join("x86_64-unknown-cosmo-cc");
    let aarch64_cc = cosmo_bin.join("aarch64-unknown-cosmo-cc");
    let apelink = cosmo_bin.join("apelink");
    let ape_x86 = cosmo_bin.join("ape-x86_64.elf");
    let ape_aarch64 = cosmo_bin.join("ape-aarch64.elf");
    let ape_m1 = cosmo_bin.join("ape-m1.c");

    let elf_path_x86 = output_dir.join(format!("{}.x86_64.elf", options.binary_name));
    let elf_path_aarch64 = output_dir.join(format!("{}.aarch64.elf", options.binary_name));
    let tmp_dir = env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string());

    let cc_opt_flag = match options.profile {
        crate::config::BuildProfile::Debug => "-O0",
        crate::config::BuildProfile::Release => "-O3",
    };

    let lto_obj_x86 = mods_dir.join("lto_merged.x86_64.o");
    let lto_obj_aarch64 = mods_dir.join("lto_merged.aarch64.o");

    let run_arch_link = |cc_path: &Path,
                         cc_name: &str,
                         lld_emulation: &str,
                         inputs: &[PathBuf],
                         precomp_inputs: &[PathBuf],
                         lto_out: &Path,
                         out_bin: &Path|
     -> Result<(), String> {
        let mut cc_inputs: Vec<PathBuf> = inputs.to_vec();
        if use_thinlto {
            let mut lld_args: Vec<&str> = vec!["-r", "--lto-O3", "-m", lld_emulation];
            for p in inputs {
                lld_args.push(p.to_str().unwrap());
            }
            lld_args.extend(["-o", lto_out.to_str().unwrap()]);
            let lld_status = run_tool_command(Path::new("ld.lld"), &lld_args, &tmp_dir).map_err(|error| {
                let message = format!("failed to execute ld.lld: {}", error);
                main_span.map_or(message.clone(), |span| format_error(span, &message))
            })?;
            if !lld_status.success() {
                let message = format!("ld.lld LTO failed with status {}", lld_status);
                return Err(main_span.map_or(message.clone(), |span| format_error(span, &message)));
            }
            cc_inputs = vec![lto_out.to_path_buf()];
        }
        cc_inputs.extend_from_slice(precomp_inputs);

        let mut args: Vec<&str> = vec!["-static", cc_opt_flag, "-Wl,--gc-sections"];
        if options.profile == crate::config::BuildProfile::Release {
            if build_x86 && build_aarch64 {
                args.push("-Wl,-S");
            } else {
                args.push("-s");
            }
        } else {
            args.push("-g");
        }
        for p in &cc_inputs {
            args.push(p.to_str().unwrap());
        }
        args.extend(["-o", out_bin.to_str().unwrap()]);
        let status = run_tool_command(cc_path, &args, &tmp_dir).map_err(|error| {
            let message = format!("failed to execute {}: {}", cc_name, error);
            main_span.map_or(message.clone(), |span| format_error(span, &message))
        })?;
        if !status.success() {
            let message = format!("{} failed with status {}", cc_name, status);
            return Err(main_span.map_or(message.clone(), |span| format_error(span, &message)));
        }
        Ok(())
    };

    if build_x86 && build_aarch64 {
        let link_res: Result<(), String> = std::thread::scope(|s| {
            let x86_handle = s.spawn(|| {
                run_arch_link(
                    &x86_cc,
                    "x86_64-unknown-cosmo-cc",
                    "elf_x86_64",
                    &obj_paths_x86,
                    &precomp_x86,
                    &lto_obj_x86,
                    &elf_path_x86,
                )
            });

            let aarch64_handle = s.spawn(|| {
                run_arch_link(
                    &aarch64_cc,
                    "aarch64-unknown-cosmo-cc",
                    "aarch64linux",
                    &obj_paths_aarch64,
                    &precomp_aarch64,
                    &lto_obj_aarch64,
                    &elf_path_aarch64,
                )
            });

            x86_handle.join().unwrap()?;
            aarch64_handle.join().unwrap()?;
            Ok(())
        });
        link_res?;

        let mut apelink_args: Vec<&str> = Vec::new();
        let ape_x86_str = ape_x86.to_str().unwrap();
        let ape_aarch64_str = ape_aarch64.to_str().unwrap();
        let ape_m1_str = ape_m1.to_str().unwrap();

        if ape_x86.exists() {
            apelink_args.extend(["-l", ape_x86_str]);
        }
        if ape_aarch64.exists() {
            apelink_args.extend(["-l", ape_aarch64_str]);
        }
        if ape_m1.exists() {
            apelink_args.extend(["-M", ape_m1_str]);
        }

        let elf_x86_str = elf_path_x86.to_str().unwrap();
        let elf_aarch64_str = elf_path_aarch64.to_str().unwrap();
        let bin_str = bin_path.to_str().unwrap();
        apelink_args.extend(["-o", bin_str, elf_x86_str, elf_aarch64_str]);

        let status_apelink = run_tool_command(&apelink, &apelink_args, &tmp_dir)
            .map_err(|error| {
                let message = format!("failed to execute apelink: {}", error);
                main_span.map_or(message.clone(), |span| format_error(span, &message))
            })?;

        if !status_apelink.success() {
            let message = format!("apelink failed with status {}", status_apelink);
            return Err(main_span.map_or(message.clone(), |span| format_error(span, &message)));
        }

        let _ = fs::remove_file(&elf_path_x86);
        let _ = fs::remove_file(&elf_path_aarch64);
    } else if build_x86 {
        run_arch_link(
            &x86_cc,
            "x86_64-unknown-cosmo-cc",
            "elf_x86_64",
            &obj_paths_x86,
            &precomp_x86,
            &lto_obj_x86,
            &bin_path,
        )?;
    } else if build_aarch64 {
        run_arch_link(
            &aarch64_cc,
            "aarch64-unknown-cosmo-cc",
            "aarch64linux",
            &obj_paths_aarch64,
            &precomp_aarch64,
            &lto_obj_aarch64,
            &bin_path,
        )?;
    }

    let _ = fs::write(&link_fp_path, &link_fp);
    println!("  [6/6] Linking                    ({})", format_duration(step_start.elapsed()));

    println!("Finished build in {}", format_duration(total_start.elapsed()));
    Ok(bin_path)
}
