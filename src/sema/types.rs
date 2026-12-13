use std::collections::{HashMap, HashSet};
use crate::syntax::{Parameter, StructFieldType, Type};
use super::{Checker, ModuleScope};

impl<'a> Checker<'a> {
    pub fn slice_type(_element: Type) -> Type {
        Type::Struct(vec![
            StructFieldType {
                name: "ptr".to_string(),
                ty: Type::Pointer {
                    element: Box::new(Type::Opaque),
                    is_mut: false,
                },
            },
            StructFieldType {
                name: "len".to_string(),
                ty: Type::USize,
            },
            StructFieldType {
                name: "info".to_string(),
                ty: Type::Pointer {
                    element: Box::new(Type::Alias("TypeInfo".to_string())),
                    is_mut: false,
                },
            },
        ])
    }

    pub fn string_type() -> Type {
        Type::Struct(vec![
            StructFieldType {
                name: "ptr".to_string(),
                ty: Type::Pointer { element: Box::new(Type::U8), is_mut: false },
            },
            StructFieldType { name: "len".to_string(), ty: Type::USize },
        ])
    }

    pub fn source_location_type() -> Type {
        Type::Struct(vec![
            StructFieldType {
                name: "line".to_string(),
                ty: Type::U64,
            },
            StructFieldType {
                name: "file".to_string(),
                ty: Self::string_type(),
            },
        ])
    }

    pub fn record_struct_type(val_ty: Type) -> Type {
        Type::Pointer {
            element: Box::new(Type::Struct(vec![
                StructFieldType {
                    name: "len".to_string(),
                    ty: Type::USize,
                },
                StructFieldType {
                    name: "key".to_string(),
                    ty: Type::Pointer {
                        element: Box::new(Self::string_type()),
                        is_mut: false,
                    },
                },
                StructFieldType {
                    name: "val".to_string(),
                    ty: Type::Pointer {
                        element: Box::new(val_ty),
                        is_mut: false,
                    },
                },
            ])),
            is_mut: false,
        }
    }

    pub fn generic_type() -> Type {
        let type_info = Type::Struct(vec![
            StructFieldType { name: "kind".to_string(), ty: Type::Alias("TypeKind".to_string()) },
            StructFieldType { name: "name".to_string(), ty: Self::string_type() },
            StructFieldType { name: "size".to_string(), ty: Type::USize },
            StructFieldType { name: "align".to_string(), ty: Type::USize },
            StructFieldType { name: "is_signed".to_string(), ty: Type::Alias("Bool".to_string()) },
            StructFieldType { name: "is_mut".to_string(), ty: Type::Alias("Bool".to_string()) },
            StructFieldType { name: "len".to_string(), ty: Type::USize },
            StructFieldType {
                name: "element".to_string(),
                ty: Type::Pointer { element: Box::new(Type::Alias("TypeInfo".to_string())), is_mut: false },
            },
            StructFieldType {
                name: "fields".to_string(),
                ty: Type::Pointer { element: Box::new(Type::Alias("FieldInfo".to_string())), is_mut: false },
            },
            StructFieldType { name: "field_count".to_string(), ty: Type::USize },
        ]);
        Type::Struct(vec![
            StructFieldType {
                name: "data".to_string(),
                ty: Type::Pointer {
                    element: Box::new(Type::Opaque),
                    is_mut: false,
                },
            },
            StructFieldType {
                name: "info".to_string(),
                ty: Type::Pointer {
                    element: Box::new(type_info),
                    is_mut: false,
                },
            },
        ])
    }

    pub fn impl_type() -> Type {
        fn sorted_union(mut vars: Vec<Type>) -> Type {
            vars.sort_by_key(Checker::canonical_type_key);
            Type::Union(vars)
        }
        fn err_sym(sym: &str) -> Type {
            Type::Tuple(vec![
                Type::Symbol("error".to_string()),
                Type::Symbol(sym.to_string()),
            ])
        }

        let mem_error = Type::Symbol("error".to_string());
        let io_error_variants = vec![
            err_sym("permission_denied"),
            err_sym("not_found"),
            err_sym("interrupted"),
            err_sym("io_error"),
            err_sym("bad_fd"),
            err_sym("would_block"),
            err_sym("out_of_memory"),
            err_sym("access_denied"),
            err_sym("already_exists"),
            err_sym("not_a_directory"),
            err_sym("is_a_directory"),
            err_sym("invalid_argument"),
            err_sym("no_space"),
            err_sym("broken_pipe"),
            err_sym("unknown"),
        ];
        let with_io_err = |ok_ty: Type| -> Type {
            let mut vars = io_error_variants.clone();
            vars.push(ok_ty);
            sorted_union(vars)
        };
        let log_level_variants = sorted_union(vec![
            Type::Symbol("log_info".to_string()),
            Type::Symbol("log_warn".to_string()),
            Type::Symbol("log_error".to_string()),
        ]);
        let open_mode_variants = sorted_union(vec![
            Type::Symbol("read".to_string()),
            Type::Symbol("write".to_string()),
            Type::Symbol("append".to_string()),
            Type::Symbol("read_write".to_string()),
        ]);
        let seek_whence_variants = sorted_union(vec![
            Type::Symbol("start".to_string()),
            Type::Symbol("current".to_string()),
            Type::Symbol("end".to_string()),
        ]);
        Type::Struct(vec![
            StructFieldType {
                name: "logger".to_string(),
                ty: Type::Function {
                    parameters: vec![
                        log_level_variants,
                        Self::source_location_type(),
                        Self::string_type(),
                    ],
                    return_type: Box::new(Type::Symbol("none".to_string())),
                    is_variadic: false,
                    captured: vec![Parameter {
                        name: "@impl".to_string(),
                        ty: Type::Pointer {
                            element: Box::new(Type::Alias("Impl".to_string())),
                            is_mut: false,
                        },
                    }],
                },
            },
            StructFieldType {
                name: "heap_alloc".to_string(),
                ty: Type::Function {
                    parameters: vec![Type::USize],
                    return_type: Box::new(sorted_union(vec![
                        mem_error.clone(),
                        Type::Pointer {
                            element: Box::new(Type::Opaque),
                            is_mut: true,
                        },
                    ])),
                    is_variadic: false,
                    captured: vec![Parameter {
                        name: "@impl".to_string(),
                        ty: Type::Pointer {
                            element: Box::new(Type::Alias("Impl".to_string())),
                            is_mut: false,
                        },
                    }],
                },
            },
            StructFieldType {
                name: "heap_realloc".to_string(),
                ty: Type::Function {
                    parameters: vec![
                        Type::Pointer {
                            element: Box::new(Type::Opaque),
                            is_mut: false,
                        },
                        Type::USize,
                    ],
                    return_type: Box::new(sorted_union(vec![
                        mem_error,
                        Type::Pointer {
                            element: Box::new(Type::Opaque),
                            is_mut: true,
                        },
                    ])),
                    is_variadic: false,
                    captured: vec![Parameter {
                        name: "@impl".to_string(),
                        ty: Type::Pointer {
                            element: Box::new(Type::Alias("Impl".to_string())),
                            is_mut: false,
                        },
                    }],
                },
            },
            StructFieldType {
                name: "heap_dealloc".to_string(),
                ty: Type::Function {
                    parameters: vec![Type::Pointer {
                        element: Box::new(Type::Opaque),
                        is_mut: false,
                    }],
                    return_type: Box::new(Type::Symbol("none".to_string())),
                    is_variadic: false,
                    captured: vec![Parameter {
                        name: "@impl".to_string(),
                        ty: Type::Pointer {
                            element: Box::new(Type::Alias("Impl".to_string())),
                            is_mut: false,
                        },
                    }],
                },
            },
            StructFieldType {
                name: "to_string".to_string(),
                ty: Type::Function {
                    parameters: vec![
                        Type::Pointer {
                            element: Box::new(Type::Opaque),
                            is_mut: false,
                        },
                        Type::Pointer {
                            element: Box::new(Type::Alias("TypeInfo".to_string())),
                            is_mut: false,
                        },
                        Type::Struct(vec![
                            StructFieldType {
                                name: "oneline".to_string(),
                                ty: Self::bool_type(),
                            },
                            StructFieldType {
                                name: "colored".to_string(),
                                ty: Self::bool_type(),
                            },
                        ]),
                    ],
                    return_type: Box::new(sorted_union(vec![
                        Self::string_type(),
                        Type::Tuple(vec![Type::Symbol("error".to_string()), Type::Symbol("none".to_string())]),
                        Type::Symbol("error".to_string()),
                    ])),
                    is_variadic: false,
                    captured: vec![Parameter {
                        name: "@impl".to_string(),
                        ty: Type::Pointer {
                            element: Box::new(Type::Alias("Impl".to_string())),
                            is_mut: false,
                        },
                    }],
                },
            },
            StructFieldType {
                name: "panic".to_string(),
                ty: Type::Function {
                    parameters: vec![Self::string_type()],
                    return_type: Box::new(Type::Never),
                    is_variadic: false,
                    captured: vec![Parameter {
                        name: "@impl".to_string(),
                        ty: Type::Pointer {
                            element: Box::new(Type::Alias("Impl".to_string())),
                            is_mut: false,
                        },
                    }],
                },
            },
            StructFieldType {
                name: "open".to_string(),
                ty: Type::Function {
                    parameters: vec![Self::string_type(), open_mode_variants],
                    return_type: Box::new(with_io_err(Type::S32)),
                    is_variadic: false,
                    captured: vec![Parameter {
                        name: "@impl".to_string(),
                        ty: Type::Pointer {
                            element: Box::new(Type::Alias("Impl".to_string())),
                            is_mut: false,
                        },
                    }],
                },
            },
            StructFieldType {
                name: "close".to_string(),
                ty: Type::Function {
                    parameters: vec![Type::S32],
                    return_type: Box::new(with_io_err(Type::Symbol("none".to_string()))),
                    is_variadic: false,
                    captured: vec![Parameter {
                        name: "@impl".to_string(),
                        ty: Type::Pointer {
                            element: Box::new(Type::Alias("Impl".to_string())),
                            is_mut: false,
                        },
                    }],
                },
            },
            StructFieldType {
                name: "read".to_string(),
                ty: Type::Function {
                    parameters: vec![
                        Type::S32,
                        Type::Pointer {
                            element: Box::new(Type::U8),
                            is_mut: true,
                        },
                        Type::USize,
                    ],
                    return_type: Box::new(with_io_err(Type::USize)),
                    is_variadic: false,
                    captured: vec![Parameter {
                        name: "@impl".to_string(),
                        ty: Type::Pointer {
                            element: Box::new(Type::Alias("Impl".to_string())),
                            is_mut: false,
                        },
                    }],
                },
            },
            StructFieldType {
                name: "write".to_string(),
                ty: Type::Function {
                    parameters: vec![
                        Type::S32,
                        Type::Pointer {
                            element: Box::new(Type::U8),
                            is_mut: false,
                        },
                        Type::USize,
                    ],
                    return_type: Box::new(with_io_err(Type::USize)),
                    is_variadic: false,
                    captured: vec![Parameter {
                        name: "@impl".to_string(),
                        ty: Type::Pointer {
                            element: Box::new(Type::Alias("Impl".to_string())),
                            is_mut: false,
                        },
                    }],
                },
            },
            StructFieldType {
                name: "seek".to_string(),
                ty: Type::Function {
                    parameters: vec![Type::S32, Type::S64, seek_whence_variants],
                    return_type: Box::new(with_io_err(Type::U64)),
                    is_variadic: false,
                    captured: vec![Parameter {
                        name: "@impl".to_string(),
                        ty: Type::Pointer {
                            element: Box::new(Type::Alias("Impl".to_string())),
                            is_mut: false,
                        },
                    }],
                },
            },
        ])
    }

