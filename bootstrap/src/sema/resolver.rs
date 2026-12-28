use std::collections::{HashMap, HashSet};
use crate::syntax::{
    Definition, ExternalFunction, LogicalModule, Parameter, StructFieldType, Type, TypeAlias,
    format_error,
};
use super::{Checker, ModuleScope, SymbolProvenance, expression_span};

pub struct ModuleResolver {
    namespace_registry: HashMap<String, ExportRegistry>,
    submodules: HashMap<String, HashMap<String, String>>,
}

#[derive(Default)]
struct ExportRegistry {
    definitions: HashMap<String, SymbolProvenance<Definition>>,
    extern_functions: HashMap<String, SymbolProvenance<ExternalFunction>>,
    type_aliases: HashMap<String, SymbolProvenance<TypeAlias>>,
    home_type_aliases: HashMap<String, SymbolProvenance<TypeAlias>>,
}

pub fn expand_type_aliases_with_map(ty: &Type, aliases: &HashMap<String, TypeAlias>) -> Type {
    let mut visited = HashSet::new();

    fn expand(
        t: &Type,
        aliases: &HashMap<String, TypeAlias>,
        visited: &mut HashSet<String>,
        indirect: bool,
    ) -> Type {
        match t {
            Type::Alias(name) => {
                if indirect {
                    return t.clone();
                }
                if !visited.insert(name.clone()) {
                    return t.clone();
                }
                let res = if let Some(alias) = aliases.get(name) {
                    if alias.is_pub {
                        t.clone()
                    } else {
                        expand(&alias.target, aliases, visited, indirect)
                    }
                } else {
                    t.clone()
                };
                visited.remove(name);
                res
            }
            Type::Union(variants) => {
                let mut flat = Vec::new();
                for v in variants {
                    let res = expand(v, aliases, visited, indirect);
                    if let Type::Union(inner) = res {
                        flat.extend(inner);
                    } else {
                        flat.push(res);
                    }
                }
                let mut unique = Vec::new();
                for v in flat {
                    if !unique.contains(&v) {
                        unique.push(v);
                    }
                }
                unique.sort_by_key(Checker::canonical_type_key);
                if unique.len() == 1 {
                    unique.remove(0)
                } else {
                    Type::Union(unique)
                }
            }
            Type::Struct(fields) => {
                let flds = fields
                    .iter()
                    .map(|f| StructFieldType {
                        name: f.name.clone(),
                        ty: expand(&f.ty, aliases, visited, indirect),
                    })
                    .collect();
                Type::Struct(flds)
            }
            Type::Tuple(elements) => {
                let elems = elements
                    .iter()
                    .map(|e| expand(e, aliases, visited, indirect))
                    .collect();
                Type::Tuple(elems)
            }
            Type::Pointer { element, is_mut } => Type::Pointer {
                element: Box::new(expand(element, aliases, visited, true)),
                is_mut: *is_mut,
            },
            Type::Array { element, size } => Type::Array {
                element: Box::new(expand(element, aliases, visited, indirect)),
                size: *size,
            },
            Type::Function {
                captured,
                parameters,
                return_type,
                is_variadic,
            } => {
                let caps = captured
                    .iter()
                    .map(|c| Parameter {
                        name: c.name.clone(),
                        ty: expand(&c.ty, aliases, visited, true),
                    })
                    .collect();
                let params = parameters
                    .iter()
                    .map(|p| expand(p, aliases, visited, true))
                    .collect();
                Type::Function {
                    captured: caps,
                    parameters: params,
                    return_type: Box::new(expand(return_type, aliases, visited, true)),
                    is_variadic: *is_variadic,
                }
            }
            other => other.clone(),
        }
    }

    expand(ty, aliases, &mut visited, false)
}

impl ModuleResolver {
    pub fn new() -> Self {
        Self {
            namespace_registry: HashMap::new(),
            submodules: HashMap::new(),
        }
    }

