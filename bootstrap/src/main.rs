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

    let target_path = match args.next() {
        Some(arg) => {
            if arg.starts_with('-') {
                eprintln!("error: unexpected argument '{}'", arg);
                eprintln!("usage: hart build <config.toml>");
                std::process::exit(1);
            }
            PathBuf::from(arg)
        }
        None => {
            eprintln!("usage: hart build <config.toml>");
            std::process::exit(1);
        }
    };
    if let Some(extra) = args.next() {
        eprintln!("error: unexpected argument '{}'", extra);
        eprintln!("usage: hart build <config.toml>");
        std::process::exit(1);
    }

    let toml_path = match resolve_build_toml(Some(&target_path)) {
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