    pub fn find_target_member_for_downcast(
        source_variant: &Type,
        target_members: &[Type],
        aliases: &HashMap<String, Type>,
    ) -> Option<Type> {
        if let Some(target) = target_members.iter().find(|t| *t == source_variant) {
            return Some(target.clone());
        }

        let compatible_matches: Vec<&Type> = target_members
            .iter()
            .filter(|target| Self::types_compatible_with_aliases(source_variant, target, aliases))
            .collect();
        if !compatible_matches.is_empty() {
            return Some(compatible_matches[0].clone());
        }

        let cast_matches: Vec<&Type> = target_members
            .iter()
            .filter(|target| Self::is_supported_cast_with_aliases(source_variant, target, aliases))
            .collect();
        if !cast_matches.is_empty() {
            return Some(cast_matches[0].clone());
        }

        None
    }

    pub fn new(scope: &'a ModuleScope) -> Self {
        let mut checker = Self {
            scope,
            current_file_path: String::new(),
            resolved_extern_functions: HashMap::new(),
            resolving_extern_functions: HashSet::new(),
            resolved_definitions: HashMap::new(),
            resolving_definitions: HashSet::new(),
            checked_bodies: HashSet::new(),
            local_scopes: Vec::new(),
            symbol_table: HashMap::new(),
            current_function_return_type: None,
            is_return_inferred: false,
            loop_depth: 0,
            block_yield_stack: Vec::new(),
            counter: 0,
            current_definition_name: None,
            specialized_definitions: Vec::new(),
        };

        checker.predeclare_scope_signatures();
        checker
    }

    pub fn enter_scope(&mut self) {
        self.local_scopes.push(HashMap::new());
    }

    pub fn exit_scope(&mut self) {
        self.local_scopes.pop();
    }

    pub fn intern_symbol(&mut self, name: &str) -> u32 {
        if let Some(&id) = self.symbol_table.get(name) {
            id
        } else {
            let id = self.symbol_table.len() as u32;
            self.symbol_table.insert(name.to_string(), id);
            id
        }
    }

