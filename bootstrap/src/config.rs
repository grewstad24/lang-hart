use std::fs;
use std::path::{Path, PathBuf};

use inkwell::OptimizationLevel;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BuildProfile {
    #[default]
    Debug,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BuildTarget {
    #[default]
    Native,
    X86_64,
    Aarch64,
    Both,
}

impl BuildTarget {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "native" | "dynamic" => Ok(BuildTarget::Native),
            "x86_64" | "x64" | "amd64" => Ok(BuildTarget::X86_64),
            "aarch64" | "arm64" => Ok(BuildTarget::Aarch64),
            "both" | "all" => Ok(BuildTarget::Both),
            other => Err(format!(
                "unknown target '{}' (expected 'native', 'x86_64', 'aarch64', or 'both')",
                other
            )),
        }
    }
}

#[derive(Debug, Clone)]
pub struct BuildConfig {
    pub root_dir: PathBuf,
    pub output_dir: PathBuf,
    pub binary_name: String,
    pub profile: BuildProfile,
    pub target: BuildTarget,
    pub target_explicit: bool,
    pub native: bool,
    pub opt_level: OptimizationLevel,
    pub source_dirs: Vec<PathBuf>,
}

impl BuildConfig {
    pub fn from_file(toml_path: &Path) -> Result<Self, String> {
        let content = fs::read_to_string(toml_path)
            .map_err(|e| format!("failed to read '{}': {}", toml_path.display(), e))?;
        let root_dir = toml_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();

        let mut output_dir = root_dir.clone();
        let mut binary_name = "main".to_string();
        let mut profile = BuildProfile::Debug;
        let mut native: Option<bool> = None;
        let mut target: Option<BuildTarget> = None;
        let mut opt_level: Option<OptimizationLevel> = None;
        let mut source_dirs: Option<Vec<PathBuf>> = None;

        let lines: Vec<&str> = content.lines().collect();
        let mut i = 0usize;

        while i < lines.len() {
            let line_num = i + 1;
            let trimmed = strip_toml_comment(lines[i]).trim();
            i += 1;

            if trimmed.is_empty() {
                continue;
            }

            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                return Err(format!(
                    "{}:{}: error: section headers are not allowed in flat build.toml",
                    toml_path.display(),
                    line_num
                ));
            }

            let eq_pos = trimmed.find('=').ok_or_else(|| {
                format!(
                    "{}:{}: error: expected 'key = value'",
                    toml_path.display(),
                    line_num
                )
            })?;
            let key = trimmed[..eq_pos].trim();
            let mut val_str = trimmed[eq_pos + 1..].trim().to_string();

            // Support multi-line arrays `[` ... `]`
            if val_str.starts_with('[') && !val_str.ends_with(']') {
                while i < lines.len() {
                    let next = strip_toml_comment(lines[i]).trim();
                    i += 1;
                    val_str.push(' ');
                    val_str.push_str(next);
                    if next.ends_with(']') {
                        break;
                    }
                }
            }

            match key {
                "output" | "output_dir" => {
                    let rel = parse_toml_string(&val_str, toml_path, line_num)?;
                    output_dir = root_dir.join(rel);
                }
                "binary" => {
                    binary_name = parse_toml_string(&val_str, toml_path, line_num)?;
                }
                "profile" => {
                    let p = parse_toml_string(&val_str, toml_path, line_num)?;
                    profile = match p.as_str() {
                        "debug" => BuildProfile::Debug,
                        "release" => BuildProfile::Release,
                        other => {
                            return Err(format!(
                                "{}:{}: error: unknown profile '{}' (expected 'debug' or 'release')",
                                toml_path.display(),
                                line_num,
                                other
                            ));
                        }
                    };
                }
                "native" => {
                    native = Some(parse_toml_bool(&val_str, toml_path, line_num)?);
                }
                "target" | "targets" => {
                    let t = parse_toml_string(&val_str, toml_path, line_num)?;
                    target = Some(BuildTarget::parse(&t).map_err(|e| {
                        format!("{}:{}: error: {}", toml_path.display(), line_num, e)
                    })?);
                }
                "opt_level" => {
                    let lvl = parse_toml_string(&val_str, toml_path, line_num)?;
                    opt_level = Some(match lvl.as_str() {
                        "none" | "0" => OptimizationLevel::None,
                        "less" | "1" => OptimizationLevel::Less,
                        "default" | "2" => OptimizationLevel::Default,
                        "aggressive" | "3" => OptimizationLevel::Aggressive,
                        other => {
                            return Err(format!(
                                "{}:{}: error: unknown opt_level '{}' (expected 'none', 'less', 'default', or 'aggressive')",
                                toml_path.display(),
                                line_num,
                                other
                            ));
                        }
                    });
                }
                "sources" | "paths" | "dirs" => {
                    let items = parse_toml_string_array(&val_str, toml_path, line_num)?;
                    source_dirs = Some(items.into_iter().map(|p| root_dir.join(p)).collect());
                }
                other => {
                    return Err(format!(
                        "{}:{}: error: unknown build.toml key '{}'",
                        toml_path.display(),
                        line_num,
                        other
                    ));
                }
            }
        }