    pub fn resolve_modules(
        mut self,
        modules: &[LogicalModule],
    ) -> Result<Vec<ModuleScope>, String> {
        for module in modules {
            let Some(mod_name) = &module.name else {
                continue;
            };
            let target_ns = mod_name.clone();
            if let Some((parent, child)) = mod_name.rsplit_once("::") {
                self.submodules
                    .entry(parent.to_string())
                    .or_default()
                    .insert(child.to_string(), mod_name.clone());
            }

            let mut module_aliases = HashMap::new();
            for file in &module.source_files {
                for alias in &file.type_aliases {
                    module_aliases.insert(alias.name.clone(), alias.clone());
                }
            }

            let registry = self
                .namespace_registry
                .entry(target_ns.clone())
                .or_default();

            for file in &module.source_files {
                for alias in &file.type_aliases {
                    registry.home_type_aliases.insert(
                        alias.name.clone(),
                        SymbolProvenance {
                            item: alias.clone(),
                            originating_file: file.file_path.clone(),
                        },
                    );
                }

                for def in &file.definitions {
                    if !def.is_pub {
                        continue;
                    }
                    let mut resolved_def = def.clone();
                    if let Some(const_ty) = &mut resolved_def.const_type {
                        *const_ty = expand_type_aliases_with_map(const_ty, &module_aliases);
                    }
                    if let Some(sig) = &mut resolved_def.signature {
                        for p in &mut sig.parameters {
                            p.ty = expand_type_aliases_with_map(&p.ty, &module_aliases);
                        }
                        *sig.return_type =
                            expand_type_aliases_with_map(&sig.return_type, &module_aliases);
                    }
                    let prov = SymbolProvenance {
                        item: resolved_def,
                        originating_file: file.file_path.clone(),
                    };
                    if let Some(existing) = registry.definitions.get(&def.name) {
                        let message = format!(
                            "export collision in module '{}': symbol '{}' in '{}' conflicts with '{}'",
                            target_ns, def.name, prov.originating_file, existing.originating_file
                        );
                        return Err(expression_span(&prov.item.value)
                            .map_or(message.clone(), |span| format_error(span, &message)));
                    }
                    registry.definitions.insert(def.name.clone(), prov);
                }

                for ext in &file.extern_functions {
                    if !ext.is_pub {
                        continue;
                    }
                    let mut resolved_ext = ext.clone();
                    for p in &mut resolved_ext.signature.parameters {
                        p.ty = expand_type_aliases_with_map(&p.ty, &module_aliases);
                    }
                    *resolved_ext.signature.return_type = expand_type_aliases_with_map(
                        &resolved_ext.signature.return_type,
                        &module_aliases,
                    );
                    let prov = SymbolProvenance {
                        item: resolved_ext,
                        originating_file: file.file_path.clone(),
                    };
                    if let Some(existing) = registry.extern_functions.get(&ext.name) {
                        let message = format!(
                            "export collision in module '{}': extern '{}' in '{}' conflicts with '{}'",
                            target_ns, ext.name, prov.originating_file, existing.originating_file
                        );
                        return Err(format_error(&prov.item.span, &message));
                    }
                    registry.extern_functions.insert(ext.name.clone(), prov);
                }

                for alias in &file.type_aliases {
                    if !alias.is_pub {
                        continue;
                    }
                    let mut resolved_alias = alias.clone();
                    resolved_alias.target = expand_type_aliases_with_map(
                        &resolved_alias.target,
                        &module_aliases,
                    );
                    let prov = SymbolProvenance {
                        item: resolved_alias,
                        originating_file: file.file_path.clone(),
                    };
                    if let Some(existing) = registry.type_aliases.get(&alias.name) {
                        let message = format!(
                            "export collision in module '{}': type alias '{}' in '{}' conflicts with '{}'",
                            target_ns, alias.name, prov.originating_file, existing.originating_file
                        );
                        return Err(format_error(&prov.item.span, &message));
                    }
                    registry.type_aliases.insert(alias.name.clone(), prov);
                }
            }
        }

        // Propagate `pub use` re-exports to a fixed point
        loop {
            let mut changed = false;
            for module in modules {
                let Some(mod_name) = &module.name else {
                    continue;
                };
                for u in &module.uses {
                    if !u.is_pub {
                        continue;
                    }
                    let path_str = u.path.join("::");
                    if u.is_glob {
                        if let Some(src_reg) = self.namespace_registry.get(&path_str) {
                            let defs: Vec<_> = src_reg.definitions.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                            let exts: Vec<_> = src_reg.extern_functions.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                            let aliases: Vec<_> = src_reg.type_aliases.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                            let home_aliases: Vec<_> = src_reg.home_type_aliases.iter().map(|(k, v)| (k.clone(), v.clone())).collect();

                            let dst_reg = self.namespace_registry.entry(mod_name.clone()).or_default();
                            for (k, v) in defs {
                                if !dst_reg.definitions.contains_key(&k) {
                                    dst_reg.definitions.insert(k, v);
                                    changed = true;
                                }
                            }
                            for (k, v) in exts {
                                if !dst_reg.extern_functions.contains_key(&k) {
                                    dst_reg.extern_functions.insert(k, v);
                                    changed = true;
                                }
                            }
                            for (k, v) in aliases {
                                if !dst_reg.type_aliases.contains_key(&k) {
                                    dst_reg.type_aliases.insert(k, v);
                                    changed = true;
                                }
                            }
                            for (k, v) in home_aliases {
                                if !dst_reg.home_type_aliases.contains_key(&k) {
                                    dst_reg.home_type_aliases.insert(k, v);
                                    changed = true;
                                }
                            }
                        }
                        if let Some(subs) = self.submodules.get(&path_str).cloned() {
                            let dst_subs = self.submodules.entry(mod_name.clone()).or_default();
                            for (short_name, full_name) in subs {
                                if !dst_subs.contains_key(&short_name) {
                                    dst_subs.insert(short_name, full_name);
                                    changed = true;
                                }
                            }
                        }
                    } else if self.namespace_registry.contains_key(&path_str) || self.submodules.contains_key(&path_str) {
                        let short = u.path.last().unwrap().clone();
                        let dst_subs = self.submodules.entry(mod_name.clone()).or_default();
                        if !dst_subs.contains_key(&short) {
                            dst_subs.insert(short, path_str);
                            changed = true;
                        }
                    } else if u.path.len() >= 2 {
                        let parent_mod = u.path[..u.path.len() - 1].join("::");
                        let sym = u.path.last().unwrap();
                        let target_name = sym.clone();
                        if let Some(src_reg) = self.namespace_registry.get(&parent_mod) {
                            let def_opt = src_reg.definitions.get(sym).cloned();
                            let ext_opt = src_reg.extern_functions.get(sym).cloned();
                            let alias_opt = src_reg.type_aliases.get(sym).cloned();
                            let home_aliases: Vec<_> = src_reg.home_type_aliases.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                            let dst_reg = self.namespace_registry.entry(mod_name.clone()).or_default();
                            if let Some(d) = def_opt {
                                if !dst_reg.definitions.contains_key(&target_name) {
                                    dst_reg.definitions.insert(target_name.clone(), d);
                                    changed = true;
                                }
                            }
                            if let Some(e) = ext_opt {
                                if !dst_reg.extern_functions.contains_key(&target_name) {
                                    dst_reg.extern_functions.insert(target_name.clone(), e);
                                    changed = true;
                                }
                            }
                            if let Some(a) = alias_opt {
                                if !dst_reg.type_aliases.contains_key(&target_name) {
                                    dst_reg.type_aliases.insert(target_name.clone(), a);
                                    changed = true;
                                }
                            }
                            for (k, v) in home_aliases {
                                if !dst_reg.home_type_aliases.contains_key(&k) {
                                    dst_reg.home_type_aliases.insert(k, v);
                                    changed = true;
                                }
                            }
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }

        let mut resolved_scopes = Vec::new();

        for module in modules {
            let mut scope = ModuleScope::new(module.dir_path.clone());

            for file in &module.source_files {
                for def in &file.definitions {
                    if def.is_pub {
                        scope.exported_symbols.insert(def.name.clone());
                    }
                }
                for ext in &file.extern_functions {
                    if ext.is_pub {
                        scope.exported_symbols.insert(ext.name.clone());
                    }
                }
                for alias in &file.type_aliases {
                    if alias.is_pub {
                        scope.exported_symbols.insert(alias.name.clone());
                    }
                }
            }

            for file in &module.source_files {
                for def in &file.definitions {
                    if let Some(existing) = scope.definitions.get(&def.name) {
                        let message = format!(
                            "duplicate definition of symbol '{}' in '{}', already defined in '{}'",
                            def.name, file.file_path, existing.originating_file
                        );
                        return Err(expression_span(&def.value)
                            .map_or(message.clone(), |span| format_error(span, &message)));
                    }
                    scope.definitions.insert(
                        def.name.clone(),
                        SymbolProvenance {
                            item: def.clone(),
                            originating_file: file.file_path.clone(),
                        },
                    );
                }

                for ext in &file.extern_functions {
                    if let Some(existing) = scope.extern_functions.get(&ext.name) {
                        let message = format!(
                            "duplicate extern function '{}' in '{}', already defined in '{}'",
                            ext.name, file.file_path, existing.originating_file
                        );
                        return Err(format_error(&ext.span, &message));
                    }
                    scope.extern_functions.insert(
                        ext.name.clone(),
                        SymbolProvenance {
                            item: ext.clone(),
                            originating_file: file.file_path.clone(),
                        },
                    );
                }

                for alias in &file.type_aliases {
                    if let Some(existing) = scope.type_aliases.get(&alias.name) {
                        let message = format!(
                            "duplicate type alias '{}' in '{}', already defined in '{}'",
                            alias.name, file.file_path, existing.originating_file
                        );
                        return Err(format_error(&alias.span, &message));
                    }
                    scope.type_aliases.insert(
                        alias.name.clone(),
                        SymbolProvenance {
                            item: alias.clone(),
                            originating_file: file.file_path.clone(),
                        },
                    );
                }
            }

            let mut local_mod_aliases: HashMap<String, String> = HashMap::new();

            if let Some(mod_name) = &module.name {
                if let Some(subs) = self.submodules.get(mod_name) {
                    for (short, full) in subs {
                        local_mod_aliases.insert(short.clone(), full.clone());
                    }
                }
            }

            let mut seen_uses: HashSet<(String, bool)> = HashSet::new();
            let mut imported_submodules: HashSet<String> = HashSet::new();

            for u in &module.uses {
                let path_str = u.path.join("::");
                let display_use = if u.is_glob {
                    format!("{}::*", path_str)
                } else {
                    path_str.clone()
                };
                if !seen_uses.insert((path_str.clone(), u.is_glob)) {
                    return Err(format_error(
                        &u.span,
                        &format!("duplicate 'use {}' directive", display_use),
                    ));
                }
                if u.is_glob {
                    let Some(exported) = self.namespace_registry.get(&path_str) else {
                        return Err(format_error(
                            &u.span,
                            &format!("unknown module '{}' in 'use {}::*'", path_str, path_str),
                        ));
                    };
                    for (name, prov) in &exported.definitions {
                        if !scope.definitions.contains_key(name) {
                            scope.definitions.insert(name.clone(), prov.clone());
                        }
                    }
                    for (name, prov) in &exported.extern_functions {
                        if !scope.extern_functions.contains_key(name) {
                            scope.extern_functions.insert(name.clone(), prov.clone());
                        }
                    }
                    for (name, prov) in &exported.type_aliases {
                        if !scope.type_aliases.contains_key(name) {
                            scope.type_aliases.insert(name.clone(), prov.clone());
                        }
                    }
                    for (name, prov) in &exported.home_type_aliases {
                        if !scope.home_type_aliases.contains_key(name) {
                            scope.home_type_aliases.insert(name.clone(), prov.clone());
                        }
                    }
                    if let Some(subs) = self.submodules.get(&path_str) {
                        for (short_name, full_name) in subs {
                            imported_submodules.insert(full_name.clone());
                            local_mod_aliases
                                .entry(short_name.clone())
                                .or_insert_with(|| full_name.clone());
                        }
                    }
                } else if self.namespace_registry.contains_key(&path_str) || self.submodules.contains_key(&path_str) {
                    if !imported_submodules.insert(path_str.clone()) {
                        return Err(format_error(
                            &u.span,
                            &format!("duplicate 'use {}' directive", display_use),
                        ));
                    }
                    let short = u.path.last().unwrap().clone();
                    local_mod_aliases.insert(short, path_str);
                } else if u.path.len() >= 2 {
                    let parent_mod = u.path[..u.path.len() - 1].join("::");
                    let sym = u.path.last().unwrap();
                    let target_name = sym.clone();
                    let Some(exported) = self.namespace_registry.get(&parent_mod) else {
                        return Err(format_error(
                            &u.span,
                            &format!("unknown module '{}' in 'use {}'", parent_mod, path_str),
                        ));
                    };
                    let mut found = false;
                    if let Some(prov) = exported.definitions.get(sym) {
                        scope.definitions.entry(target_name.clone()).or_insert_with(|| prov.clone());
                        found = true;
                    }
                    if let Some(prov) = exported.extern_functions.get(sym) {
                        scope.extern_functions.entry(target_name.clone()).or_insert_with(|| prov.clone());
                        found = true;
                    }
                    if let Some(prov) = exported.type_aliases.get(sym) {
                        scope.type_aliases.entry(target_name.clone()).or_insert_with(|| prov.clone());
                        found = true;
                    }
                    for (name, prov) in &exported.home_type_aliases {
                        scope.home_type_aliases.entry(name.clone()).or_insert_with(|| prov.clone());
                    }
                    if !found {
                        return Err(format_error(
                            &u.span,
                            &format!("symbol '{}' is not exported by module '{}'", sym, parent_mod),
                        ));
                    }
                } else {
                    return Err(format_error(
                        &u.span,
                        &format!("unknown module '{}' in 'use {}'", path_str, path_str),
                    ));
                }
            }

            // Global module namespace: every module's `pub` items are accessible via `mod_path::item`
            let mut sorted_mod_paths: Vec<&String> = self.namespace_registry.keys().collect();
            sorted_mod_paths.sort();
            for mod_path in sorted_mod_paths {
                let exported = &self.namespace_registry[mod_path];
                for (name, prov) in &exported.definitions {
                    let qname = format!("{}::{}", mod_path, name);
                    scope.definitions.entry(qname).or_insert_with(|| prov.clone());
                }
                for (name, prov) in &exported.extern_functions {
                    let qname = format!("{}::{}", mod_path, name);
                    scope.extern_functions.entry(qname).or_insert_with(|| prov.clone());
                }
                for (name, prov) in &exported.type_aliases {
                    let qname = format!("{}::{}", mod_path, name);
                    scope.type_aliases.entry(qname).or_insert_with(|| prov.clone());
                }
                for (name, prov) in &exported.home_type_aliases {
                    scope.home_type_aliases.entry(name.clone()).or_insert_with(|| prov.clone());
                }
            }

            // Local module bindings (from `use a::b` or `use a::*` submodules)
            let mut sorted_local_aliases: Vec<(&String, &String)> = local_mod_aliases.iter().collect();
            sorted_local_aliases.sort_by(|a, b| a.0.cmp(b.0));
            for (alias, target_mod) in sorted_local_aliases {
                if let Some(exported) = self.namespace_registry.get(target_mod) {
                    for (name, prov) in &exported.definitions {
                        let qname = format!("{}::{}", alias, name);
                        scope.definitions.entry(qname).or_insert_with(|| prov.clone());
                    }
                    for (name, prov) in &exported.extern_functions {
                        let qname = format!("{}::{}", alias, name);
                        scope.extern_functions.entry(qname).or_insert_with(|| prov.clone());
                    }
                    for (name, prov) in &exported.type_aliases {
                        let qname = format!("{}::{}", alias, name);
                        scope.type_aliases.entry(qname).or_insert_with(|| prov.clone());
                    }
                }
            }

            resolved_scopes.push(scope);
        }

        Ok(resolved_scopes)
    }
}