    pub fn is_slice_type(&self, ty: &Type) -> Result<bool, String> {
        let resolved = self.resolve_type(ty)?;
        if let Type::Struct(fields) = &resolved {
            if fields.len() == 2 && fields[0].name == "ptr" && fields[1].name == "len" {
                let f0 = self.resolve_type(&fields[0].ty)?;
                let f1 = self.resolve_type(&fields[1].ty)?;
                if matches!(f0, Type::Pointer { .. }) && matches!(f1, Type::USize) {
                    return Ok(true);
                }
            }
            if fields.len() == 3
                && fields[0].name == "ptr"
                && fields[1].name == "len"
                && fields[2].name == "info"
            {
                let f0 = self.resolve_type(&fields[0].ty)?;
                let f1 = self.resolve_type(&fields[1].ty)?;
                let f2 = self.resolve_type(&fields[2].ty)?;
                if matches!(f0, Type::Pointer { element, .. } if *element == Type::Opaque)
                    && matches!(f1, Type::USize)
                    && matches!(f2, Type::Pointer { .. })
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn slice_element_type(&self, ty: &Type) -> Result<Type, String> {
        let resolved = self.resolve_type(ty)?;
        if let Type::Struct(fields) = &resolved {
            if fields.len() == 2 && fields[0].name == "ptr" {
                let pointer = self.resolve_type(&fields[0].ty)?;
                if let Type::Pointer { element, .. } = pointer {
                    return Ok(*element);
                }
            }
        }
        Err(format!("expected slice type, found {}", ty))
    }

    pub fn slice_pointer_type(&self, ty: &Type) -> Result<Type, String> {
        let resolved = self.resolve_type(ty)?;
        if let Type::Struct(fields) = &resolved {
            if fields.len() == 2 && fields[0].name == "ptr" {
                return self.resolve_type(&fields[0].ty);
            }
        }
        Err(format!("expected slice type, found {}", ty))
    }

    pub fn is_string_type(&self, ty: &Type) -> Result<bool, String> {
        let resolved = self.resolve_type(ty)?;
        if self.is_slice_type(&resolved)? {
            let elem = self.slice_element_type(&resolved)?;
            return Ok(self.resolve_type(&elem)? == Type::U8);
        }
        Ok(false)
    }

    pub fn is_record_type(&self, ty: &Type) -> Result<bool, String> {
        let resolved = self.resolve_type(ty)?;
        if let Type::Pointer { element, .. } = &resolved {
            let elem_resolved = self.resolve_type(element)?;
            if let Type::Struct(fields) = elem_resolved {
                if fields.len() == 3
                    && fields[0].name == "len"
                    && fields[1].name == "key"
                    && fields[2].name == "val"
                {
                    let f0 = self.resolve_type(&fields[0].ty)?;
                    let f1 = self.resolve_type(&fields[1].ty)?;
                    let f2 = self.resolve_type(&fields[2].ty)?;
                    if matches!(f0, Type::USize) {
                        if let Type::Pointer { element: key_elem, .. } = f1 {
                            if self.is_string_type(&key_elem)? && matches!(f2, Type::Pointer { .. }) {
                                return Ok(true);
                            }
                        }
                    }
                }
            }
        }
        Ok(false)
    }

    pub fn bool_type() -> Type {
        Type::Union(vec![
            Type::Symbol("false".to_string()),
            Type::Symbol("true".to_string()),
        ])
    }

    pub fn is_bool_type(&self, ty: &Type) -> Result<bool, String> {
        let resolved = self.resolve_type(ty)?;
        if let Type::Union(variants) = &resolved {
            if variants.len() == 2
                && variants.contains(&Type::Symbol("false".to_string()))
                && variants.contains(&Type::Symbol("true".to_string()))
            {
                return Ok(true);
            }
        }
        if matches!(&resolved, Type::Symbol(s) if s == "true" || s == "false") {
            return Ok(true);
        }
        Ok(false)
    }

    pub fn type_may_contain_error(&self, ty: &Type) -> Result<bool, String> {
        let resolved = self.resolve_type(ty)?;
        match &resolved {
            Type::Symbol(s) if s == "error" => Ok(true),
            Type::Tuple(elems) if !elems.is_empty() => {
                let first = self.resolve_type(&elems[0])?;
                if matches!(&first, Type::Symbol(s) if s == "error") {
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
            Type::Union(variants) => {
                for v in variants {
                    if self.type_may_contain_error(v)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    pub fn canonical_type_key(ty: &Type) -> String {
        Self::canonical_type_key_depth(ty, 0)
    }

    fn canonical_type_key_depth(ty: &Type, depth: usize) -> String {
        if depth > 32 {
            return "...".to_string();
        }
        match ty {
            Type::Opaque => "00_opaque".to_string(),
            Type::Inferred => "00_inferred".to_string(),
            Type::SelfType => "10_self".to_string(),
            Type::Never => "00_never".to_string(),
            Type::U8 => "02_u8".to_string(),
            Type::U16 => "03_u16".to_string(),
            Type::U32 => "04_u32".to_string(),
            Type::U64 => "05_u64".to_string(),
            Type::USize => "05a_usize".to_string(),
            Type::S8 => "05b_s8".to_string(),
            Type::S16 => "06_s16".to_string(),
            Type::S32 => "07_s32".to_string(),
            Type::S64 => "08_s64".to_string(),
            Type::SSize => "08a_ssize".to_string(),
            Type::Symbol(name) => format!("09_symbol_{}", name),
            Type::Alias(name) => format!("10_alias_{}", name),
            Type::Pointer { element, is_mut } => format!(
                "11_ptr_{}_{}",
                if *is_mut { "mut" } else { "const" },
                Self::canonical_type_key_depth(element, depth + 1)
            ),
            Type::Array { element, size } => {
                format!("13_arr_{}_{}", size, Self::canonical_type_key_depth(element, depth + 1))
            }
            Type::Struct(fields) => {
                let inner = fields
                    .iter()
                    .map(|f| format!("{}:{}", f.name, Self::canonical_type_key_depth(&f.ty, depth + 1)))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("14_struct_{{{}}}", inner)
            }
            Type::Tuple(elements) => {
                let inner = elements
                    .iter()
                    .map(|e| Self::canonical_type_key_depth(e, depth + 1))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("14_tuple_({})", inner)
            }
            Type::Function {
                captured,
                parameters,
                return_type,
                is_variadic,
            } => {
                let caps = captured
                    .iter()
                    .map(|c| format!("{}:{}", c.name, Self::canonical_type_key_depth(&c.ty, depth + 1)))
                    .collect::<Vec<_>>()
                    .join(",");
                let params = parameters
                    .iter()
                    .map(|p| Self::canonical_type_key_depth(p, depth + 1))
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    "15_fn_({})_({})_{}_{}",
                    caps,
                    params,
                    Self::canonical_type_key_depth(return_type, depth + 1),
                    is_variadic,
                )
            }
            Type::Union(variants) => {
                let inner = variants
                    .iter()
                    .map(|v| Self::canonical_type_key_depth(v, depth + 1))
                    .collect::<Vec<_>>()
                    .join("|");
                format!("16_union_{}", inner)
            }
            Type::Generic { name, type_arguments } => {
                let args = type_arguments
                    .iter()
                    .map(|a| Self::canonical_type_key_depth(a, depth + 1))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("17_generic_{}[{}]", name, args)
            }
        }
    }

    pub fn resolve_type(&self, ty: &Type) -> Result<Type, String> {
        let mut visited = HashSet::new();
        self.resolve_type_inner(ty, &mut visited, false)
    }

    pub(super) fn validate_user_type(&self, ty: &Type) -> Result<(), String> {
        match ty {
            Type::Alias(name) => {
                if self.scope.lookup_type_alias(name).is_none() {
                    return Err(format!(
                        "{}: error: unknown type '{}'",
                        self.current_file_path, name
                    ));
                }
                Ok(())
            }
            Type::Generic { name, type_arguments } => {
                if self.scope.lookup_type_alias(name).is_none() {
                    return Err(format!(
                        "{}: error: unknown type '{}'",
                        self.current_file_path, name
                    ));
                }
                for arg in type_arguments {
                    self.validate_user_type(arg)?;
                }
                Ok(())
            }
            Type::Pointer { element, .. } => self.validate_user_type(element),
            Type::Array { element, .. } => self.validate_user_type(element),
            Type::Union(variants) => {
                for v in variants {
                    self.validate_user_type(v)?;
                }
                Ok(())
            }
            Type::Struct(fields) => {
                for f in fields {
                    self.validate_user_type(&f.ty)?;
                }
                Ok(())
            }
            Type::Tuple(elements) => {
                for e in elements {
                    self.validate_user_type(e)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(super) fn resolve_type_inner(
        &self,
        ty: &Type,
        visited: &mut HashSet<String>,
        indirect: bool,
    ) -> Result<Type, String> {
        match ty {
            Type::Alias(name) => {
                if indirect {
                    return Ok(Type::Alias(name.clone()));
                }
                if !visited.insert(name.clone()) {
                    return Err(format!(
                        "{}: error: recursive type alias '{}' has an infinitely-sized by-value cycle",
                        self.current_file_path, name
                    ));
                }
                let target = self
                    .scope
                    .lookup_type_alias(name)
                    .map(|a| &a.target)
                    .or_else(|| self.scope.home_type_aliases.get(name).map(|p| &p.item.target))
                    .ok_or_else(|| {
                        format!("{}: error: unknown type '{}'", self.current_file_path, name)
                    })?;
                let resolved = self.resolve_type_inner(target, visited, indirect)?;
                visited.remove(name);
                Ok(resolved)
            }
            Type::Generic { name, type_arguments } => {
                let alias = self
                    .scope
                    .lookup_type_alias(name)
                    .or_else(|| self.scope.home_type_aliases.get(name).map(|p| &p.item))
                    .ok_or_else(|| {
                        format!("{}: error: unknown type '{}'", self.current_file_path, name)
                    })?
                    .clone();
                if alias.type_parameters.len() != type_arguments.len() {
                    return Err(format!(
                        "{}: error: generic type '{}' expects {} type arguments, found {}",
                        self.current_file_path,
                        name,
                        alias.type_parameters.len(),
                        type_arguments.len()
                    ));
                }
                let mut subs = HashMap::new();
                for (tp, ta) in alias.type_parameters.iter().zip(type_arguments.iter()) {
                    let resolved_ta = self.resolve_type_inner(ta, visited, false)?;
                    subs.insert(tp.clone(), resolved_ta);
                }
                let instantiated = crate::sema::checker::substitute_type_ast(&alias.target, &subs);
                self.resolve_type_inner(&instantiated, visited, indirect)
            }
            Type::Struct(fields) => {
                let resolved_fields = fields
                    .iter()
                    .map(|f| {
                        Ok(StructFieldType {
                            name: f.name.clone(),
                            ty: self.resolve_type_inner(&f.ty, visited, indirect)?,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(Type::Struct(resolved_fields))
            }
            Type::Tuple(elements) => {
                let resolved_elements = elements
                    .iter()
                    .map(|e| self.resolve_type_inner(e, visited, indirect))
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(Type::Tuple(resolved_elements))
            }
            Type::Pointer { element, is_mut } => Ok(Type::Pointer {
                element: Box::new(self.resolve_type_inner(element, visited, true)?),
                is_mut: *is_mut,
            }),
            Type::Array { element, size } => Ok(Type::Array {
                element: Box::new(self.resolve_type_inner(element, visited, indirect)?),
                size: *size,
            }),
            Type::Function {
                captured,
                parameters,
                return_type,
                is_variadic,
            } => {
                let caps = captured
                    .iter()
                    .map(|c| {
                        Ok(crate::syntax::Parameter {
                            name: c.name.clone(),
                            ty: self.resolve_type_inner(&c.ty, visited, true)?,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let params = parameters
                    .iter()
                    .map(|p| self.resolve_type_inner(p, visited, true))
                    .collect::<Result<Vec<_>, _>>()?;
                let ret = self.resolve_type_inner(return_type, visited, true)?;
                Ok(Type::Function {
                    captured: caps,
                    parameters: params,
                    return_type: Box::new(ret),
                    is_variadic: *is_variadic,
                })
            }
            Type::Union(variants) => {
                let mut flat = Vec::new();
                for v in variants {
                    let resolved = self.resolve_type_inner(v, visited, false)?;
                    if let Type::Union(inner) = resolved {
                        flat.extend(inner);
                    } else {
                        flat.push(resolved);
                    }
                }

                let mut unique: Vec<Type> = Vec::new();
                for v in flat {
                    if !unique.contains(&v) {
                        unique.push(v);
                    }
                }

                if unique.len() > 256 {
                    return Err(format!(
                        "{}: error: sum type exceeds maximum of 256 variants (found {})",
                        self.current_file_path,
                        unique.len()
                    ));
                }

                unique
                    .sort_by(|a, b| Self::canonical_type_key(a).cmp(&Self::canonical_type_key(b)));

                if unique.len() == 1 {
                    Ok(unique.into_iter().next().unwrap())
                } else {
                    Ok(Type::Union(unique))
                }
            }
            concrete => Ok(concrete.clone()),
        }
    }

    pub fn display_type(&self, ty: &Type) -> String {
        self.display_type_inner(ty, 0)
    }

    fn format_alias_name(&self, name: &str) -> String {
        name.to_string()
    }

    fn alias_candidates(&self) -> Vec<(String, bool, Type)> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let iter = self
            .scope
            .type_aliases
            .values()
            .chain(self.scope.home_type_aliases.values());
        for prov in iter {
            let alias = &prov.item;
            if !seen.insert(alias.name.clone()) {
                continue;
            }
            if let Ok(resolved) = self.resolve_type(&alias.target) {
                out.push((alias.name.clone(), alias.is_pub, resolved));
            }
        }
        out.sort_by(|(na, pa, _), (nb, pb, _)| {
            let score = |name: &str, is_pub: bool| -> (u8, u8, u8, usize) {
                let is_handwritten = if !name.contains("__") { 0 } else { 1 };
                let pub_rank = if is_pub { 0 } else { 1 };
                let pref = match name {
                    "String" | "Bool" | "IoError" | "Impl" | "Record" | "SourceLocation" => 0,
                    _ => 1,
                };
                (is_handwritten, pub_rank, pref, name.len())
            };
            score(na, *pa)
                .cmp(&score(nb, *pb))
                .then_with(|| na.cmp(nb))
        });
        out
    }

    fn match_composite_alias(&self, ty: &Type) -> Option<String> {
        let resolved_ty = self.resolve_type(ty).unwrap_or_else(|_| ty.clone());
        if !matches!(
            resolved_ty,
            Type::Struct(_)
                | Type::Union(_)
                | Type::Pointer { .. }
                | Type::Tuple(_)
                | Type::Array { .. }
                | Type::Function { .. }
        ) {
            return None;
        }
        let empty_aliases = HashMap::new();
        for (name, _, resolved) in self.alias_candidates() {
            if Self::types_equivalent_with_aliases(&resolved_ty, &resolved, &empty_aliases) {
                return Some(self.format_alias_name(&name));
            }
        }
        None
    }

    fn display_type_inner(&self, ty: &Type, depth: usize) -> String {
        if depth > 8 {
            return format!("{}", ty);
        }
        match ty {
            Type::Alias(name) => self.format_alias_name(name),
            Type::Pointer { element, is_mut } => {
                if let Some(name) = self.match_composite_alias(ty) {
                    return name;
                }
                let inner = self.display_type_inner(element, depth + 1);
                if *is_mut {
                    format!("{}.&mut", inner)
                } else {
                    format!("{}.&", inner)
                }
            }
            Type::Array { element, size } => {
                if let Some(name) = self.match_composite_alias(ty) {
                    return name;
                }
                format!("[{}]{}", size, self.display_type_inner(element, depth + 1))
            }
            Type::Tuple(elements) => {
                if let Some(name) = self.match_composite_alias(ty) {
                    return name;
                }
                if elements.is_empty() {
                    return "()".to_string();
                }
                if elements.len() == 1 {
                    return format!("({},)", self.display_type_inner(&elements[0], depth + 1));
                }
                let inner = elements
                    .iter()
                    .map(|e| self.display_type_inner(e, depth + 1))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({})", inner)
            }
            Type::Struct(fields) => {
                if let Some(name) = self.match_composite_alias(ty) {
                    return name;
                }
                let inner = fields
                    .iter()
                    .map(|f| format!("{} {}", f.name, self.display_type_inner(&f.ty, depth + 1)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{{ {} }}", inner)
            }
            Type::Function {
                captured,
                parameters,
                return_type,
                is_variadic,
            } => {
                if let Some(name) = self.match_composite_alias(ty) {
                    return name;
                }
                let mut parts = Vec::new();
                for c in captured {
                    parts.push(format!("{} {}", c.name, self.display_type_inner(&c.ty, depth + 1)));
                }
                for p in parameters {
                    parts.push(self.display_type_inner(p, depth + 1));
                }
                if *is_variadic {
                    parts.push("...".to_string());
                }
                format!(
                    "fun({}) {}",
                    parts.join(", "),
                    self.display_type_inner(return_type, depth + 1)
                )
            }
            Type::Union(variants) => {
                if let Some(name) = self.match_composite_alias(ty) {
                    return name;
                }
                let mut remaining = variants.clone();
                let mut folded_names: Vec<String> = Vec::new();

                let mut union_aliases: Vec<(String, Vec<Type>)> = self
                    .alias_candidates()
                    .into_iter()
                    .filter_map(|(name, _, resolved)| match resolved {
                        Type::Union(vars) if vars.len() >= 2 => Some((name, vars)),
                        _ => None,
                    })
                    .collect();
                union_aliases.sort_by(|(na, va), (nb, vb)| {
                    vb.len()
                        .cmp(&va.len())
                        .then_with(|| na.contains("__").cmp(&nb.contains("__")))
                });

                let empty_aliases = HashMap::new();
                for (alias_name, alias_vars) in union_aliases {
                    if alias_vars.iter().all(|av| {
                        remaining.iter().any(|rv| {
                            let res_rv = self.resolve_type(rv).unwrap_or_else(|_| rv.clone());
                            Self::types_equivalent_with_aliases(av, &res_rv, &empty_aliases)
                        })
                    }) {
                        remaining.retain(|rv| {
                            let res_rv = self.resolve_type(rv).unwrap_or_else(|_| rv.clone());
                            !alias_vars.iter().any(|av| {
                                Self::types_equivalent_with_aliases(av, &res_rv, &empty_aliases)
                            })
                        });
                        folded_names.push(self.format_alias_name(&alias_name));
                    }
                }

                let mut parts: Vec<String> = remaining
                    .iter()
                    .map(|v| self.display_type_inner(v, depth + 1))
                    .collect();
                parts.extend(folded_names);
                parts.join(" or ")
            }
            _ => format!("{}", ty),
        }
    }

    pub fn unify_to_sum_type(&self, types: &[Type]) -> Result<Type, String> {
        if types.is_empty() {
            return Ok(Type::Symbol("none".to_string()));
        }

        let mut flattened = Vec::new();
        for t in types {
            let resolved = self.resolve_type(t)?;
            match resolved {
                Type::Union(variants) => {
                    for v in variants {
                        flattened.push(self.resolve_type(&v)?);
                    }
                }
                other => flattened.push(other),
            }
        }

        let mut unique: Vec<Type> = Vec::new();
        for t in flattened {
            if !unique.iter().any(|u| u == &t) {
                unique.push(t);
            }
        }

        let mut non_never: Vec<Type> = unique.into_iter().filter(|t| *t != Type::Never).collect();
        if non_never.is_empty() {
            return Ok(Type::Never);
        }

        if non_never.len() == 1 {
            return Ok(non_never.remove(0));
        }

        non_never.sort_by_key(Self::canonical_type_key);
        Ok(Type::Union(non_never))
    }

    pub fn are_types_compatible(&self, provided: &Type, expected: &Type) -> Result<bool, String> {
        let res_prov = self.resolve_type(provided)?;
        let res_exp = self.resolve_type(expected)?;
        Ok(Self::types_compatible_with_aliases(
            &res_prov,
            &res_exp,
            &self.alias_targets(),
        ))
    }

    pub fn types_compatible(provided: &Type, expected: &Type) -> bool {
        Self::types_compatible_with_aliases(provided, expected, &HashMap::new())
    }

    pub(super) fn alias_targets(&self) -> HashMap<String, Type> {
        let mut map: HashMap<String, Type> = self.scope
            .type_aliases
            .iter()
            .map(|(name, provenance)| (name.clone(), provenance.item.target.clone()))
            .collect();
        for (name, provenance) in &self.scope.home_type_aliases {
            map.entry(name.clone()).or_insert_with(|| provenance.item.target.clone());
        }
        map
    }

    pub fn types_equivalent_with_aliases(
        t1: &Type,
        t2: &Type,
        aliases: &HashMap<String, Type>,
    ) -> bool {
        Self::types_equivalent_with_self(t1, t2, aliases, None, None)
    }

    pub fn types_equivalent_with_self(
        t1: &Type,
        t2: &Type,
        aliases: &HashMap<String, Type>,
        self_t1: Option<&Type>,
        self_t2: Option<&Type>,
    ) -> bool {
        fn equivalent<'a>(
            t1: &'a Type,
            t2: &'a Type,
            aliases: &'a HashMap<String, Type>,
            visited: &mut HashSet<(Type, Type)>,
            self_t1: Option<&'a Type>,
            self_t2: Option<&'a Type>,
        ) -> bool {
            let t1 = if matches!(t1, Type::SelfType) {
                self_t1.unwrap_or(t1)
            } else {
                t1
            };
            let t2 = if matches!(t2, Type::SelfType) {
                self_t2.unwrap_or(t2)
            } else {
                t2
            };
            if t1 == t2 {
                return true;
            }
            if t1 == &Type::Inferred || t2 == &Type::Inferred {
                return true;
            }
            if t1 == &Type::Never || t2 == &Type::Never {
                return false;
            }
            let pair = (t1.clone(), t2.clone());
            if !visited.insert(pair) {
                return true;
            }

            match (t1, t2) {
                (Type::Alias(left), Type::Alias(right)) => {
                    if left == right {
                        true
                    } else {
                        match (aliases.get(left), aliases.get(right)) {
                            (Some(l_ty), Some(r_ty)) => equivalent(l_ty, r_ty, aliases, visited, self_t1, self_t2),
                            (Some(l_ty), None) => equivalent(l_ty, t2, aliases, visited, self_t1, self_t2),
                            (None, Some(r_ty)) => equivalent(t1, r_ty, aliases, visited, self_t1, self_t2),
                            (None, None) => false,
                        }
                    }
                }
                (Type::Alias(name), other) => {
                    aliases.get(name).is_some_and(|target| equivalent(target, other, aliases, visited, self_t1, self_t2))
                }
                (other, Type::Alias(name)) => {
                    aliases.get(name).is_some_and(|target| equivalent(other, target, aliases, visited, self_t1, self_t2))
                }
                (Type::Pointer { element: e1, is_mut: m1 }, Type::Pointer { element: e2, is_mut: m2 }) => {
                    m1 == m2 && equivalent(e1, e2, aliases, visited, self_t1, self_t2)
                }
                (Type::Array { element: e1, size: s1 }, Type::Array { element: e2, size: s2 }) => {
                    s1 == s2 && equivalent(e1, e2, aliases, visited, self_t1, self_t2)
                }
                (Type::Struct(f1), Type::Struct(f2)) => {
                    f1.len() == f2.len()
                        && f1.iter().zip(f2.iter()).all(|(a, b)| a.name == b.name && equivalent(&a.ty, &b.ty, aliases, visited, self_t1, self_t2))
                }
                (Type::Tuple(elems1), Type::Tuple(elems2)) => {
                    elems1.len() == elems2.len()
                        && elems1.iter().zip(elems2.iter()).all(|(a, b)| equivalent(a, b, aliases, visited, self_t1, self_t2))
                }
                (Type::Function { captured: c1, parameters: p1, return_type: r1, is_variadic: v1 },
                 Type::Function { captured: c2, parameters: p2, return_type: r2, is_variadic: v2 }) => {
                    v1 == v2
                        && c1.len() == c2.len()
                        && c1.iter().zip(c2.iter()).all(|(a, b)| a.name == b.name && equivalent(&a.ty, &b.ty, aliases, visited, self_t1, self_t2))
                        && p1.len() == p2.len()
                        && p1.iter().zip(p2.iter()).all(|(a, b)| equivalent(a, b, aliases, visited, self_t1, self_t2))
                        && equivalent(r1, r2, aliases, visited, self_t1, self_t2)
                }
                (Type::Union(u1), Type::Union(u2)) => {
                    let next_s1 = self_t1.or(Some(t1));
                    let next_s2 = self_t2.or(Some(t2));
                    u1.len() == u2.len()
                        && u1.iter().all(|v1| u2.iter().any(|v2| equivalent(v1, v2, aliases, visited, next_s1, next_s2)))
                        && u2.iter().all(|v2| u1.iter().any(|v1| equivalent(v1, v2, aliases, visited, next_s1, next_s2)))
                }
                _ => false,
            }
        }

        let mut visited = HashSet::new();
        equivalent(t1, t2, aliases, &mut visited, self_t1, self_t2)
    }

    pub fn resolve_alias_root<'b>(mut ty: &'b Type, aliases: &'b HashMap<String, Type>) -> &'b Type {
        let mut visited = HashSet::new();
        while let Type::Alias(name) = ty {
            if !visited.insert(name.as_str()) {
                break;
            }
            if let Some(target) = aliases.get(name) {
                ty = target;
            } else {
                break;
            }
        }
        ty
    }

    pub fn is_slice_type_with_aliases<'b>(ty: &'b Type, aliases: &'b HashMap<String, Type>) -> bool {
        let resolved = Self::resolve_alias_root(ty, aliases);
        match resolved {
            Type::Struct(fields) => {
                if fields.len() == 2 && fields[0].name == "ptr" && fields[1].name == "len" {
                    let f0 = Self::resolve_alias_root(&fields[0].ty, aliases);
                    let f1 = Self::resolve_alias_root(&fields[1].ty, aliases);
                    if matches!(f0, Type::Pointer { .. }) && matches!(f1, Type::USize) {
                        return true;
                    }
                }
                if fields.len() == 3
                    && fields[0].name == "ptr"
                    && fields[1].name == "len"
                    && fields[2].name == "info"
                {
                    let f0 = Self::resolve_alias_root(&fields[0].ty, aliases);
                    let f1 = Self::resolve_alias_root(&fields[1].ty, aliases);
                    let f2 = Self::resolve_alias_root(&fields[2].ty, aliases);
                    if matches!(f0, Type::Pointer { element, .. } if **element == Type::Opaque)
                        && matches!(f1, Type::USize)
                        && matches!(f2, Type::Pointer { .. })
                    {
                        return true;
                    }
                }
                false
            }
            _ => false,
        }
    }

    pub fn slice_element_type_with_aliases<'b>(
        ty: &'b Type,
        aliases: &'b HashMap<String, Type>,
    ) -> Option<&'b Type> {
        let resolved = Self::resolve_alias_root(ty, aliases);
        match resolved {
            Type::Struct(fields) => {
                if fields.len() == 3 && fields[0].name == "ptr" && fields[2].name == "info" {
                    let f0 = Self::resolve_alias_root(&fields[0].ty, aliases);
                    if matches!(f0, Type::Pointer { element, .. } if **element == Type::Opaque) {
                        return Some(&Type::Opaque);
                    }
                }
                if fields.len() == 2 && fields[0].name == "ptr" {
                    let f0 = Self::resolve_alias_root(&fields[0].ty, aliases);
                    if let Type::Pointer { element, .. } = f0 {
                        return Some(element.as_ref());
                    }
                }
                None
            }
            _ => None,
        }
    }

    pub fn is_string_type_with_aliases<'b>(ty: &'b Type, aliases: &'b HashMap<String, Type>) -> bool {
        if Self::is_slice_type_with_aliases(ty, aliases) {
            if let Some(elem) = Self::slice_element_type_with_aliases(ty, aliases) {
                return *Self::resolve_alias_root(elem, aliases) == Type::U8;
            }
        }
        false
    }

    pub fn is_array_to_slice_compatible<'b>(
        provided: &'b Type,
        expected: &'b Type,
        aliases: &'b HashMap<String, Type>,
    ) -> bool {
        Self::is_array_to_slice_compatible_with_self(provided, expected, aliases, None, None)
    }

    pub(super) fn is_array_to_slice_compatible_with_self<'b>(
        provided: &'b Type,
        expected: &'b Type,
        aliases: &'b HashMap<String, Type>,
        self_p: Option<&'b Type>,
        self_e: Option<&'b Type>,
    ) -> bool {
        if !Self::is_slice_type_with_aliases(expected, aliases) {
            return false;
        }
        let target_elem = match Self::slice_element_type_with_aliases(expected, aliases) {
            Some(elem) => {
                if matches!(elem, Type::SelfType) {
                    self_e.unwrap_or(elem)
                } else {
                    elem
                }
            }
            None => return false,
        };
        let resolved_provided = Self::resolve_alias_root(provided, aliases);
        match resolved_provided {
            Type::Array { element, .. } => {
                Self::types_compatible_with_self(element, target_elem, aliases, self_p, self_e)
            }
            Type::Tuple(elems) => {
                if elems.is_empty() {
                    return false;
                }
                elems.iter().all(|elem| {
                    Self::types_compatible_with_self(elem, target_elem, aliases, self_p, self_e)
                })
            }
            _ => false,
        }
    }

    pub fn is_array_to_slice_castable<'b>(
        provided: &'b Type,
        expected: &'b Type,
        aliases: &'b HashMap<String, Type>,
    ) -> bool {
        Self::is_array_to_slice_castable_with_self(provided, expected, aliases, None, None)
    }

    pub(super) fn is_array_to_slice_castable_with_self<'b>(
        provided: &'b Type,
        expected: &'b Type,
        aliases: &'b HashMap<String, Type>,
        self_p: Option<&'b Type>,
        self_e: Option<&'b Type>,
    ) -> bool {
        if !Self::is_slice_type_with_aliases(expected, aliases) {
            return false;
        }
        let target_elem = match Self::slice_element_type_with_aliases(expected, aliases) {
            Some(elem) => {
                if matches!(elem, Type::SelfType) {
                    self_e.unwrap_or(elem)
                } else {
                    elem
                }
            }
            None => return false,
        };
        let resolved_provided = Self::resolve_alias_root(provided, aliases);
        match resolved_provided {
            Type::Array { element, .. } => {
                Self::is_supported_cast_with_self(element, target_elem, aliases, self_p, self_e)
            }
            Type::Tuple(elems) => {
                if elems.is_empty() {
                    return false;
                }
                elems.iter().all(|elem| {
                    Self::is_supported_cast_with_self(elem, target_elem, aliases, self_p, self_e)
                })
            }
            _ => false,
        }
    }

    pub fn is_symbol_to_string_compatible<'b>(
        provided: &'b Type,
        expected: &'b Type,
        aliases: &'b HashMap<String, Type>,
    ) -> bool {
        let resolved_provided = Self::resolve_alias_root(provided, aliases);
        if !matches!(resolved_provided, Type::Symbol(_)) {
            return false;
        }
        Self::is_string_type_with_aliases(expected, aliases)
    }

    pub fn record_value_type_with_aliases<'b>(
        ty: &'b Type,
        aliases: &'b HashMap<String, Type>,
    ) -> Option<&'b Type> {
        let resolved = Self::resolve_alias_root(ty, aliases);
        if let Type::Pointer { element, .. } = resolved {
            let elem_resolved = Self::resolve_alias_root(element, aliases);
            if let Type::Struct(fields) = elem_resolved {
                if fields.len() == 3
                    && fields[0].name == "len"
                    && fields[1].name == "key"
                    && fields[2].name == "val"
                {
                    let f0 = Self::resolve_alias_root(&fields[0].ty, aliases);
                    let f1 = Self::resolve_alias_root(&fields[1].ty, aliases);
                    let f2 = Self::resolve_alias_root(&fields[2].ty, aliases);
                    if matches!(f0, Type::USize) {
                        if let Type::Pointer { element: key_elem, .. } = f1 {
                            if Self::is_string_type_with_aliases(key_elem, aliases) {
                                if let Type::Pointer { element: val_elem, .. } = f2 {
                                    return Some(val_elem.as_ref());
                                }
                            }
                        }
                    }
                }
            }
        }
        None
    }

    pub fn is_box_type_with_aliases(ty: &Type, aliases: &HashMap<String, Type>) -> bool {
        let mut current = ty;
        let mut depth = 0;
        while let Type::Alias(name) = current {
            if depth > 16 {
                return false;
            }
            depth += 1;
            if let Some(target) = aliases.get(name) {
                current = target;
            } else {
                return false;
            }
        }
        matches!(
            current,
            Type::Struct(fields)
                if fields.len() == 2 && fields[0].name == "data" && fields[1].name == "info"
        )
    }

    pub fn is_new_slice_type_with_aliases(ty: &Type, aliases: &HashMap<String, Type>) -> bool {
        let mut current = ty;
        let mut depth = 0;
        while let Type::Alias(name) = current {
            if depth > 16 {
                return false;
            }
            depth += 1;
            if let Some(target) = aliases.get(name) {
                current = target;
            } else {
                return false;
            }
        }
        matches!(
            current,
            Type::Struct(fields)
                if fields.len() == 3
                    && fields[0].name == "ptr"
                    && fields[1].name == "len"
                    && fields[2].name == "info"
        )
    }

    pub fn is_record_type_with_aliases<'b>(ty: &'b Type, aliases: &'b HashMap<String, Type>) -> bool {
        Self::record_value_type_with_aliases(ty, aliases).is_some()
    }

    pub fn is_struct_to_record_castable<'b>(
        source: &'b Type,
        target: &'b Type,
        aliases: &'b HashMap<String, Type>,
    ) -> bool {
        Self::is_struct_to_record_castable_with_self(source, target, aliases, None, None)
    }

    pub(super) fn is_struct_to_record_castable_with_self<'b>(
        source: &'b Type,
        target: &'b Type,
        aliases: &'b HashMap<String, Type>,
        self_s: Option<&'b Type>,
        self_t: Option<&'b Type>,
    ) -> bool {
        let Some(val_ty) = Self::record_value_type_with_aliases(target, aliases) else {
            return false;
        };
        let resolved_val = if matches!(val_ty, Type::SelfType) {
            self_t.unwrap_or(val_ty)
        } else {
            val_ty
        };
        let resolved_source = Self::resolve_alias_root(source, aliases);
        if let Type::Struct(fields) = resolved_source {
            fields.iter().all(|f| {
                Self::is_supported_cast_with_self(&f.ty, resolved_val, aliases, self_s, self_t)
            })
        } else {
            false
        }
    }

    pub fn is_struct_to_record_compatible<'b>(
        provided: &'b Type,
        expected: &'b Type,
        aliases: &'b HashMap<String, Type>,
    ) -> bool {
        Self::is_struct_to_record_castable(provided, expected, aliases)
    }

    pub(super) fn is_struct_to_record_compatible_with_self<'b>(
        provided: &'b Type,
        expected: &'b Type,
        aliases: &'b HashMap<String, Type>,
        self_p: Option<&'b Type>,
        self_e: Option<&'b Type>,
    ) -> bool {
        Self::is_struct_to_record_castable_with_self(provided, expected, aliases, self_p, self_e)
    }

    pub fn types_compatible_with_aliases(
        provided: &Type,
        expected: &Type,
        aliases: &HashMap<String, Type>,
    ) -> bool {
        Self::types_compatible_with_self(provided, expected, aliases, None, None)
    }

    pub(super) fn types_compatible_with_self(
        provided: &Type,
        expected: &Type,
        aliases: &HashMap<String, Type>,
        self_p: Option<&Type>,
        self_e: Option<&Type>,
    ) -> bool {
        fn compatible<'a>(
            provided: &'a Type,
            expected: &'a Type,
            aliases: &'a HashMap<String, Type>,
            visited: &mut HashSet<(Type, Type)>,
            self_p: Option<&'a Type>,
            self_e: Option<&'a Type>,
        ) -> bool {
            let provided = if matches!(provided, Type::SelfType) {
                self_p.unwrap_or(provided)
            } else {
                provided
            };
            let expected = if matches!(expected, Type::SelfType) {
                self_e.unwrap_or(expected)
            } else {
                expected
            };
            if provided == expected {
                return true;
            }

            if provided == &Type::Inferred || expected == &Type::Inferred {
                return true;
            }

            if provided == &Type::Never {
                return true;
            }

            if matches!(provided, Type::Alias(_)) || matches!(expected, Type::Alias(_)) {
                let pair = (provided.clone(), expected.clone());
                if !visited.insert(pair.clone()) {
                    return true;
                }
                let result = match (provided, expected) {
                    (Type::Alias(left), Type::Alias(right)) => {
                        if left == right {
                            true
                        } else {
                            match (aliases.get(left), aliases.get(right)) {
                                (Some(left_type), Some(right_type)) => {
                                    compatible(left_type, right_type, aliases, visited, self_p, self_e)
                                }
                                (Some(left_type), None) => {
                                    compatible(left_type, expected, aliases, visited, self_p, self_e)
                                }
                                (None, Some(right_type)) => {
                                    compatible(provided, right_type, aliases, visited, self_p, self_e)
                                }
                                (None, None) => false,
                            }
                        }
                    }
                    (Type::Alias(name), other) => aliases
                        .get(name)
                        .is_some_and(|alias_type| compatible(alias_type, other, aliases, visited, self_p, self_e)),
                    (other, Type::Alias(name)) => aliases
                        .get(name)
                        .is_some_and(|alias_type| compatible(other, alias_type, aliases, visited, self_p, self_e)),
                    _ => unreachable!(),
                };
                visited.remove(&pair);
                return result;
            }

            if let Type::Union(provided_vars) = provided {
                if !matches!(expected, Type::Union(_)) {
                    let next_sp = self_p.or(Some(provided));
                    return provided_vars
                        .iter()
                        .all(|variant| compatible(variant, expected, aliases, visited, next_sp, self_e));
                }
            }

            if let Type::Union(expected_vars) = expected {
                let next_se = self_e.or(Some(expected));
                let next_sp = match provided {
                    Type::Union(_) => self_p.or(Some(provided)),
                    _ => self_p,
                };
                let provided_vars = match provided {
                    Type::Union(variants) => variants.as_slice(),
                    variant => std::slice::from_ref(variant),
                };
                return provided_vars.iter().all(|variant| {
                    let exact_count = expected_vars
                        .iter()
                        .filter(|target| Checker::types_equivalent_with_self(variant, target, aliases, next_sp, next_se))
                        .count();
                    if exact_count == 1 {
                        return true;
                    }
                    expected_vars
                        .iter()
                        .filter(|target| compatible(variant, target, aliases, visited, next_sp, next_se))
                        .count()
                        == 1
                });
            }

            if Checker::is_slice_type_with_aliases(provided, aliases)
                && Checker::is_slice_type_with_aliases(expected, aliases)
            {
                if let (Some(e1), Some(e2)) = (
                    Checker::slice_element_type_with_aliases(provided, aliases),
                    Checker::slice_element_type_with_aliases(expected, aliases),
                ) {
                    if compatible(e1, e2, aliases, visited, self_p, self_e) {
                        return true;
                    }
                }
            }

            if Checker::is_array_to_slice_compatible_with_self(provided, expected, aliases, self_p, self_e) {
                return true;
            }

            if Checker::is_symbol_to_string_compatible(provided, expected, aliases) {
                return true;
            }

            if Checker::is_box_type_with_aliases(expected, aliases)
                && !matches!(provided, Type::Never | Type::Opaque | Type::Inferred)
                && !Checker::is_box_type_with_aliases(provided, aliases)
            {
                return true;
            }
            if Checker::is_new_slice_type_with_aliases(expected, aliases) {
                if let Type::Array { .. } = provided {
                    return true;
                }
            }
            if Checker::is_struct_to_record_compatible_with_self(provided, expected, aliases, self_p, self_e) {
                return true;
            }

            match (provided, expected) {
                (Type::Struct(fields1), Type::Struct(fields2)) => {
                    if fields1.len() != fields2.len() {
                        return false;
                    }
                    for (f1, f2) in fields1.iter().zip(fields2.iter()) {
                        if f1.name != f2.name || !compatible(&f1.ty, &f2.ty, aliases, visited, self_p, self_e) {
                            return false;
                        }
                    }
                    true
                }
                (Type::Tuple(elems1), Type::Tuple(elems2)) => {
                    if elems1.len() != elems2.len() {
                        return false;
                    }
                    for (e1, e2) in elems1.iter().zip(elems2.iter()) {
                        if !compatible(e1, e2, aliases, visited, self_p, self_e) {
                            return false;
                        }
                    }
                    true
                }
                (
                    Type::Pointer {
                        element: e1,
                        is_mut: m1,
                    },
                    Type::Pointer {
                        element: e2,
                        is_mut: m2,
                    },
                ) => {
                    if *m2 && !*m1 {
                        return false;
                    }
                    if **e2 == Type::Opaque {
                        return true;
                    }
                    Checker::types_equivalent_with_self(e1, e2, aliases, self_p, self_e)
                }
                (
                    Type::Array {
                        element: e1,
                        size: s1,
                    },
                    Type::Array {
                        element: e2,
                        size: s2,
                    },
                ) => s1 == s2 && compatible(e1, e2, aliases, visited, self_p, self_e),
                (
                    Type::Function {
                        captured: c1,
                        parameters: p1,
                        return_type: r1,
                        is_variadic: v1,
                    },
                    Type::Function {
                        captured: c2,
                        parameters: p2,
                        return_type: r2,
                        is_variadic: v2,
                    },
                ) => {
                    *v1 == *v2
                        && c1.len() == c2.len()
                        && c1.iter().zip(c2.iter()).all(|(a, b)| a.name == b.name && compatible(&a.ty, &b.ty, aliases, visited, self_p, self_e))
                        && p1.len() == p2.len()
                        && p1
                            .iter()
                            .zip(p2.iter())
                            .all(|(a, b)| compatible(a, b, aliases, visited, self_p, self_e))
                        && compatible(r1, r2, aliases, visited, self_p, self_e)
                }
                _ => {
                    if Checker::is_lossless_integer_widening(provided, expected) {
                        return true;
                    }
                    false
                }
            }
        }

        compatible(provided, expected, aliases, &mut HashSet::new(), self_p, self_e)
    }

    pub fn is_integer_type(ty: &Type) -> bool {
        matches!(
            ty,
            Type::S8
                | Type::S16
                | Type::S32
                | Type::S64
                | Type::SSize
                | Type::U8
                | Type::U16
                | Type::U32
                | Type::U64
                | Type::USize
        )
    }

    pub fn is_signed_integer_type(ty: &Type) -> bool {
        matches!(ty, Type::S8 | Type::S16 | Type::S32 | Type::S64 | Type::SSize)
    }

    pub fn is_unsigned_integer_type(ty: &Type) -> bool {
        matches!(ty, Type::U8 | Type::U16 | Type::U32 | Type::U64 | Type::USize)
    }

    pub fn integer_bit_width(ty: &Type) -> Option<u32> {
        match ty {
            Type::S8 | Type::U8 => Some(8),
            Type::S16 | Type::U16 => Some(16),
            Type::S32 | Type::U32 => Some(32),
            Type::S64 | Type::U64 | Type::USize | Type::SSize => Some(64),
            _ => None,
        }
    }

    pub fn is_lossless_integer_widening(source: &Type, target: &Type) -> bool {
        if !Self::is_integer_type(source) || !Self::is_integer_type(target) {
            return false;
        }
        let same_signedness = (Self::is_signed_integer_type(source) && Self::is_signed_integer_type(target))
            || (Self::is_unsigned_integer_type(source) && Self::is_unsigned_integer_type(target));
        if !same_signedness {
            return false;
        }
        match (Self::integer_bit_width(source), Self::integer_bit_width(target)) {
            (Some(s_bits), Some(t_bits)) => s_bits < t_bits,
            _ => false,
        }
    }

    pub fn is_supported_cast(source: &Type, target: &Type) -> bool {
        Self::is_supported_cast_with_aliases(source, target, &HashMap::new())
    }

    pub fn is_supported_cast_with_aliases(
        source: &Type,
        target: &Type,
        aliases: &HashMap<String, Type>,
    ) -> bool {
        Self::is_supported_cast_with_self(source, target, aliases, None, None)
    }

    pub fn is_supported_cast_with_self(
        source: &Type,
        target: &Type,
        aliases: &HashMap<String, Type>,
        self_s: Option<&Type>,
        self_t: Option<&Type>,
    ) -> bool {
        fn supported<'a>(
            source: &'a Type,
            target: &'a Type,
            aliases: &'a HashMap<String, Type>,
            visited: &mut HashSet<(Type, Type)>,
            self_s: Option<&'a Type>,
            self_t: Option<&'a Type>,
        ) -> bool {
            let source = if matches!(source, Type::SelfType) {
                self_s.unwrap_or(source)
            } else {
                source
            };
            let target = if matches!(target, Type::SelfType) {
                self_t.unwrap_or(target)
            } else {
                target
            };
            if source == target {
                return true;
            }

            if source == &Type::Never {
                return true;
            }

            if matches!(source, Type::Alias(_)) || matches!(target, Type::Alias(_)) {
                let pair = (source.clone(), target.clone());
                if !visited.insert(pair.clone()) {
                    return true;
                }
                let result = match (source, target) {
                    (Type::Alias(left), Type::Alias(right)) => {
                        match (aliases.get(left), aliases.get(right)) {
                            (Some(left_type), Some(right_type)) => {
                                supported(left_type, right_type, aliases, visited, self_s, self_t)
                            }
                            (Some(left_type), None) => {
                                supported(left_type, target, aliases, visited, self_s, self_t)
                            }
                            (None, Some(right_type)) => {
                                supported(source, right_type, aliases, visited, self_s, self_t)
                            }
                            (None, None) => false,
                        }
                    }
                    (Type::Alias(name), other) => aliases
                        .get(name)
                        .is_some_and(|alias_type| supported(alias_type, other, aliases, visited, self_s, self_t)),
                    (other, Type::Alias(name)) => aliases
                        .get(name)
                        .is_some_and(|alias_type| supported(other, alias_type, aliases, visited, self_s, self_t)),
                    _ => unreachable!(),
                };
                visited.remove(&pair);
                return result;
            }

            if let Type::Union(target_variants) = target {
                let next_st = self_t.or(Some(target));
                let next_ss = match source {
                    Type::Union(_) => self_s.or(Some(source)),
                    _ => self_s,
                };
                let source_variants = match source {
                    Type::Union(variants) => variants.as_slice(),
                    source => std::slice::from_ref(source),
                };
                return source_variants.iter().all(|source| {
                    target_variants.iter().any(|target| {
                        supported(source, target, aliases, visited, next_ss, next_st)
                    })
                });
            }

            if let Type::Union(variants) = source {
                let next_ss = self_s.or(Some(source));
                return variants
                    .iter()
                    .all(|variant| supported(variant, target, aliases, visited, next_ss, self_t));
            }

            if Checker::is_slice_type_with_aliases(source, aliases)
                && Checker::is_slice_type_with_aliases(target, aliases)
            {
                if let (Some(e1), Some(e2)) = (
                    Checker::slice_element_type_with_aliases(source, aliases),
                    Checker::slice_element_type_with_aliases(target, aliases),
                ) {
                    if supported(e1, e2, aliases, visited, self_s, self_t) {
                        return true;
                    }
                }
            }

            if Checker::is_array_to_slice_castable_with_self(source, target, aliases, self_s, self_t) {
                return true;
            }

            if Checker::is_symbol_to_string_compatible(source, target, aliases) {
                return true;
            }

            if Checker::is_box_type_with_aliases(target, aliases)
                && !matches!(source, Type::Never | Type::Opaque | Type::Inferred)
            {
                return true;
            }
            if Checker::is_new_slice_type_with_aliases(target, aliases) {
                if let Type::Array { .. } = source {
                    return true;
                }
            }
            if Checker::is_struct_to_record_castable_with_self(source, target, aliases, self_s, self_t) {
                return true;
            }

            match (source, target) {
                (Type::Struct(source_fields), Type::Struct(target_fields)) => {
                    if source_fields.len() != target_fields.len() {
                        return false;
                    }
                    return target_fields.iter().all(|target| {
                        source_fields
                            .iter()
                            .find(|source| source.name == target.name)
                            .is_some_and(|source| supported(&source.ty, &target.ty, aliases, visited, self_s, self_t))
                    });
                }
                (Type::Tuple(source_elems), Type::Tuple(target_elems)) => {
                    return source_elems.len() == target_elems.len()
                        && source_elems
                            .iter()
                            .zip(target_elems)
                            .all(|(source, target)| {
                                supported(source, target, aliases, visited, self_s, self_t)
                            });
                }
                (
                    Type::Array {
                        element: source_element,
                        size: source_size,
                    },
                    Type::Array {
                        element: target_element,
                        size: target_size,
                    },
                ) => {
                    return source_size == target_size
                        && supported(source_element, target_element, aliases, visited, self_s, self_t);
                }
                (
                    Type::Pointer {
                        element: source,
                        is_mut: source_mut,
                    },
                    Type::Pointer {
                        element: target,
                        is_mut: target_mut,
                    },
                ) => {
                    // a *mut T can be casted into a *T but not vice versa
                    if *target_mut && !*source_mut {
                        return false;
                    }
                    if **source == Type::Opaque || **target == Type::Opaque {
                        return true;
                    }
                    return Checker::types_equivalent_with_self(source, target, aliases, self_s, self_t);
                }
                (
                    Type::Function {
                        captured: c1,
                        parameters: p1,
                        return_type: r1,
                        is_variadic: v1,
                    },
                    Type::Function {
                        captured: c2,
                        parameters: p2,
                        return_type: r2,
                        is_variadic: v2,
                    },
                ) => {
                    return v1 == v2
                        && c1.len() == c2.len()
                        && c1.iter().zip(c2.iter()).all(|(a, b)| a.name == b.name && supported(&a.ty, &b.ty, aliases, visited, self_s, self_t))
                        && p1.len() == p2.len()
                        && p1
                            .iter()
                            .zip(p2.iter())
                            .all(|(a, b)| supported(a, b, aliases, visited, self_s, self_t))
                        && supported(r1, r2, aliases, visited, self_s, self_t);
                }
                _ => {}
            }

            if matches!(source, Type::Symbol(_)) || matches!(target, Type::Symbol(_)) {
                if Checker::is_symbol_to_string_compatible(source, target, aliases) {
                    return true;
                }
                return false;
            }

            if matches!(source, Type::Pointer { .. } | Type::Function { .. })
                && Checker::is_integer_type(target)
            {
                return true;
            }

            if Checker::is_integer_type(source)
                && matches!(target, Type::Pointer { .. } | Type::Function { .. })
            {
                return true;
            }

            if Checker::is_integer_type(source) && Checker::is_integer_type(target) {
                return true;
            }

            false
        }

        supported(source, target, aliases, &mut HashSet::new(), self_s, self_t)
    }

    pub fn castable_union_variant(source: &Type, targets: &[Type]) -> Option<usize> {
        Self::castable_union_variant_with_aliases(source, targets, &HashMap::new())
    }

    pub fn safe_union_variant_with_aliases(
        source: &Type,
        targets: &[Type],
        aliases: &HashMap<String, Type>,
    ) -> Option<usize> {
        if let Some(index) = targets.iter().position(|target| target == source) {
            return Some(index);
        }
        let target_union = Type::Union(targets.to_vec());
        let equiv_matches: Vec<usize> = targets
            .iter()
            .enumerate()
            .filter_map(|(index, target)| {
                Self::types_equivalent_with_self(source, target, aliases, None, Some(&target_union))
                    .then_some(index)
            })
            .collect();
        if equiv_matches.len() == 1 {
            return Some(equiv_matches[0]);
        }
        let implicit_matches: Vec<usize> = targets
            .iter()
            .enumerate()
            .filter_map(|(index, target)| {
                Self::types_compatible_with_self(source, target, aliases, None, Some(&target_union))
                    .then_some(index)
            })
            .collect();
        if implicit_matches.len() == 1 {
            return Some(implicit_matches[0]);
        }
        None
    }

    pub fn castable_union_variant_with_aliases(
        source: &Type,
        targets: &[Type],
        aliases: &HashMap<String, Type>,
    ) -> Option<usize> {
        Self::castable_union_variant_with_self(source, targets, aliases, None, None)
    }

    pub fn castable_union_variant_with_self(
        source: &Type,
        targets: &[Type],
        aliases: &HashMap<String, Type>,
        self_s: Option<&Type>,
        self_t: Option<&Type>,
    ) -> Option<usize> {
        if let Some(index) = targets.iter().position(|target| target == source) {
            return Some(index);
        }
        let target_union = Type::Union(targets.to_vec());
        let effective_self_t = self_t.or(Some(&target_union));
        let equiv_matches: Vec<usize> = targets
            .iter()
            .enumerate()
            .filter_map(|(index, target)| {
                Self::types_equivalent_with_self(source, target, aliases, self_s, effective_self_t)
                    .then_some(index)
            })
            .collect();
        if equiv_matches.len() == 1 {
            return Some(equiv_matches[0]);
        }
        let implicit_matches: Vec<usize> = targets
            .iter()
            .enumerate()
            .filter_map(|(index, target)| {
                Self::types_compatible_with_self(source, target, aliases, self_s, effective_self_t)
                    .then_some(index)
            })
            .collect();
        if implicit_matches.len() == 1 {
            return Some(implicit_matches[0]);
        }
        if !implicit_matches.is_empty() {
            return None;
        }
        let matches: Vec<usize> = targets
            .iter()
            .enumerate()
            .filter_map(|(index, target)| {
                if matches!(source, Type::Pointer { .. }) && Self::is_integer_type(target) {
                    return None;
                }
                if matches!(source, Type::Pointer { .. }) && matches!(target, Type::Pointer { .. }) {
                    if !Self::types_compatible_with_self(source, target, aliases, self_s, effective_self_t) {
                        return None;
                    }
                }
                Self::is_supported_cast_with_self(source, target, aliases, self_s, effective_self_t)
                    .then_some(index)
            })
            .collect();
        if matches.len() == 1 {
            Some(matches[0])
        } else {
            None
        }
    }
}