        let resolved_sources = source_dirs.unwrap_or_else(|| vec![root_dir.clone()]);
        let target_explicit = target.is_some() || native.is_some();
        let resolved_target = if let Some(t) = target {
            t
        } else if let Some(is_native) = native {
            if is_native {
                BuildTarget::Native
            } else {
                BuildTarget::Both
            }
        } else {
            match profile {
                BuildProfile::Debug => BuildTarget::Native,
                BuildProfile::Release => BuildTarget::Both,
            }
        };
        let resolved_native = matches!(resolved_target, BuildTarget::Native);
        let resolved_opt = opt_level.unwrap_or(match profile {
            BuildProfile::Debug => OptimizationLevel::None,
            BuildProfile::Release => OptimizationLevel::Aggressive,
        });

        Ok(Self {
            root_dir,
            output_dir,
            binary_name,
            profile,
            target: resolved_target,
            target_explicit,
            native: resolved_native,
            opt_level: resolved_opt,
            source_dirs: resolved_sources,
        })
    }
}

pub fn resolve_build_toml(target: Option<&Path>) -> Result<PathBuf, String> {
    let path = target.unwrap_or_else(|| Path::new("."));
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    if path.is_dir() {
        let candidate = path.join("build.toml");
        if candidate.is_file() {
            return Ok(candidate);
        }
        return Err(format!(
            "error: missing 'build.toml' in '{}'",
            path.display()
        ));
    }
    Err(format!("error: '{}' does not exist", path.display()))
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == '#' && !in_quotes {
            return &line[..idx];
        }
    }
    line
}

fn parse_toml_string(val: &str, path: &Path, line_num: usize) -> Result<String, String> {
    let trimmed = val.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        Ok(trimmed[1..trimmed.len() - 1].to_string())
    } else {
        Err(format!(
            "{}:{}: error: expected quoted string, found '{}'",
            path.display(),
            line_num,
            trimmed
        ))
    }
}

fn parse_toml_bool(val: &str, path: &Path, line_num: usize) -> Result<bool, String> {
    match val.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!(
            "{}:{}: error: expected boolean 'true' or 'false', found '{}'",
            path.display(),
            line_num,
            other
        )),
    }
}

fn parse_toml_string_array(
    val: &str,
    path: &Path,
    line_num: usize,
) -> Result<Vec<String>, String> {
    let trimmed = val.trim();
    if !trimmed.starts_with('[') || !trimmed.ends_with(']') {
        return Err(format!(
            "{}:{}: error: expected array '[...]', found '{}'",
            path.display(),
            line_num,
            trimmed
        ));
    }
    let inner = trimmed[1..trimmed.len() - 1].trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    for part in inner.split(',') {
        let item = part.trim();
        if item.is_empty() {
            continue;
        }
        items.push(parse_toml_string(item, path, line_num)?);
    }
    Ok(items)
}

