use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn collect_files_with_ext(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    println!("cargo:rerun-if-changed={}", dir.display());
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_files_with_ext(&path, ext, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some(ext) {
            println!("cargo:rerun-if-changed={}", path.display());
            out.push(path);
        }
    }
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = manifest_dir.parent().unwrap();
    let std_dir = repo_root.join("std");
    let mut files = Vec::new();
    collect_files_with_ext(&std_dir, "hart", &mut files);

    let mut precomp_files = Vec::new();
    for rel_precomp in ["std/precomp", "std/core/precomp"] {
        let p = repo_root.join(rel_precomp);
        collect_files_with_ext(&p, "o", &mut precomp_files);
        collect_files_with_ext(&p, "a", &mut precomp_files);
    }
    precomp_files.sort();

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let dest = out_dir.join("embedded_std.rs");

    let mut code = String::from("const EMBEDDED_STD_FILES: &[(&str, &str)] = &[\n");
    for abs_path in files {
        let rel = abs_path
            .strip_prefix(repo_root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let abs = abs_path.to_string_lossy();
        code.push_str(&format!("    ({:?}, include_str!({:?})),\n", rel, abs));
    }
    code.push_str("];\n\nconst EMBEDDED_PRECOMP_FILES: &[(&str, &[u8])] = &[\n");
    for abs_path in precomp_files {
        let rel = abs_path
            .strip_prefix(repo_root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let abs = abs_path.to_string_lossy();
        code.push_str(&format!("    ({:?}, include_bytes!({:?})),\n", rel, abs));
    }
    code.push_str("];\n");

    fs::write(dest, code).unwrap();
}

