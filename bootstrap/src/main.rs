use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use hart::config::resolve_build_toml;
use hart::driver::compile_from_build_toml_with_overrides;
use hart::fmt::format_hart_source;
use hart::lsp::run_lsp_server;

fn collect_hart_files(path: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if path.is_file() {
        if path.extension().and_then(|e| e.to_str()) == Some("hart") {
            out.push(path.to_path_buf());
        }
        return Ok(());
    }
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let p = entry.path();
            if p.is_dir() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name == "build" || name == "target" || name.starts_with('.') {
                    continue;
                }
                collect_hart_files(&p, out)?;
            } else if p.extension().and_then(|e| e.to_str()) == Some("hart") {
                out.push(p);
            }
        }
    }
    Ok(())
}

fn main() {
    let mut args = env::args().skip(1);
    let subcommand = match args.next() {
        Some(cmd) => cmd,
        None => {
            eprintln!("usage: hart <build|fmt|lsp> [args]");
            std::process::exit(1);
        }
    };

    match subcommand.as_str() {
        "build" => {
            let mut target_path: Option<PathBuf> = None;
            for arg in args {
                if arg.starts_with('-') || target_path.is_some() {
                    eprintln!("error: unexpected argument '{}' (all build options belong in build.toml)", arg);
                    eprintln!("usage: hart build [project-dir|build.toml]");
                    std::process::exit(1);
                }
                target_path = Some(PathBuf::from(arg));
            }

            let toml_path = match resolve_build_toml(target_path.as_deref()) {
                Ok(path) => path,
                Err(error) => {
                    eprintln!("{}", error);
                    std::process::exit(1);
                }
            };

            if let Err(error) = compile_from_build_toml_with_overrides(&toml_path, None, None) {
                eprintln!("{}", error);
                std::process::exit(1);
            }
        }
        "fmt" => {
            let mut check_only = false;
            let mut targets: Vec<PathBuf> = Vec::new();
            for arg in args {
                if arg == "--check" {
                    check_only = true;
                } else if arg.starts_with('-') {
                    eprintln!("error: unknown flag '{}'", arg);
                    eprintln!("usage: hart fmt [--check] [files_or_dirs...]");
                    std::process::exit(1);
                } else {
                    targets.push(PathBuf::from(arg));
                }
            }
            if targets.is_empty() {
                targets.push(PathBuf::from("."));
            }

            let mut files = Vec::new();
            for t in &targets {
                if let Err(e) = collect_hart_files(t, &mut files) {
                    eprintln!("error reading '{}': {}", t.display(), e);
                    std::process::exit(1);
                }
            }
            files.sort();
            files.dedup();

            let mut unformatted = 0usize;
            for file in &files {
                let original = match fs::read_to_string(file) {
                    Ok(s) => s,
                    Err(e) => {
                        eprintln!("error reading '{}': {}", file.display(), e);
                        std::process::exit(1);
                    }
                };
                let formatted = format_hart_source(&original);
                if formatted != original {
                    if check_only {
                        eprintln!("unformatted: {}", file.display());
                        unformatted += 1;
                    } else if let Err(e) = fs::write(file, &formatted) {
                        eprintln!("error writing '{}': {}", file.display(), e);
                        std::process::exit(1);
                    } else {
                        println!("formatted {}", file.display());
                    }
                }
            }
            if check_only && unformatted > 0 {
                std::process::exit(1);
            }
        }
        "lsp" => {
            if let Err(error) = run_lsp_server() {
                eprintln!("lsp error: {}", error);
                std::process::exit(1);
            }
        }
        unknown => {
            eprintln!("error: unknown subcommand '{}'. Expected 'build', 'fmt', or 'lsp'", unknown);
            std::process::exit(1);
        }
    }
}
