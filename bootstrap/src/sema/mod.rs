pub mod checker;
pub mod resolver;
pub mod types;

pub use resolver::*;

use std::collections::{HashMap, HashSet};

use crate::syntax::{Definition, Expression, ExternalFunction, Signature, Span, Type, TypeAlias};

pub(super) fn expression_span(expression: &Expression) -> Option<&Span> {
    match expression {
        Expression::Spanned { span, .. } => Some(span),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct SymbolProvenance<T> {
    pub item: T,
    pub originating_file: String,
}

pub struct ModuleScope {
    pub dir_path: String,
    pub definitions: HashMap<String, SymbolProvenance<Definition>>,
    pub extern_functions: HashMap<String, SymbolProvenance<ExternalFunction>>,
    pub type_aliases: HashMap<String, SymbolProvenance<TypeAlias>>,
    pub home_type_aliases: HashMap<String, SymbolProvenance<TypeAlias>>,
    pub exported_symbols: HashSet<String>,
}

impl ModuleScope {
    pub fn new(dir_path: String) -> Self {
        Self {
            dir_path,
            definitions: HashMap::new(),
            extern_functions: HashMap::new(),
            type_aliases: HashMap::new(),
            home_type_aliases: HashMap::new(),
            exported_symbols: HashSet::new(),
        }
    }

    pub fn lookup_definition(&self, name: &str) -> Option<&Definition> {
        self.definitions.get(name).map(|p| &p.item)
    }

    pub fn lookup_extern(&self, name: &str) -> Option<&ExternalFunction> {
        self.extern_functions.get(name).map(|p| &p.item)
    }

    pub fn lookup_type_alias(&self, name: &str) -> Option<&TypeAlias> {
        self.type_aliases.get(name).map(|p| &p.item)
    }
}

#[derive(Debug, Clone)]
pub(super) struct BindingInfo {
    pub(super) ty: Type,
    pub(super) is_mutable: bool,
    pub(super) is_initialized: bool,
    pub(super) may_point_to_stack: bool,
}

pub struct Checker<'a> {
    pub scope: &'a ModuleScope,
    pub current_file_path: String,

    pub(super) resolved_extern_functions: HashMap<String, Signature>,
    pub(super) resolving_extern_functions: HashSet<String>,

    pub resolved_definitions: HashMap<String, Type>,
    pub(super) resolving_definitions: HashSet<String>,
    pub checked_bodies: HashSet<String>,

    pub(super) local_scopes: Vec<HashMap<String, BindingInfo>>,
    pub(super) symbol_table: HashMap<String, u32>,
    pub(super) current_function_return_type: Option<Type>,
    pub(super) is_return_inferred: bool,
    pub(super) loop_depth: usize,
    pub(super) block_yield_stack: Vec<Vec<Type>>,
    pub(super) counter: usize,
    pub current_definition_name: Option<String>,
    pub specialized_definitions: Vec<(String, crate::syntax::Definition)>,
    pub spawned_specs_by_def: HashMap<String, Vec<(String, crate::syntax::Definition)>>,
    pub(super) resolved_alias_cache: std::cell::RefCell<HashMap<String, Type>>,
    pub(super) alias_targets_cache: std::cell::OnceCell<std::sync::Arc<HashMap<String, Type>>>,
    pub(super) current_span: Option<crate::syntax::Span>,
}

