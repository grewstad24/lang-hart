use std::collections::HashMap;

use crate::syntax::{CompiledModule, Signature, Type, TypeAlias};

#[derive(Debug, Clone)]
pub struct HeaderFunction {
    pub name: String,
    pub signature: Signature,
    pub link_name: String,
    pub is_extern: bool,
    pub is_pub: bool,
}

#[derive(Debug, Clone)]
pub struct HeaderGlobal {
    pub name: String,
    pub ty: Type,
    pub link_name: String,
    pub is_pub: bool,
}

#[derive(Debug, Clone)]
pub struct ModuleHeader {
    pub module_name: Option<String>,
    pub stem: String,
    pub init_symbol: String,
    pub pub_symbols: Vec<String>,
    pub type_aliases: Vec<TypeAlias>,
    pub functions: Vec<HeaderFunction>,
    pub globals: Vec<HeaderGlobal>,
}

pub fn sanitize_mod_name(module_name: Option<&str>) -> String {
    match module_name {
        Some(name) => name.replace("::", "__").replace('-', "_"),
        None => "__unnamed".to_string(),
    }
}

pub fn module_stem(module_name: Option<&str>, unnamed_index: usize) -> String {
    match module_name {
        Some(name) => name.replace("::", "__").replace('-', "_"),
        None if unnamed_index == 0 => "main".to_string(),
        None => format!("__mod_{}", unnamed_index),
    }
}

pub fn mangle_mod_symbol(module_name: Option<&str>, symbol_name: &str) -> String {
    if symbol_name == "Main" {
        "main".to_string()
    } else {
        format!("hart_mod__{}__{}", sanitize_mod_name(module_name), symbol_name)
    }
}

pub fn mangle_global_symbol(module_name: Option<&str>, symbol_name: &str) -> String {
    format!("hart_global__{}__{}", sanitize_mod_name(module_name), symbol_name)
}

pub fn mangle_init_symbol(stem: &str) -> String {
    format!("hart_init__{}", stem)
}

impl ModuleHeader {
    pub fn from_compiled_module(module: &CompiledModule, stem: &str) -> Self {
        let mut pub_symbols = Vec::new();
        let mut functions = Vec::new();
        let mut globals = Vec::new();

        for ext in &module.extern_functions {
            if ext.is_pub {
                pub_symbols.push(ext.name.clone());
            }
            functions.push(HeaderFunction {
                name: ext.name.clone(),
                signature: ext.signature.clone(),
                link_name: ext.link_name.clone(),
                is_extern: true,
                is_pub: ext.is_pub,
            });
        }

        for def in &module.definitions {
            if def.is_pub {
                pub_symbols.push(def.name.clone());
            }
            if let Some(sig) = &def.signature {
                let link_name = if def.name == "Main" {
                    "main".to_string()
                } else if def.is_pub {
                    mangle_mod_symbol(module.name.as_deref(), &def.name)
                } else {
                    def.name.clone()
                };
                functions.push(HeaderFunction {
                    name: def.name.clone(),
                    signature: sig.clone(),
                    link_name,
                    is_extern: false,
                    is_pub: def.is_pub,
                });
            } else if let Some(ty) = &def.const_type {
                let link_name = if def.is_pub {
                    mangle_global_symbol(module.name.as_deref(), &def.name)
                } else {
                    format!("hart_global__local__{}", def.name)
                };
                globals.push(HeaderGlobal {
                    name: def.name.clone(),
                    ty: ty.clone(),
                    link_name,
                    is_pub: def.is_pub,
                });
            }
        }

        let mut type_aliases = module.type_aliases.clone();
        type_aliases.sort_by(|a, b| a.name.cmp(&b.name));
        type_aliases.dedup_by(|a, b| a.name == b.name);
        for alias in &type_aliases {
            if alias.is_pub && !pub_symbols.contains(&alias.name) {
                pub_symbols.push(alias.name.clone());
            }
        }

        Self {
            module_name: module.name.clone(),
            stem: stem.to_string(),
            init_symbol: mangle_init_symbol(stem),
            pub_symbols,
            type_aliases,
            functions,
            globals,
        }
    }

    pub fn format_hart_header(&self) -> String {
        let mut out = String::new();
        if let Some(name) = &self.module_name {
            out.push_str(&format!("mod {}\n\n", name));
        }

        if !self.pub_symbols.is_empty() {
            out.push_str("pub {\n");
            for sym in &self.pub_symbols {
                out.push_str(&format!("    {}\n", sym));
            }
            out.push_str("}\n\n");
        }

        for alias in &self.type_aliases {
            if alias.type_parameters.is_empty() {
                out.push_str(&format!("type {} {}\n", alias.name, format_type(&alias.target)));
            } else {
                out.push_str(&format!(
                    "type {} [{}] {}\n",
                    alias.name,
                    alias.type_parameters.join(", "),
                    format_type(&alias.target)
                ));
            }
        }
        if !self.type_aliases.is_empty() {
            out.push('\n');
        }

        for g in &self.globals {
            out.push_str(&format!("const {} {}\n", g.name, format_type(&g.ty)));
        }
        if !self.globals.is_empty() {
            out.push('\n');
        }

        for f in &self.functions {
            out.push_str(&format!("fun {} (", f.name));
            let mut params: Vec<String> = Vec::new();
            for c in &f.signature.captured {
                let cap_name = if c.name.starts_with('@') {
                    c.name.clone()
                } else {
                    format!("@{}", c.name)
                };
                params.push(format!("{} {}", cap_name, format_type(&c.ty)));
            }
            for p in &f.signature.parameters {
                params.push(format!("{} {}", p.name, format_type(&p.ty)));
            }
            if f.signature.is_variadic {
                params.push("...".to_string());
            }
            out.push_str(&format!(
                "{}) {}\n",
                params.join(", "),
                format_type(&f.signature.return_type)
            ));
        }

        out
    }
}

pub fn build_header_lookup(
    headers: &[ModuleHeader],
) -> HashMap<String, ModuleHeader> {
    let mut map = HashMap::new();
    for h in headers {
        if let Some(name) = &h.module_name {
            map.insert(name.clone(), h.clone());
        }
    }
    map
}

pub fn format_type(ty: &Type) -> String {
    ty.to_string()
}
