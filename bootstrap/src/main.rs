use std::env;
use std::path::PathBuf;

use hart::config::resolve_build_toml;
use hart::driver::compile_from_build_toml_with_overrides;

fn main() {
    let mut args = env::args().skip(1);
    let subcommand = match args.next() {
        Some(cmd) => cmd,
        None => {
            eprintln!("usage: hart build [project-dir|build.toml]");
            std::process::exit(1);
        }
    };

    if subcommand != "build" {
        eprintln!(
            "error: bootstrap compiler only supports 'build', got '{}'",
            subcommand
        );
        std::process::exit(1);
    }

    let mut target_path: Option<PathBuf> = None;
    for arg in args {
        if arg.starts_with('-') || target_path.is_some() {
            eprintln!(
                "error: unexpected argument '{}' (all build options belong in build.toml)",
                arg
            );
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
