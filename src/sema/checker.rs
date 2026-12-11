use std::collections::{HashMap, HashSet};
use crate::syntax::{
    ComparisonOperator, Definition, Expression, IfCondition, MatchArm, Parameter, Signature,
    SourceFile, StructFieldInit, StructFieldType, Type, format_error, unspanned_expression,
    unspanned_expression_mut,
};
use super::{BindingInfo, Checker};

impl<'a> Checker<'a> {
    fn check_struct_fields(
        &mut self,
        fields: &mut Vec<StructFieldInit>,
    ) -> Result<Vec<StructFieldType>, String> {
        if fields.iter().any(|f| f.name.is_none()) {
            let mut expanded_fields: Vec<StructFieldInit> = Vec::new();
            for mut field in fields.drain(..) {
                if field.name.is_none() {
                    let val_ty = self.type_of_expression(&mut field.value)?;
                    let resolved = self.resolve_type(&val_ty)?;
                    match resolved {
                        Type::Struct(s_fields) => {
                            for sf in s_fields {
                                let member_expr = Expression::Member {
                                    expression: Box::new(field.value.clone()),
                                    field: sf.name.clone(),
                                };
                                if let Some(existing) = expanded_fields.iter_mut().find(|f| f.name.as_ref() == Some(&sf.name)) {
                                    existing.value = member_expr;
                                } else {
                                    expanded_fields.push(StructFieldInit {
                                        name: Some(sf.name),
                                        value: member_expr,
                                    });
                                }
                            }
                        }
                        _ => return Err(format!("{}: error: cannot spread non-struct type {} in struct literal", self.current_file_path, resolved)),
                    }
                } else {
                    let name = field.name.as_ref().unwrap();
                    if let Some(existing) = expanded_fields.iter_mut().find(|f| f.name.as_ref() == Some(name)) {
                        existing.value = field.value;
                    } else {
                        expanded_fields.push(field);
                    }
                }
            }
            *fields = expanded_fields;
        }

        let mut struct_fields = Vec::with_capacity(fields.len());
        let mut seen_fields = HashSet::new();

        for field in fields {
            let name = field.name.clone().unwrap();
            if !seen_fields.insert(name.clone()) {
                return Err(format!(
                    "{}: error: duplicate field '@{}' in struct literal",
                    self.current_file_path, name
                ));
            }
            let field_ty = self.type_of_expression(&mut field.value)?;
            struct_fields.push(StructFieldType {
                name,
                ty: field_ty,
            });
        }

        Ok(struct_fields)
    }

    /// Enforced semantics: whenever there is a type mismatch, and there is a supported cast
    /// between the mismatched type and the expected type where only one possible cast would
    /// make it correct, that cast will be inserted implicitly.
    pub fn try_coerce_unambiguous(
        &self,
        expr: &mut Expression,
        actual_ty: &Type,
        expected_ty: &Type,
    ) -> Result<Option<Type>, String> {
        let res_actual = self.resolve_type(actual_ty)?;
        let res_expected = self.resolve_type(expected_ty)?;

        if res_actual == res_expected {
            return Ok(Some(res_actual));
        }

        let aliases = self.alias_targets();

        // 1. Literal integer to expected integer type (or unique fitting integer variant in a union)
        if let Expression::Integer(val) = unspanned_expression(expr) {
            let fits_integer = |val: i64, target: &Type| -> bool {
                match target {
                    Type::U8 => val >= 0 && val <= u8::MAX as i64,
                    Type::U16 => val >= 0 && val <= u16::MAX as i64,
                    Type::U32 => val >= 0 && val <= u32::MAX as i64,
                    Type::U64 | Type::USize => val >= 0,
                    Type::S8 => val >= i8::MIN as i64 && val <= i8::MAX as i64,
                    Type::S16 => val >= i16::MIN as i64 && val <= i16::MAX as i64,
                    Type::S32 => val >= i32::MIN as i64 && val <= i32::MAX as i64,
                    Type::S64 | Type::SSize => true,
                    _ => false,
                }
            };

            if Self::is_integer_type(&res_expected) {
                if fits_integer(*val, &res_expected) {
                    let orig = std::mem::replace(expr, Expression::Symbol("false".to_string()));
                    *expr = Expression::Cast {
                        expression: Box::new(orig),
                        ty: expected_ty.clone(),
                    };
                    return Ok(Some(res_expected));
                }
            } else if let Type::Union(target_vars) = &res_expected {
                if Self::safe_union_variant_with_aliases(&res_actual, target_vars, &aliases).is_none() {
                    let fitting: Vec<usize> = target_vars
                        .iter()
                        .enumerate()
                        .filter_map(|(idx, v)| {
                            let rv = Self::resolve_alias_root(v, &aliases);
                            (Self::is_integer_type(rv) && fits_integer(*val, rv)).then_some(idx)
                        })
                        .collect();
                    if fitting.len() == 1 {
                        let orig = std::mem::replace(expr, Expression::Symbol("false".to_string()));
                        *expr = Expression::Cast {
                            expression: Box::new(orig),
                            ty: target_vars[fitting[0]].clone(),
                        };
                        let inner_cast = std::mem::replace(expr, Expression::Symbol("false".to_string()));
                        *expr = Expression::Cast {
                            expression: Box::new(inner_cast),
                            ty: expected_ty.clone(),
                        };
                        return Ok(Some(res_expected));
                    }
                }
            }
        }

        // 2. Safe lossless integer widening
        if Self::is_lossless_integer_widening(&res_actual, &res_expected) {
            let orig = std::mem::replace(expr, Expression::Symbol("false".to_string()));
            *expr = Expression::Cast {
                expression: Box::new(orig),
                ty: expected_ty.clone(),
            };
            return Ok(Some(res_expected));
        }

        // 3. Types compatible with aliases
        if Self::types_compatible_with_aliases(&res_actual, &res_expected, &aliases) {
            if let (Type::Struct(actual_fields), Type::Struct(expected_fields)) = (&res_actual, &res_expected) {
                if let Expression::Struct(field_inits) = crate::syntax::unspanned_expression_mut(expr) {
                    if !field_inits.iter().any(|fi| fi.name.is_none()) {
                        for fi in field_inits.iter_mut() {
                            if let Some(fname) = &fi.name {
                                if let (Some(af), Some(ef)) = (
                                    actual_fields.iter().find(|f| &f.name == fname),
                                    expected_fields.iter().find(|f| &f.name == fname),
                                ) {
                                    self.try_coerce_unambiguous(&mut fi.value, &af.ty, &ef.ty)?;
                                }
                            }
                        }
                        return Ok(Some(res_expected));
                    }
                }
            }
            let orig = std::mem::replace(expr, Expression::Symbol("false".to_string()));
            *expr = Expression::Cast {
                expression: Box::new(orig),
                ty: expected_ty.clone(),
            };
            return Ok(Some(res_expected));
        }

        // 4. Expected is a union: if exactly one variant is safely compatible, insert cast
        if let Type::Union(target_vars) = &res_expected {
            if let Some(_variant_idx) = Self::safe_union_variant_with_aliases(&res_actual, target_vars, &aliases) {
                let orig = std::mem::replace(expr, Expression::Symbol("false".to_string()));
                *expr = Expression::Cast {
                    expression: Box::new(orig),
                    ty: expected_ty.clone(),
                };
                return Ok(Some(res_expected));
            }
            return Ok(None);
        }

        Ok(None)
    }

    fn coerce_expression_to_type(
        &mut self,
        expr: &mut Expression,
        actual_ty: &Type,
        expected_ty: &Type,
    ) -> Result<Type, String> {
        let res_actual = self.resolve_type(actual_ty)?;
        let res_expected = self.resolve_type(expected_ty)?;

        if let Some(coerced) = self.try_coerce_unambiguous(expr, &res_actual, &res_expected)? {
            return Ok(coerced);
        }

        Ok(res_actual)
    }

    fn coerce_binary_operands_unambiguous(
        &self,
        left: &mut Expression,
        left_type: &mut Type,
        right: &mut Expression,
        right_type: &mut Type,
    ) -> bool {
        if left_type == right_type {
            return true;
        }

        let aliases = self.alias_targets();

        let right_is_lit = matches!(unspanned_expression(right), Expression::Integer(_));
        let left_is_lit = matches!(unspanned_expression(left), Expression::Integer(_));

        if right_is_lit && !left_is_lit && Self::is_integer_type(left_type) {
            let orig = std::mem::replace(right, Expression::Symbol("false".to_string()));
            *right = Expression::Cast {
                expression: Box::new(orig),
                ty: left_type.clone(),
            };
            *right_type = left_type.clone();
            return true;
        }

        if left_is_lit && !right_is_lit && Self::is_integer_type(right_type) {
            let orig = std::mem::replace(left, Expression::Symbol("false".to_string()));
            *left = Expression::Cast {
                expression: Box::new(orig),
                ty: right_type.clone(),
            };
            *left_type = right_type.clone();
            return true;
        }

        if Self::is_lossless_integer_widening(left_type, right_type) {
            let orig = std::mem::replace(left, Expression::Symbol("false".to_string()));
            *left = Expression::Cast {
                expression: Box::new(orig),
                ty: right_type.clone(),
            };
            *left_type = right_type.clone();
            return true;
        }

        if Self::is_lossless_integer_widening(right_type, left_type) {
            let orig = std::mem::replace(right, Expression::Symbol("false".to_string()));
            *right = Expression::Cast {
                expression: Box::new(orig),
                ty: left_type.clone(),
            };
            *right_type = left_type.clone();
            return true;
        }

        let can_cast_left_to_right = Self::is_supported_cast_with_aliases(left_type, right_type, &aliases);
        let can_cast_right_to_left = Self::is_supported_cast_with_aliases(right_type, left_type, &aliases);

        if can_cast_left_to_right && !can_cast_right_to_left {
            let orig = std::mem::replace(left, Expression::Symbol("false".to_string()));
            *left = Expression::Cast {
                expression: Box::new(orig),
                ty: right_type.clone(),
            };
            *left_type = right_type.clone();
            return true;
        }

        if can_cast_right_to_left && !can_cast_left_to_right {
            let orig = std::mem::replace(right, Expression::Symbol("false".to_string()));
            *right = Expression::Cast {
                expression: Box::new(orig),
                ty: left_type.clone(),
            };
            *right_type = left_type.clone();
            return true;
        }

        if Self::is_integer_type(left_type) && Self::is_integer_type(right_type) {
            let w_left = Self::integer_bit_width(left_type);
            let w_right = Self::integer_bit_width(right_type);
            if let (Some(wl), Some(wr)) = (w_left, w_right) {
                if wl < wr {
                    let orig = std::mem::replace(left, Expression::Symbol("false".to_string()));
                    *left = Expression::Cast {
                        expression: Box::new(orig),
                        ty: right_type.clone(),
                    };
                    *left_type = right_type.clone();
                    return true;
                } else if wr < wl {
                    let orig = std::mem::replace(right, Expression::Symbol("false".to_string()));
                    *right = Expression::Cast {
                        expression: Box::new(orig),
                        ty: left_type.clone(),
                    };
                    *right_type = left_type.clone();
                    return true;
                }
            }
        }

        if matches!(left_type, Type::Pointer { .. }) && matches!(right_type, Type::Pointer { .. }) {
            let left_comp = Self::types_compatible_with_aliases(left_type, right_type, &aliases);
            let right_comp = Self::types_compatible_with_aliases(right_type, left_type, &aliases);
            if left_comp && !right_comp {
                let orig = std::mem::replace(left, Expression::Symbol("false".to_string()));
                *left = Expression::Cast {
                    expression: Box::new(orig),
                    ty: right_type.clone(),
                };
                *left_type = right_type.clone();
                return true;
            }
            if right_comp && !left_comp {
                let orig = std::mem::replace(right, Expression::Symbol("false".to_string()));
                *right = Expression::Cast {
                    expression: Box::new(orig),
                    ty: left_type.clone(),
                };
                *right_type = left_type.clone();
                return true;
            }
        }

        false
    }

    pub(super) fn predeclare_scope_signatures(&mut self) {
        for (name, prov) in &self.scope.extern_functions {
            self.resolved_extern_functions
                .insert(name.clone(), prov.item.signature.clone());
        }

        for (name, prov) in &self.scope.definitions {
            if prov.item.is_polymorphic {
                continue;
            }
            if let Some(sig) = &prov.item.signature {
                let mut param_types = Vec::new();
                for p in &sig.parameters {
                    let res_ty = self.resolve_type(&p.ty).unwrap_or_else(|_| p.ty.clone());
                    param_types.push(res_ty);
                }
                let expected_return = self
                    .resolve_type(&sig.return_type)
                    .unwrap_or_else(|_| *sig.return_type.clone());
                let fn_ty = Type::Function {
                    parameters: param_types,
                    return_type: Box::new(expected_return),
                    is_variadic: sig.is_variadic,
                    uses_ctx: sig.uses_ctx,
                };
                self.resolved_definitions.insert(name.clone(), fn_ty);
            }
        }
    }

    pub fn check_file(&mut self, file: &mut SourceFile) -> Result<(), String> {
        self.current_file_path = file.file_path.clone();

        for alias in &mut file.type_aliases {
            let mut visited = HashSet::from([alias.name.clone()]);
            alias.target = self
                .resolve_type_inner(&alias.target, &mut visited, false)
                .map_err(|error| format_error(&alias.span, &error))?;
        }

        for ext in &mut file.extern_functions {
            let resolved_sig = self
                .resolve_external_function(&ext.name)
                .map_err(|error| format_error(&ext.span, &error))?;
            ext.signature = resolved_sig;
        }

        for def in &mut file.definitions {
            self.check_definition_body(def).map_err(|error| {
                if let Expression::Spanned { span, .. } = &def.value {
                    format_error(span, &error)
                } else {
                    error
                }
            })?;
        }

        Ok(())
    }

    fn check_definition_body(&mut self, def: &mut Definition) -> Result<(), String> {
        self.current_definition_name = Some(def.name.clone());
        if def.is_polymorphic {
            return Ok(());
        }

        if !self.checked_bodies.insert(def.name.clone()) {
            if let Some(sig) = &mut def.signature {
                if *sig.return_type == Type::Inferred {
                    if let Some(Type::Function { return_type, .. }) = self.resolved_definitions.get(&def.name) {
                        *sig.return_type = *return_type.clone();
                    }
                }
            }
            return Ok(());
        }

        if let Some(sig) = &mut def.signature {
            let mut seen_params = HashSet::new();
            self.enter_scope();
            for p in &mut sig.parameters {
                self.validate_user_type(&p.ty)?;
                if !seen_params.insert(p.name.clone()) {
                    self.exit_scope();
                    return Err(format!(
                        "{}: error: duplicate parameter name '{}' in function '{}'",
                        self.current_file_path, p.name, def.name
                    ));
                }
                let resolved_param_ty = self.resolve_type(&p.ty)?;
                if resolved_param_ty == Type::Never {
                    self.exit_scope();
                    return Err(format!(
                        "{}: error: parameter '{}' cannot be never in function '{}'",
                        self.current_file_path, p.name, def.name
                    ));
                }
                p.ty = resolved_param_ty.clone();
                self.local_scopes.last_mut().unwrap().insert(
                    p.name.clone(),
                    BindingInfo {
                        ty: resolved_param_ty,
                        is_mutable: false,
                        is_initialized: true,
                        may_point_to_stack: false,
                    },
                );
            }
            let resolved_ctx_ty = if self.scope.lookup_type_alias("Context").is_some() {
                Type::Alias("Context".to_string())
            } else {
                Self::context_type()
            };
            self.local_scopes.last_mut().unwrap().insert(
                "@ctx".to_string(),
                BindingInfo {
                    ty: resolved_ctx_ty,
                    is_mutable: true,
                    is_initialized: sig.uses_ctx,
                    may_point_to_stack: false,
                },
            );
            self.validate_user_type(&sig.return_type)?;
            let expected_return = self.resolve_type(sig.return_type.as_ref())?;
            *sig.return_type = expected_return.clone();

            let old_return_type = self
                .current_function_return_type
                .replace(expected_return.clone());
            let old_is_return_inferred = self.is_return_inferred;
            self.is_return_inferred = expected_return == Type::Inferred;
            let old_uses_caller_location = self.current_definition_uses_caller_location;
            self.current_definition_uses_caller_location = sig.uses_caller_location;

            let body_ty_res = self.type_of_expression(&mut def.value);
            let captured_return = self.current_function_return_type.take();
            self.current_function_return_type = old_return_type;
            self.is_return_inferred = old_is_return_inferred;
            self.current_definition_uses_caller_location = old_uses_caller_location;

            let mut body_ty = match body_ty_res {
                Ok(ty) => ty,
                Err(e) => {
                    self.exit_scope();
                    return Err(e);
                }
            };
            if body_ty != Type::Never
                && self.type_contains_pointer(&body_ty)
                && self.expr_may_point_to_stack(&def.value)
            {
                self.exit_scope();
                return Err(format!(
                    "{}: error: pointer to local stack variable cannot escape function '{}' via return",
                    self.current_file_path, def.name
                ));
            }
            self.exit_scope();
            if expected_return != Type::Inferred && body_ty != Type::Never {
                body_ty =
                    self.coerce_expression_to_type(&mut def.value, &body_ty, &expected_return)?;
                if !self.are_types_compatible(&body_ty, &expected_return)? {
                    return Err(format!(
                        "{}: error: function '{}' return type mismatch: expected {}, found {}",
                        self.current_file_path,
                        def.name,
                        self.display_type(&expected_return),
                        self.display_type(&body_ty)
                    ));
                }
            } else if expected_return == Type::Inferred {
                let deduced = match (captured_return, body_ty) {
                    (Some(ret), body) if ret != Type::Inferred && body != Type::Never => {
                        self.unify_to_sum_type(&[ret, body])?
                    }
                    (Some(ret), _) if ret != Type::Inferred => ret,
                    (_, body) => {
                        if body == Type::Never {
                            Type::Symbol("none".to_string())
                        } else {
                            body
                        }
                    }
                };
                *sig.return_type = deduced.clone();
                let param_types = sig.parameters.iter().map(|p| p.ty.clone()).collect();
                self.resolved_definitions.insert(
                    def.name.clone(),
                    Type::Function {
                        parameters: param_types,
                        return_type: Box::new(deduced),
                        is_variadic: sig.is_variadic,
                        uses_ctx: sig.uses_ctx,
                    },
                );
            }
        } else if let Some(const_ty) = &def.const_type {
            self.validate_user_type(const_ty)?;
            let target_ty = self.resolve_type(const_ty)?;
            let mut val_ty = self.type_of_expression(&mut def.value)?;
            if target_ty != Type::Inferred {
                val_ty = self.coerce_expression_to_type(&mut def.value, &val_ty, &target_ty)?;
                if !self.are_types_compatible(&val_ty, &target_ty)? {
                    return Err(format!(
                        "{}: error: type mismatch in constant '{}': expected {}, found {}",
                        self.current_file_path, def.name, self.display_type(&target_ty), self.display_type(&val_ty)
                    ));
                }
                self.resolved_definitions.insert(def.name.clone(), target_ty);
            } else {
                self.resolved_definitions.insert(def.name.clone(), val_ty);
            }
        } else {
            let ty = self.type_of_expression(&mut def.value)?;
            self.resolved_definitions.insert(def.name.clone(), ty);
        }

        Ok(())
    }

    fn resolve_external_function(&mut self, name: &str) -> Result<Signature, String> {
        let raw = self.scope.lookup_extern(name).ok_or_else(|| {
            format!(
                "{}: error: unknown external function '{}'",
                self.current_file_path, name
            )
        })?;

        if !self.resolving_extern_functions.insert(name.to_string()) {
            return Err(format!(
                "{}: error: cyclic dependency involving external function '{}'",
                self.current_file_path, name
            ));
        }

        let mut seen_params = HashSet::new();
        let mut parameters = Vec::new();

        for p in &raw.signature.parameters {
            if !seen_params.insert(p.name.clone()) {
                return Err(format!(
                    "{}: error: duplicate parameter name '{}' in extern function '{}'",
                    self.current_file_path, p.name, name
                ));
            }
            let resolved_p_ty = self.resolve_type(&p.ty)?;
            if resolved_p_ty == Type::Never {
                return Err(format!(
                    "{}: error: parameter '{}' in extern function '{}' cannot be never",
                    self.current_file_path, p.name, name
                ));
            }
            parameters.push(Parameter {
                name: p.name.clone(),
                ty: resolved_p_ty,
            });
        }

        let signature = Signature {
            parameters,
            return_type: Box::new(self.resolve_type(raw.signature.return_type.as_ref())?),
            is_variadic: raw.signature.is_variadic,
            uses_ctx: false,
            uses_caller_location: false,
        };

        self.resolving_extern_functions.remove(name);
        self.resolved_extern_functions
            .insert(name.to_string(), signature.clone());

        Ok(signature)
    }

    pub fn resolve_definition(&mut self, name: &str) -> Result<Type, String> {
        if let Some(ty) = self.resolved_definitions.get(name) {
            if let Type::Function { return_type, .. } = ty {
                if **return_type != Type::Inferred {
                    return Ok(ty.clone());
                }
            } else {
                return Ok(ty.clone());
            }
        }

        let def = self.scope.lookup_definition(name).cloned().ok_or_else(|| {
            format!(
                "{}: error: unknown identifier '{}' (not defined in this module or imported)",
                self.current_file_path, name
            )
        })?;

        if def.is_polymorphic {
            return Err(format!(
                "{}: error: polymorphic function '{}' cannot be referenced as a runtime value",
                self.current_file_path,
                name
            ));
        }

        if let Some(sig) = &def.signature {
            let param_types = sig
                .parameters
                .iter()
                .map(|p| self.resolve_type(&p.ty))
                .collect::<Result<Vec<_>, _>>()?;
            let ret_ty = self.resolve_type(sig.return_type.as_ref())?;
            if ret_ty != Type::Inferred {
                let fn_ty = Type::Function {
                    parameters: param_types,
                    return_type: Box::new(ret_ty),
                    is_variadic: sig.is_variadic,
                    uses_ctx: sig.uses_ctx,
                };
                self.resolved_definitions
                    .insert(name.to_string(), fn_ty.clone());
                return Ok(fn_ty);
            }
            let mut def_clone = def.clone();
            self.check_definition_body(&mut def_clone)?;
            if let Some(resolved) = self.resolved_definitions.get(name) {
                return Ok(resolved.clone());
            }
        }

        if !self.resolving_definitions.insert(name.to_string()) {
            return Err(format!(
                "{}: error: cyclic dependency involving global constant '@{}'",
                self.current_file_path, name
            ));
        }

        let mut expr_clone = def.value.clone();
        let ty_result = self.type_of_expression(&mut expr_clone);
        self.resolving_definitions.remove(name);

        let mut ty = self.resolve_type(&ty_result?)?;
        if let Some(const_ty) = &def.const_type {
            self.validate_user_type(const_ty)?;
            let target_ty = self.resolve_type(const_ty)?;
            if target_ty != Type::Inferred {
                ty = self.coerce_expression_to_type(&mut expr_clone, &ty, &target_ty)?;
                if !self.are_types_compatible(&ty, &target_ty)? {
                    return Err(format!(
                        "{}: error: type mismatch in constant '{}': expected {}, found {}",
                        self.current_file_path, name, target_ty, ty
                    ));
                }
                ty = target_ty;
            }
        }
        self.resolved_definitions
            .insert(name.to_string(), ty.clone());
        Ok(ty)
    }

    fn lookup_binding(&self, name: &str) -> Option<BindingInfo> {
        self.local_scopes
            .iter()
            .rev()
            .find_map(|s| s.get(name).cloned())
    }

    fn lookup_binding_mut(&mut self, name: &str) -> Option<&mut BindingInfo> {
        self.local_scopes
            .iter_mut()
            .rev()
            .find_map(|s| s.get_mut(name))
    }

    fn initialization_state(&self) -> Vec<HashMap<String, bool>> {
        self.local_scopes
            .iter()
            .map(|scope| {
                scope
                    .iter()
                    .map(|(name, binding)| (name.clone(), binding.is_initialized))
                    .collect()
            })
            .collect()
    }

    fn restore_initialization_state(&mut self, scopes: Vec<HashMap<String, BindingInfo>>) {
        self.local_scopes = scopes;
    }

    fn merge_initialization_states(&mut self, paths: &[Vec<HashMap<String, bool>>]) {
        for (scope_index, scope) in self.local_scopes.iter_mut().enumerate() {
            for (name, binding) in scope {
                binding.is_initialized = paths.iter().all(|path| {
                    path.get(scope_index)
                        .and_then(|state| state.get(name))
                        .copied()
                        .unwrap_or(false)
                });
            }
        }
    }

    fn type_contains_pointer(&self, ty: &Type) -> bool {
        let resolved = self.resolve_type(ty).unwrap_or_else(|_| ty.clone());
        match resolved {
            Type::Pointer { .. } => true,
            Type::Union(vars) => vars.iter().any(|v| self.type_contains_pointer(v)),
            Type::Tuple(elems) => elems.iter().any(|e| self.type_contains_pointer(e)),
            Type::Struct(fields) => fields.iter().any(|f| self.type_contains_pointer(&f.ty)),
            Type::Array { element, .. } => self.type_contains_pointer(&element),
            _ => false,
        }
    }

    fn is_diverging_expr(expr: &Expression) -> bool {
        matches!(
            unspanned_expression(expr),
            Expression::Return(_) | Expression::Break | Expression::Continue | Expression::Yield(_)
        )
    }

    fn expr_may_point_to_stack(&self, expr: &Expression) -> bool {
        match unspanned_expression(expr) {
            Expression::BoxValue(_) => true,
            Expression::AddressOf { expression, .. } => {
                match unspanned_expression(expression.as_ref()) {
                    Expression::Identifier(name) => self.lookup_binding(name).is_some(),
                    Expression::Context => true,
                    Expression::Dereference(inner) => {
                        // Taking address of dereference: ptr.*. & is just ptr
                        self.expr_may_point_to_stack(inner.as_ref())
                    }
                    Expression::Index { expression: base, .. } => {
                        self.expr_may_point_to_stack(base.as_ref())
                    }
                    Expression::Member { expression: base, .. } => {
                        self.expr_may_point_to_stack(base.as_ref())
                    }
                    _ => false,
                }
            }
            Expression::Identifier(name) => {
                if let Some(info) = self.lookup_binding(name) {
                    info.may_point_to_stack
                } else {
                    false
                }
            }
            Expression::Cast { expression, ty } => {
                self.type_contains_pointer(ty) && self.expr_may_point_to_stack(expression.as_ref())
            }
            Expression::AsTypeOf { expression, .. } => {
                self.expr_may_point_to_stack(expression.as_ref())
            }
            Expression::Block(stmts) => {
                stmts.last().map_or(false, |s| self.expr_may_point_to_stack(s))
            }
            Expression::If { arms } => {
                let non_diverging: Vec<_> = arms
                    .iter()
                    .filter(|arm| !Self::is_diverging_expr(&arm.body))
                    .collect();
                !non_diverging.is_empty()
                    && non_diverging
                        .iter()
                        .all(|arm| self.expr_may_point_to_stack(&arm.body))
            }
            Expression::Match { arms, .. } => {
                let non_diverging: Vec<_> = arms
                    .iter()
                    .filter(|arm| !Self::is_diverging_expr(&arm.body))
                    .collect();
                !non_diverging.is_empty()
                    && non_diverging
                        .iter()
                        .all(|arm| self.expr_may_point_to_stack(&arm.body))
            }
            Expression::Tuple(elements) => {
                elements.iter().any(|elem| self.expr_may_point_to_stack(elem))
            }
            Expression::Struct(fields) => {
                fields.iter().any(|f| self.expr_may_point_to_stack(&f.value))
            }
            _ => false,
        }
    }

    fn check_lvalue_mutability(&mut self, expr: &Expression) -> Result<(), String> {
        match unspanned_expression(expr) {
            Expression::Identifier(name) => {
                if self.scope.lookup_definition(name.as_str()).is_some() {
                    return Err(format!(
                        "{}: error: cannot reassign to module-level constant '{}'",
                        self.current_file_path, name
                    ));
                }
                if self.scope.lookup_extern(name.as_str()).is_some() {
                    return Err(format!(
                        "{}: error: cannot assign to external function '{}'",
                        self.current_file_path, name
                    ));
                }
                if self.scope.lookup_type_alias(name.as_str()).is_some() {
                    return Err(format!(
                        "{}: error: cannot assign to type alias '{}'",
                        self.current_file_path, name
                    ));
                }

                if let Some(info) = self.lookup_binding(name.as_str()) {
                    if !info.is_mutable {
                        return Err(format!(
                            "{}: error: cannot reassign to immutable constant '{}'",
                            self.current_file_path, name
                        ));
                    }
                } else {
                    return Err(format!(
                        "{}: error: unknown variable '{}'",
                        self.current_file_path, name
                    ));
                }
                Ok(())
            }
            Expression::Dereference(ptr_expr) => {
                let mut ptr_clone = ptr_expr.as_ref().clone();
                let raw_ptr_ty = self.type_of_expression(&mut ptr_clone)?;
                let ptr_ty = self.resolve_type(&raw_ptr_ty)?;
                let Type::Pointer { element, is_mut } = ptr_ty else {
                    return Err(format!(
                        "{}: error: cannot dereference non-pointer type {} in assignment target",
                        self.current_file_path, ptr_ty
                    ));
                };
                if !is_mut {
                    return Err(format!(
                        "{}: error: cannot mutate through immutable pointer '*{}'",
                        self.current_file_path, Self::canonical_type_key(&element)
                    ));
                }
                if *element == Type::Opaque {
                    return Err(format!(
                        "{}: error: cannot assign through untyped pointer 'opaque.&'",
                        self.current_file_path
                    ));
                }
                Ok(())
            }
            Expression::Member { expression: base, .. } => {
                self.check_lvalue_mutability(base.as_ref())
            }
            Expression::Index { expression: base, .. } => {
                let mut base_clone = base.as_ref().clone();
                let raw_base_ty = self.type_of_expression(&mut base_clone)?;
                let base_ty = self.resolve_type(&raw_base_ty)?;
                match base_ty {
                    Type::Array { .. } => self.check_lvalue_mutability(base.as_ref()),
                    Type::Pointer { is_mut: true, .. } => Ok(()),
                    Type::Pointer { is_mut: false, .. } => Err(format!(
                        "{}: error: cannot mutate through immutable pointer in assignment target",
                        self.current_file_path
                    )),
                    other if self.is_slice_type(&other)? => {
                        let ptr_ty = self.slice_pointer_type(&other)?;
                        if let Type::Pointer { is_mut: true, .. } = ptr_ty {
                            Ok(())
                        } else {
                            Err(format!(
                                "{}: error: cannot mutate through immutable slice in assignment target",
                                self.current_file_path
                            ))
                        }
                    }
                    other => Err(format!(
                        "{}: error: cannot index type {} in assignment target",
                        self.current_file_path, other
                    )),
                }
            }
            Expression::Context => Ok(()),
            _ => Err(format!(
                "{}: error: invalid assignment target: expression is not an lvalue",
                self.current_file_path
            )),
        }
    }

    pub fn type_of_expression(&mut self, expression: &mut Expression) -> Result<Type, String> {
        match expression {
            Expression::Spanned { expression, span } => self
                .type_of_expression(expression)
                .map_err(|error| format_error(span, &error)),
            Expression::Spread(inner) => self.type_of_expression(inner),
            Expression::Integer(_) => Ok(Type::S32),
            Expression::Symbol(name) => {
                self.intern_symbol(name);
                Ok(Type::Symbol(name.clone()))
            }
            Expression::String(_) => Ok(Self::string_type()),
            Expression::Context => {
                if let Some(info) = self.lookup_binding("@ctx") {
                    if !info.is_initialized {
                        return Err(format!(
                            "{}: error: context '@ctx' is accessed before it is initialized",
                            self.current_file_path
                        ));
                    }
                    return Ok(info.ty);
                }
                Ok(Self::context_type())
            }
            Expression::CallerSourceLocation => {
                if !self.current_definition_uses_caller_location {
                    return Err(format!(
                        "{}: error: '@caller_source_location' can only be used in a function that declares '@caller_source_location' in its signature",
                        self.current_file_path
                    ));
                }
                Ok(Self::source_location_type())
            }
            Expression::Src { .. } => Ok(Self::source_location_type()),

            Expression::Struct(fields) => {
                let struct_fields = self.check_struct_fields(fields)?;
                Ok(Type::Struct(struct_fields))
            }

            Expression::Tuple(elements) => {
                if elements.iter().any(|e| matches!(crate::syntax::unspanned_expression(e), Expression::Spread(_))) {
                    let mut expanded = Vec::new();
                    for el in elements.drain(..) {
                        let is_spread = matches!(crate::syntax::unspanned_expression(&el), Expression::Spread(_));
                        if is_spread {
                            let mut inner = match el {
                                Expression::Spread(inner) => *inner,
                                Expression::Spanned { expression, .. } => match *expression {
                                    Expression::Spread(inner) => *inner,
                                    _ => unreachable!(),
                                },
                                _ => unreachable!(),
                            };
                            let inner_ty = self.type_of_expression(&mut inner)?;
                            let resolved = self.resolve_type(&inner_ty)?;
                            match resolved {
                                Type::Array { size, .. } => {
                                    for i in 0..size {
                                        expanded.push(Expression::Index {
                                            expression: Box::new(inner.clone()),
                                            index: Box::new(Expression::Integer(i as i64)),
                                        });
                                    }
                                }
                                Type::Tuple(tys) => {
                                    for i in 0..tys.len() {
                                        expanded.push(Expression::Member {
                                            expression: Box::new(inner.clone()),
                                            field: i.to_string(),
                                        });
                                    }
                                }
                                _ => return Err(format!("{}: error: spread operator in tuple requires fixed-size array or tuple, found {}", self.current_file_path, resolved)),
                            }
                        } else {
                            expanded.push(el);
                        }
                    }
                    *elements = expanded;
                }

                let mut elem_types = Vec::with_capacity(elements.len());
                for elem in elements.iter_mut() {
                    let ty = self.type_of_expression(elem)?;
                    elem_types.push(ty);
                }
                Ok(Type::Tuple(elem_types))
            }

            Expression::Identifier(name) => {
                if self.scope.lookup_type_alias(name).is_some() {
                    return Err(format!(
                        "{}: error: type alias '{}' cannot be used as an expression",
                        self.current_file_path, name
                    ));
                }

                if let Some(info) = self.lookup_binding(name) {
                    if info.is_mutable && !info.is_initialized {
                        return Err(format!(
                            "{}: error: mutable variable '{}' may be read before it is initialized",
                            self.current_file_path, name
                        ));
                    }
                    return Ok(info.ty);
                }

                if self.scope.definitions.contains_key(name) {
                    let def_type = self.resolve_definition(name)?;
                    return Ok(def_type);
                }

                if let Some(ext) = self.scope.lookup_extern(name) {
                    let param_types = ext
                        .signature
                        .parameters
                        .iter()
                        .map(|p| self.resolve_type(&p.ty))
                        .collect::<Result<Vec<_>, _>>()?;
                    let ret_ty = self.resolve_type(ext.signature.return_type.as_ref())?;
                    return Ok(Type::Function {
                        parameters: param_types,
                        return_type: Box::new(ret_ty),
                        is_variadic: ext.signature.is_variadic,
                        uses_ctx: false,
                    });
                }

                Err(format!(
                    "{}: error: unknown identifier '{}' is not defined in this module or imported",
                    self.current_file_path, name
                ))
            }

            Expression::Block(exprs) => {
                let enclosing_scopes = self.local_scopes.clone();
                self.enter_scope();
                self.block_yield_stack.push(Vec::new());

                let mut block_ty = Type::Symbol("none".to_string());
                let mut diverged = false;
                let len = exprs.len();
                for (i, expr) in exprs.iter_mut().enumerate() {
                    let ty = self.type_of_expression(expr)?;
                    if ty == Type::Never {
                        diverged = true;
                    }
                    if i == len - 1 {
                        block_ty = ty;
                    }
                }

                let yields = self.block_yield_stack.pop().unwrap_or_default();
                self.local_scopes = enclosing_scopes;
                if !yields.is_empty() {
                    let unified = self.unify_to_sum_type(&yields)?;
                    Ok(unified)
                } else if diverged {
                    Ok(Type::Never)
                } else {
                    Ok(block_ty)
                }
            }

            Expression::Defer(expr) => {
                let _ = self.type_of_expression(expr)?;
                Ok(Type::Symbol("none".to_string()))
            }

            Expression::Discard(expr) => {
                let ty = self.type_of_expression(expr)?;
                if self.type_may_contain_error(&ty)? {
                    return Err(format!(
                        "{}: error: expression of type '{}' may be an error and cannot be discarded",
                        self.current_file_path, self.display_type(&ty)
                    ));
                }
                if ty == Type::Never {
                    Ok(Type::Never)
                } else {
                    Ok(Type::Symbol("none".to_string()))
                }
            }

            Expression::Return(expr) => {
                let expected = self.current_function_return_type.clone().ok_or_else(|| {
                    format!(
                        "{}: error: 'return' outside of function",
                        self.current_file_path
                    )
                })?;
                let mut actual = self.type_of_expression(expr)?;
                if actual != Type::Never
                    && self.type_contains_pointer(&actual)
                    && self.expr_may_point_to_stack(expr)
                {
                    return Err(format!(
                        "{}: error: pointer to local stack variable cannot escape function via return",
                        self.current_file_path
                    ));
                }
                if self.is_return_inferred {
                    if expected == Type::Inferred {
                        self.current_function_return_type = Some(actual);
                    } else {
                        let unified = self.unify_to_sum_type(&[expected, actual])?;
                        self.current_function_return_type = Some(unified);
                    }
                    return Ok(Type::Never);
                }
                actual = self.coerce_expression_to_type(expr, &actual, &expected)?;
                if !self.are_types_compatible(&actual, &expected)? {
                    return Err(format!(
                        "{}: error: return type mismatch: expected {}, found {}",
                        self.current_file_path,
                        self.display_type(&expected),
                        self.display_type(&actual)
                    ));
                }
                Ok(Type::Never)
            }

            Expression::Yield(expr) => {
                let actual = self.type_of_expression(expr)?;
                if let Some(yields) = self.block_yield_stack.last_mut() {
                    yields.push(actual);
                } else {
                    return Err(format!(
                        "{}: error: 'yield' outside of block",
                        self.current_file_path
                    ));
                }
                Ok(Type::Never)
            }

            Expression::Break => {
                if self.loop_depth == 0 {
                    return Err(format!(
                        "{}: error: 'break' outside of loop",
                        self.current_file_path
                    ));
                }
                Ok(Type::Never)
            }

            Expression::Continue => {
                if self.loop_depth == 0 {
                    return Err(format!(
                        "{}: error: 'continue' outside of loop",
                        self.current_file_path
                    ));
                }
                Ok(Type::Never)
            }

            Expression::Let { name, value } => {
                if self.local_scopes.last().unwrap().contains_key(name) {
                    return Err(format!(
                        "{}: error: variable '{}' already declared in this scope",
                        self.current_file_path, name
                    ));
                }
                let raw_ty = self.type_of_expression(value)?;
                let resolved_ty = self.resolve_type(&raw_ty)?;
                if resolved_ty == Type::Never {
                    return Err(format!(
                        "{}: error: cannot bind variable '{}' to never expression",
                        self.current_file_path, name
                    ));
                }
                let may_point_to_stack = self.expr_may_point_to_stack(value);
                self.local_scopes.last_mut().unwrap().insert(
                    name.clone(),
                    BindingInfo {
                        ty: resolved_ty,
                        is_mutable: false,
                        is_initialized: true,
                        may_point_to_stack,
                    },
                );
                Ok(Type::Symbol("none".to_string()))
            }

            Expression::Var { name, ty, value } => {
                if self.local_scopes.last().unwrap().contains_key(name) {
                    return Err(format!(
                        "{}: error: variable '{}' already declared in this scope",
                        self.current_file_path, name
                    ));
                }
                if let Some(val) = value {
                    let raw_ty = self.type_of_expression(val)?;
                    let resolved_ty = self.resolve_type(&raw_ty)?;
                    if resolved_ty == Type::Never {
                        return Err(format!(
                            "{}: error: cannot bind variable '{}' to never expression",
                            self.current_file_path, name
                        ));
                    }
                    let final_ty = if let Some(annotated_ty) = ty {
                        self.validate_user_type(annotated_ty)?;
                        let res_annotated = self.resolve_type(annotated_ty)?;
                        *annotated_ty = res_annotated.clone();
                        let coerced =
                            self.coerce_expression_to_type(val, &resolved_ty, &res_annotated)?;
                        if !self.are_types_compatible(&coerced, &res_annotated)? {
                            return Err(format!(
                                "{}: error: type mismatch for variable '{}': expected {}, found {}",
                                self.current_file_path, name, self.display_type(&res_annotated), self.display_type(&coerced)
                            ));
                        }
                        res_annotated
                    } else {
                        resolved_ty
                    };
                    let may_point_to_stack = self.expr_may_point_to_stack(val);
                    self.local_scopes.last_mut().unwrap().insert(
                        name.clone(),
                        BindingInfo {
                            ty: final_ty,
                            is_mutable: true,
                            is_initialized: true,
                            may_point_to_stack,
                        },
                    );
                } else if let Some(annotated_ty) = ty {
                    self.validate_user_type(annotated_ty)?;
                    let resolved_ty = self.resolve_type(annotated_ty)?;
                    if resolved_ty == Type::Never {
                        return Err(format!(
                            "{}: error: variable '{}' cannot be declared with type never",
                            self.current_file_path, name
                        ));
                    }
                    *annotated_ty = resolved_ty.clone();
                    self.local_scopes.last_mut().unwrap().insert(
                        name.clone(),
                        BindingInfo {
                            ty: resolved_ty,
                            is_mutable: true,
                            is_initialized: false,
                            may_point_to_stack: false,
                        },
                    );
                } else {
                    return Err(format!(
                        "{}: error: variable '{}' must specify either a type or an initial value",
                        self.current_file_path, name
                    ));
                }
                Ok(Type::Symbol("none".to_string()))
            }

            Expression::Assign { target, value } => match unspanned_expression_mut(target) {
                Expression::Context => {
                    let mut val_ty = self.type_of_expression(value)?;
                    let expected_ty = Self::context_type();
                    val_ty = self.coerce_expression_to_type(value, &val_ty, &expected_ty)?;
                    if !self.are_types_compatible(&val_ty, &expected_ty)? {
                        return Err(format!(
                            "{}: error: type mismatch assigning to '@ctx': expected {}, found {}",
                            self.current_file_path, self.display_type(&expected_ty), self.display_type(&val_ty)
                        ));
                    }
                    if let Some(info_mut) = self.lookup_binding_mut("@ctx") {
                        info_mut.is_initialized = true;
                    }
                    Ok(Type::Symbol("none".to_string()))
                }
                Expression::Identifier(name) => {
                    let name = name.clone();
                    let mut val_ty = self.type_of_expression(value)?;

                    if self.scope.lookup_definition(&name).is_some() {
                        return Err(format!(
                            "{}: error: cannot assign to global constant '@{}'",
                            self.current_file_path, name
                        ));
                    }
                    if self.scope.lookup_extern(&name).is_some() {
                        return Err(format!(
                            "{}: error: cannot assign to external function '{}'",
                            self.current_file_path, name
                        ));
                    }
                    if self.scope.lookup_type_alias(&name).is_some() {
                        return Err(format!(
                            "{}: error: cannot assign to type alias '{}'",
                            self.current_file_path, name
                        ));
                    }

                    if let Some(info) = self.lookup_binding(&name) {
                        if !info.is_mutable {
                            return Err(format!(
                                "{}: error: cannot reassign to immutable constant '{}'",
                                self.current_file_path, name
                            ));
                        }
                        val_ty = self.coerce_expression_to_type(value, &val_ty, &info.ty)?;
                        if !self.are_types_compatible(&val_ty, &info.ty)? {
                            return Err(format!(
                                "{}: error: type mismatch assigning to '{}': expected {}, found {}",
                                self.current_file_path,
                                name,
                                self.display_type(&info.ty),
                                self.display_type(&val_ty)
                            ));
                        }

                        let may_point_to_stack = self.expr_may_point_to_stack(value);
                        if let Some(info_mut) = self.lookup_binding_mut(&name) {
                            info_mut.is_initialized = true;
                            info_mut.may_point_to_stack = may_point_to_stack;
                        }
                    } else {
                        let may_point_to_stack = self.expr_may_point_to_stack(value);
                        self.local_scopes.last_mut().unwrap().insert(
                            name.clone(),
                            BindingInfo {
                                ty: val_ty.clone(),
                                is_mutable: false,
                                is_initialized: true,
                                may_point_to_stack,
                            },
                        );
                    }
                    Ok(Type::Symbol("none".to_string()))
                }
                Expression::Dereference(ptr_expr) => {
                    let raw_ptr_ty = self.type_of_expression(ptr_expr.as_mut())?;
                    let ptr_ty = self.resolve_type(&raw_ptr_ty)?;
                    let Type::Pointer { element, is_mut } = ptr_ty else {
                        return Err(format!(
                            "{}: error: cannot dereference non-pointer type {} in assignment target",
                            self.current_file_path, ptr_ty
                        ));
                    };
                    if !is_mut {
                        return Err(format!(
                            "{}: error: cannot mutate through immutable pointer '*{}'",
                            self.current_file_path, Self::canonical_type_key(&element)
                        ));
                    }
                    if *element == Type::Opaque {
                        return Err(format!(
                            "{}: error: cannot assign through untyped pointer 'opaque.&'",
                            self.current_file_path
                        ));
                    }
                    let target_ty = self.resolve_type(&element)?;
                    let mut val_ty = self.type_of_expression(value)?;
                    val_ty = self.coerce_expression_to_type(value, &val_ty, &target_ty)?;
                    if !self.are_types_compatible(&val_ty, &target_ty)? {
                        return Err(format!(
                            "{}: error: type mismatch in pointer dereference assignment: expected {}, found {}",
                            self.current_file_path, target_ty, val_ty
                        ));
                    }
                    if self.type_contains_pointer(&target_ty)
                        && !self.expr_may_point_to_stack(ptr_expr.as_ref())
                        && self.expr_may_point_to_stack(value)
                    {
                        return Err(format!(
                            "{}: error: cannot store pointer to local stack variable into dereferenced pointer",
                            self.current_file_path
                        ));
                    }
                    Ok(Type::Symbol("none".to_string()))
                }
                Expression::Member { expression: base, field } => {
                    let field = field.clone();
                    let is_context_base = matches!(unspanned_expression(base.as_ref()), Expression::Context);
                    let raw_base_ty = if is_context_base {
                        Self::context_type()
                    } else {
                        self.type_of_expression(base.as_mut())?
                    };
                    let base_ty = self.resolve_type(&raw_base_ty)?;
                    let target_ty = match &base_ty {
                        Type::Struct(flds) => {
                            let target_field = flds
                                .iter()
                                .find(|f| f.name == field)
                                .ok_or_else(|| {
                                    format!(
                                        "{}: error: struct has no field named '{}'",
                                        self.current_file_path, field
                                    )
                                })?;
                            self.resolve_type(&target_field.ty)?
                        }
                        Type::Tuple(elements) => {
                            let idx: usize = field.parse().map_err(|_| {
                                format!(
                                    "{}: error: tuple access expects unsigned integer index, found '{}'",
                                    self.current_file_path, field
                                )
                            })?;
                            if idx >= elements.len() {
                                return Err(format!(
                                    "{}: error: tuple index {} out of bounds for tuple of length {}",
                                    self.current_file_path, idx, elements.len()
                                ));
                            }
                            self.resolve_type(&elements[idx])?
                        }
                        other => {
                            return Err(format!(
                                "{}: error: cannot assign to field '{}' of non-struct type {}",
                                self.current_file_path, field, other
                            ));
                        }
                    };

                    self.check_lvalue_mutability(base.as_ref())?;

                    let mut val_ty = self.type_of_expression(value)?;
                    val_ty = self.coerce_expression_to_type(value, &val_ty, &target_ty)?;
                    if !self.are_types_compatible(&val_ty, &target_ty)? {
                        return Err(format!(
                            "{}: error: type mismatch assigning to field '{}': expected {}, found {}",
                            self.current_file_path, field, target_ty, val_ty
                        ));
                    }
                    if is_context_base {
                        if let Some(info_mut) = self.lookup_binding_mut("@ctx") {
                            info_mut.is_initialized = true;
                        }
                    }
                    Ok(Type::Symbol("none".to_string()))
                }
                _ => Err(format!(
                    "{}: error: invalid assignment target: only variables, pointer dereferences ('ptr.*'), and struct fields are supported as assignment targets",
                    self.current_file_path
                )),
            },

            Expression::Repeat {
                count,
                binder,
                body,
            } => {
                let raw_count_ty = self.type_of_expression(count)?;
                let count_ty = self.resolve_type(&raw_count_ty)?;

                if !Self::is_integer_type(&count_ty) {
                    return Err(format!(
                        "{}: error: repeat count must be an integer, found {}",
                        self.current_file_path, count_ty
                    ));
                }

                let scopes_before_loop = self.local_scopes.clone();
                if let Some(binder_name) = binder {
                    self.enter_scope();
                    self.local_scopes.last_mut().unwrap().insert(
                        binder_name.clone(),
                        BindingInfo {
                            ty: count_ty.clone(),
                            is_mutable: false,
                            is_initialized: true,
                            may_point_to_stack: false,
                        },
                    );
                }

                self.loop_depth += 1;
                let body_result = self.type_of_expression(body);
                self.loop_depth -= 1;
                self.restore_initialization_state(scopes_before_loop);
                body_result?;
                Ok(Type::Symbol("none".to_string()))
            }

            Expression::RepeatWhile {
                condition,
                binder,
                body,
            } => {
                let scopes_before_loop = self.local_scopes.clone();
                if let Some(binder_name) = binder {
                    self.enter_scope();
                    self.local_scopes.last_mut().unwrap().insert(
                        binder_name.clone(),
                        BindingInfo {
                            ty: Type::USize,
                            is_mutable: false,
                            is_initialized: true,
                            may_point_to_stack: false,
                        },
                    );
                }

                let raw_cond_ty = self.type_of_expression(condition)?;
                let cond_ty = self.resolve_type(&raw_cond_ty)?;

                if !self.is_bool_type(&cond_ty)? {
                    return Err(format!(
                        "{}: error: while condition must evaluate to Bool (:true | :false), found {}",
                        self.current_file_path, self.display_type(&cond_ty)
                    ));
                }

                self.loop_depth += 1;
                let body_result = self.type_of_expression(body);
                self.loop_depth -= 1;
                self.restore_initialization_state(scopes_before_loop);
                body_result?;
                Ok(Type::Symbol("none".to_string()))
            }

            Expression::RepeatUntil {
                condition,
                binder,
                body,
            } => {
                let scopes_before_loop = self.local_scopes.clone();
                if let Some(binder_name) = binder {
                    self.enter_scope();
                    self.local_scopes.last_mut().unwrap().insert(
                        binder_name.clone(),
                        BindingInfo {
                            ty: Type::USize,
                            is_mutable: false,
                            is_initialized: true,
                            may_point_to_stack: false,
                        },
                    );
                }

                self.loop_depth += 1;
                let body_result = self.type_of_expression(body);
                self.loop_depth -= 1;
                let raw_cond_ty = self.type_of_expression(condition)?;
                let cond_ty = self.resolve_type(&raw_cond_ty)?;

                if !self.is_bool_type(&cond_ty)? {
                    return Err(format!(
                        "{}: error: until condition must evaluate to Bool (:true | :false), found {}",
                        self.current_file_path, self.display_type(&cond_ty)
                    ));
                }

                self.restore_initialization_state(scopes_before_loop);
                body_result?;
                Ok(Type::Symbol("none".to_string()))
            }

            Expression::For {
                iterable,
                binder,
                body,
            } => {
                let raw_iter_ty = self.type_of_expression(iterable)?;
                let iter_ty = self.resolve_type(&raw_iter_ty)?;

                let element_ty = match &iter_ty {
                    Type::Array { element, .. } => self.resolve_type(element)?,
                    other if self.is_slice_type(other)? => {
                        let elem = self.slice_element_type(other)?;
                        self.resolve_type(&elem)?
                    }
                    other => {
                        return Err(format!(
                            "{}: error: for loop expects slice or array iterable, found {}",
                            self.current_file_path, other
                        ));
                    }
                };

                let scopes_before_loop = self.local_scopes.clone();
                if let Some(binder_name) = binder {
                    self.enter_scope();
                    self.local_scopes.last_mut().unwrap().insert(
                        binder_name.clone(),
                        BindingInfo {
                            ty: element_ty,
                            is_mutable: false,
                            is_initialized: true,
                            may_point_to_stack: false,
                        },
                    );
                }

                self.loop_depth += 1;
                let body_result = self.type_of_expression(body);
                self.loop_depth -= 1;
                self.restore_initialization_state(scopes_before_loop);
                body_result?;
                Ok(Type::Symbol("none".to_string()))
            }

            Expression::If { arms } => {
                let has_else = arms
                    .last()
                    .map(|arm| matches!(arm.condition, IfCondition::Else))
                    .unwrap_or(false);
                if !has_else {
                    arms.push(crate::syntax::IfArm {
                        condition: IfCondition::Else,
                        body: Box::new(Expression::Symbol("none".to_string())),
                    });
                }
                let num_arms = arms.len();

                let mut arm_types = Vec::new();
                let scopes_before_if = self.local_scopes.clone();
                let mut reachable_states = Vec::new();

                for (i, arm) in arms.iter_mut().enumerate() {
                    self.local_scopes = scopes_before_if.clone();
                    match &mut arm.condition {
                        IfCondition::Expression(cond) => {
                            let cond_ty = self.type_of_expression(cond)?;
                            if !self.is_bool_type(&cond_ty)? {
                                return Err(format!(
                                    "{}: error: if condition must evaluate to Bool (:true | :false), found {}",
                                    self.current_file_path, self.display_type(&cond_ty)
                                ));
                            }
                        }
                        IfCondition::Else => {
                            if i != num_arms - 1 {
                                return Err(format!(
                                    "{}: error: fallback 'else' arm must be the final arm in if",
                                    self.current_file_path
                                ));
                            }
                        }
                    }

                    let arm_ty = self.type_of_expression(&mut arm.body)?;
                    let resolved_arm_ty = self.resolve_type(&arm_ty)?;
                    arm_types.push(resolved_arm_ty.clone());

                    if resolved_arm_ty != Type::Never {
                        reachable_states.push(self.initialization_state());
                    }
                }

                self.local_scopes = scopes_before_if;
                if !reachable_states.is_empty() {
                    self.merge_initialization_states(&reachable_states);
                }

                let unified_return_ty = self.unify_to_sum_type(&arm_types)?;

                if let Type::Union(_) = unified_return_ty {
                    for (i, arm) in arms.iter_mut().enumerate() {
                        let arm_ty = &arm_types[i];
                        if arm_ty != &Type::Never && arm_ty != &unified_return_ty {
                            let orig = std::mem::replace(
                                &mut arm.body,
                                Box::new(Expression::Symbol("false".to_string())),
                            );
                            arm.body = Box::new(Expression::Cast {
                                expression: orig,
                                ty: unified_return_ty.clone(),
                            });
                        }
                    }
                }

                Ok(unified_return_ty)
            }

            Expression::Match {
                target,
                binding_name,
                arms,
            } => {
                let raw_target_ty = self.type_of_expression(target)?;
                let target_ty = self.resolve_type(&raw_target_ty)?;
                let aliases = self.alias_targets();

                if arms.is_empty() {
                    return Err(format!(
                        "{}: error: match expression must have at least one arm",
                        self.current_file_path
                    ));
                }

                let target_variants = match &target_ty {
                    Type::Union(vars) => vars.clone(),
                    _ => {
                        return Err(format!(
                            "{}: error: 'match' requires a union type, found {}",
                            self.current_file_path, target_ty
                        ));
                    }
                };

                let mut unhandled = target_variants.clone();
                let mut arm_types = Vec::new();
                let mut active_arms = Vec::new();

                for mut arm in std::mem::take(arms) {
                    if let Some(raw_ty) = &arm.variant_type {
                        let resolved = self.resolve_type(raw_ty)?;

                        let covered_variants = match &resolved {
                            Type::Union(inner) => inner.clone(),
                            single => vec![single.clone()],
                        };

                        let mut matching_covered = Vec::new();
                        for v in &covered_variants {
                            let mut matched_targets = Vec::new();
                            for tv in &target_variants {
                                if Self::types_compatible_with_aliases(tv, v, &aliases)
                                    && Self::types_compatible_with_aliases(v, tv, &aliases)
                                {
                                    matched_targets.push(tv.clone());
                                }
                            }
                            if matched_targets.is_empty() {
                                for tv in &unhandled {
                                    let is_symbol_to_str = matches!(tv, Type::Symbol(_))
                                        && Self::is_string_type_with_aliases(v, &aliases);
                                    if !is_symbol_to_str
                                        && Self::types_compatible_with_aliases(tv, v, &aliases)
                                    {
                                        matched_targets.push(tv.clone());
                                    }
                                }
                            }
                            for mt in matched_targets {
                                if !matching_covered.contains(&mt) {
                                    matching_covered.push(mt.clone());
                                }
                                if let Some(pos) = unhandled.iter().position(|u| {
                                    Self::types_compatible_with_aliases(u, &mt, &aliases)
                                        && Self::types_compatible_with_aliases(&mt, u, &aliases)
                                }) {
                                    unhandled.remove(pos);
                                }
                            }
                        }

                        if matching_covered.is_empty() {
                            continue;
                        }

                        let narrowed_ty = if matching_covered.len() == 1 {
                            matching_covered[0].clone()
                        } else {
                            Type::Union(matching_covered)
                        };
                        arm.variant_type = Some(narrowed_ty.clone());

                        self.enter_scope();
                        let may_point_to_stack = self.expr_may_point_to_stack(&arm.body);
                        self.local_scopes.last_mut().unwrap().insert(
                            binding_name.clone(),
                            BindingInfo {
                                ty: narrowed_ty,
                                is_mutable: false,
                                is_initialized: true,
                                may_point_to_stack,
                            },
                        );

                        let arm_res_ty = self.type_of_expression(&mut arm.body);
                        self.exit_scope();
                        let arm_ty = self.resolve_type(&arm_res_ty?)?;
                        arm_types.push(arm_ty);
                        active_arms.push(arm);
                    } else {
                        if unhandled.is_empty() {
                            continue;
                        }

                        let narrowed_ty = if unhandled.len() == 1 {
                            unhandled[0].clone()
                        } else {
                            let mut sorted_remaining = unhandled.clone();
                            sorted_remaining.sort_by_key(Self::canonical_type_key);
                            Type::Union(sorted_remaining)
                        };

                        arm.variant_type = Some(narrowed_ty.clone());
                        unhandled.clear();

                        self.enter_scope();
                        let may_point_to_stack = self.expr_may_point_to_stack(&arm.body);
                        self.local_scopes.last_mut().unwrap().insert(
                            binding_name.clone(),
                            BindingInfo {
                                ty: narrowed_ty,
                                is_mutable: false,
                                is_initialized: true,
                                may_point_to_stack,
                            },
                        );

                        let arm_res_ty = self.type_of_expression(&mut arm.body);
                        self.exit_scope();
                        let arm_ty = self.resolve_type(&arm_res_ty?)?;
                        arm_types.push(arm_ty);
                        active_arms.push(arm);
                    }
                }

                if !unhandled.is_empty() {
                    let missing_ty = if unhandled.len() == 1 {
                        unhandled[0].clone()
                    } else {
                        Type::Union(unhandled.clone())
                    };
                    let missing = self.display_type(&missing_ty);
                    return Err(format!(
                        "{}: error: non-exhaustive match expression: missing cases for {}",
                        self.current_file_path, missing
                    ));
                }

                *arms = active_arms;

                let unified_return_ty = self.unify_to_sum_type(&arm_types)?;

                if let Type::Union(_) = unified_return_ty {
                    for (i, arm) in arms.iter_mut().enumerate() {
                        let arm_ty = &arm_types[i];
                        if arm_ty != &Type::Never && arm_ty != &unified_return_ty {
                            let orig = std::mem::replace(
                                &mut arm.body,
                                Box::new(Expression::Symbol("false".to_string())),
                            );
                            arm.body = Box::new(Expression::Cast {
                                expression: orig,
                                ty: unified_return_ty.clone(),
                            });
                        }
                    }
                }

                Ok(unified_return_ty)
            }

            Expression::Array(elements) => {
                if elements.iter().any(|e| matches!(crate::syntax::unspanned_expression(e), Expression::Spread(_))) {
                    let mut expanded = Vec::new();
                    for el in elements.drain(..) {
                        let is_spread = matches!(crate::syntax::unspanned_expression(&el), Expression::Spread(_));
                        if is_spread {
                            let mut inner = match el {
                                Expression::Spread(inner) => *inner,
                                Expression::Spanned { expression, .. } => match *expression {
                                    Expression::Spread(inner) => *inner,
                                    _ => unreachable!(),
                                },
                                _ => unreachable!(),
                            };
                            let inner_ty = self.type_of_expression(&mut inner)?;
                            let resolved = self.resolve_type(&inner_ty)?;
                            match resolved {
                                Type::Array { size, .. } => {
                                    for i in 0..size {
                                        expanded.push(Expression::Index {
                                            expression: Box::new(inner.clone()),
                                            index: Box::new(Expression::Integer(i as i64)),
                                        });
                                    }
                                }
                                Type::Tuple(tys) => {
                                    for i in 0..tys.len() {
                                        expanded.push(Expression::Member {
                                            expression: Box::new(inner.clone()),
                                            field: i.to_string(),
                                        });
                                    }
                                }
                                _ => return Err(format!("{}: error: spread operator in array requires fixed-size array or tuple, found {}", self.current_file_path, resolved)),
                            }
                        } else {
                            expanded.push(el);
                        }
                    }
                    *elements = expanded;
                }

                if elements.is_empty() {
                    return Ok(Type::Array {
                        element: Box::new(Type::U8),
                        size: 0,
                    });
                }

                let mut elem_types = Vec::new();
                for element in elements.iter_mut() {
                    let t = self.type_of_expression(element)?;
                    elem_types.push(self.resolve_type(&t)?);
                }

                let unified_elem_ty = self.unify_to_sum_type(&elem_types)?;

                if let Type::Union(_) = unified_elem_ty {
                    for (i, element) in elements.iter_mut().enumerate() {
                        let el_ty = &elem_types[i];
                        if el_ty != &unified_elem_ty {
                            let orig = std::mem::replace(element, Expression::Symbol("false".to_string()));
                            *element = Expression::Cast {
                                expression: Box::new(orig),
                                ty: unified_elem_ty.clone(),
                            };
                        }
                    }
                }

                Ok(Type::Array {
                    element: Box::new(unified_elem_ty),
                    size: elements.len(),
                })
            }

            Expression::Binary {
                left,
                operator,
                right,
            } => {
                let raw_left = self.type_of_expression(left)?;
                let raw_right = self.type_of_expression(right)?;
                let mut left_type = self.resolve_type(&raw_left)?;
                let mut right_type = self.resolve_type(&raw_right)?;

                if !Self::is_integer_type(&left_type) || !Self::is_integer_type(&right_type) {
                    return Err(format!(
                        "{}: error: binary operator {} requires integer operands",
                        self.current_file_path, operator
                    ));
                }

                if left_type != right_type {
                    self.coerce_binary_operands_unambiguous(
                        left.as_mut(),
                        &mut left_type,
                        right.as_mut(),
                        &mut right_type,
                    );
                }

                if left_type != right_type {
                    return Err(format!(
                        "{}: error: binary operator {} requires matching types, found {} and {}",
                        self.current_file_path, operator, left_type, right_type
                    ));
                }

                Ok(left_type)
            }

            Expression::Comparison {
                left,
                operator,
                right,
            } => {
                let raw_left = self.type_of_expression(left)?;
                let raw_right = self.type_of_expression(right)?;
                let mut left_type = self.resolve_type(&raw_left)?;
                let mut right_type = self.resolve_type(&raw_right)?;
                let bool_type = Self::bool_type();

                if (self.is_bool_type(&left_type)? || self.is_bool_type(&right_type)?)
                    && (matches!(left_type, Type::Symbol(_))
                        || matches!(right_type, Type::Symbol(_))
                        || self.is_bool_type(&left_type)?
                        || self.is_bool_type(&right_type)?)
                {
                    if !matches!(
                        operator,
                        ComparisonOperator::Equal | ComparisonOperator::NotEqual
                    ) {
                        return Err(format!(
                            "{}: error: booleans and symbols only support equality comparisons ('=' and '!=')",
                            self.current_file_path
                        ));
                    }
                    if left_type != bool_type && self.is_bool_type(&left_type)? {
                        let orig = std::mem::replace(left.as_mut(), Expression::Symbol("false".to_string()));
                        *left = Box::new(Expression::Cast {
                            expression: Box::new(orig),
                            ty: bool_type.clone(),
                        });
                        left_type = bool_type.clone();
                    }
                    if right_type != bool_type && self.is_bool_type(&right_type)? {
                        let orig = std::mem::replace(right.as_mut(), Expression::Symbol("false".to_string()));
                        *right = Box::new(Expression::Cast {
                            expression: Box::new(orig),
                            ty: bool_type.clone(),
                        });
                        right_type = bool_type.clone();
                    }
                    if left_type == right_type {
                        return Ok(bool_type);
                    }
                }

                if matches!(left_type, Type::Symbol(_)) || matches!(right_type, Type::Symbol(_)) {
                    if !matches!(
                        operator,
                        ComparisonOperator::Equal | ComparisonOperator::NotEqual
                    ) {
                        return Err(format!(
                            "{}: error: symbols only support equality comparisons ('=' and '!=')",
                            self.current_file_path
                        ));
                    }
                    if left_type != right_type {
                        return Err(format!(
                            "{}: error: cannot compare distinct symbol types: {} and {}",
                            self.current_file_path, left_type, right_type
                        ));
                    }
                    return Ok(bool_type);
                }

                if left_type != right_type {
                    self.coerce_binary_operands_unambiguous(
                        left.as_mut(),
                        &mut left_type,
                        right.as_mut(),
                        &mut right_type,
                    );
                }

                if left_type != right_type {
                    return Err(format!(
                        "{}: error: comparison operator requires matching types, found {} and {}",
                        self.current_file_path, left_type, right_type
                    ));
                }

                Ok(bool_type)
            }

            Expression::Cast { .. } => {
                let (source_type, resolved_target, desugar_info) = {
                    let Expression::Cast {
                        expression: inner_expr,
                        ty,
                    } = expression
                    else {
                        unreachable!()
                    };
                    let raw_source = self.type_of_expression(inner_expr)?;
                    let source_type = self.resolve_type(&raw_source)?;
                    self.validate_user_type(ty)?;
                    let resolved_target = self.resolve_type(ty)?;
                    *ty = resolved_target.clone();

                    let desugar_info = if let Type::Union(source_variants) = &source_type {
                        if &source_type != &resolved_target {
                            let target_members: Vec<Type> = match &resolved_target {
                                Type::Union(members) => members.clone(),
                                scalar => vec![scalar.clone()],
                            };
                            let aliases = self.alias_targets();
                            let mut arm_mappings = Vec::with_capacity(source_variants.len());
                            for s_v in source_variants {
                                if let Some(target_member) = Self::find_target_member_for_downcast(
                                    s_v,
                                    &target_members,
                                    &aliases,
                                ) {
                                    arm_mappings.push((s_v.clone(), target_member));
                                } else {
                                    return Err(format!(
                                        "{}: error: unsupported cast from {} to {}",
                                        self.current_file_path, source_type, resolved_target
                                    ));
                                }
                            }
                            Some(arm_mappings)
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    (source_type, resolved_target, desugar_info)
                };

                if let Some(arm_mappings) = desugar_info {
                    self.counter += 1;
                    let binding_name = format!("__z{}", self.counter);
                    let mut arms = Vec::with_capacity(arm_mappings.len());
                    for (s_v, t_m) in arm_mappings {
                        let body = if t_m == resolved_target {
                            Box::new(Expression::Cast {
                                expression: Box::new(Expression::Identifier(binding_name.clone())),
                                ty: resolved_target.clone(),
                            })
                        } else {
                            Box::new(Expression::Cast {
                                expression: Box::new(Expression::Cast {
                                    expression: Box::new(Expression::Identifier(
                                        binding_name.clone(),
                                    )),
                                    ty: t_m,
                                }),
                                ty: resolved_target.clone(),
                            })
                        };
                        arms.push(MatchArm {
                            variant_type: Some(s_v),
                            body,
                        });
                    }

                    let orig_inner = match std::mem::replace(expression, Expression::Symbol("false".to_string()))
                    {
                        Expression::Cast { expression: inner, .. } => inner,
                        _ => unreachable!(),
                    };

                    *expression = Expression::Match {
                        target: orig_inner,
                        binding_name,
                        arms,
                    };

                    return self.type_of_expression(expression);
                }

                if let Type::Union(target_vars) = &resolved_target {
                    if Self::castable_union_variant_with_aliases(&source_type, target_vars, &self.alias_targets()).is_none() {
                        return Err(format!(
                            "{}: error: cannot uniquely promote {} into union {}",
                            self.current_file_path, source_type, resolved_target
                        ));
                    }
                } else if !Self::is_supported_cast_with_aliases(
                    &source_type,
                    &resolved_target,
                    &self.alias_targets(),
                ) {
                    return Err(format!(
                        "{}: error: unsupported cast from {} to {}",
                        self.current_file_path, source_type, resolved_target
                    ));
                }
                Ok(resolved_target)
            }

            Expression::Call { target, arguments } => {
                if let Expression::Member { expression: receiver, field } = target.as_mut() {
                    let is_fn_in_scope = crate::syntax::is_intrinsic_function(field)
                        || self.scope.definitions.contains_key(field)
                        || self.scope.lookup_extern(field).is_some()
                        || self.resolved_definitions.contains_key(field);

                    let has_field = if let Ok(raw_recv_ty) = self.type_of_expression(receiver) {
                        if let Ok(res_recv_ty) = self.resolve_type(&raw_recv_ty) {
                            match res_recv_ty {
                                Type::Struct(flds) => flds.iter().any(|f| f.name == *field),
                                Type::Pointer { element, .. } => {
                                    if let Ok(elem_ty) = self.resolve_type(&element) {
                                        if let Type::Struct(flds) = elem_ty {
                                            flds.iter().any(|f| f.name == *field)
                                        } else {
                                            false
                                        }
                                    } else {
                                        false
                                    }
                                }
                                Type::Tuple(elements) => {
                                    if let Ok(idx) = field.parse::<usize>() {
                                        idx < elements.len()
                                    } else {
                                        false
                                    }
                                }
                                _ => false,
                            }
                        } else {
                            false
                        }
                    } else {
                        false
                    };

                    if is_fn_in_scope && !has_field {
                        // UFCS fallback: receiver.method(args...) -> method(receiver, args...)
                        let field_name = field.clone();
                        let recv = *receiver.clone();
                        let mut new_args = vec![recv];
                        new_args.append(arguments);
                        *expression = Expression::Call {
                            target: Box::new(Expression::Identifier(field_name)),
                            arguments: new_args,
                        };
                        return self.type_of_expression(expression);
                    }
                }

                if arguments.iter().any(|e| matches!(crate::syntax::unspanned_expression(e), Expression::Spread(_))) {
                    let mut expanded = Vec::new();
                    for el in arguments.drain(..) {
                        let is_spread = matches!(crate::syntax::unspanned_expression(&el), Expression::Spread(_));
                        if is_spread {
                            let mut inner = match el {
                                Expression::Spread(inner) => *inner,
                                Expression::Spanned { expression, .. } => match *expression {
                                    Expression::Spread(inner) => *inner,
                                    _ => unreachable!(),
                                },
                                _ => unreachable!(),
                            };
                            let inner_ty = self.type_of_expression(&mut inner)?;
                            let resolved = self.resolve_type(&inner_ty)?;
                            match resolved {
                                Type::Array { size, .. } => {
                                    for i in 0..size {
                                        expanded.push(Expression::Index {
                                            expression: Box::new(inner.clone()),
                                            index: Box::new(Expression::Integer(i as i64)),
                                        });
                                    }
                                }
                                Type::Tuple(tys) => {
                                    for i in 0..tys.len() {
                                        expanded.push(Expression::Member {
                                            expression: Box::new(inner.clone()),
                                            field: i.to_string(),
                                        });
                                    }
                                }
                                _ => return Err(format!("{}: error: spread operator in function arguments requires fixed-size array or tuple, found {}", self.current_file_path, resolved)),
                            }
                        } else {
                            expanded.push(el);
                        }
                    }
                    *arguments = expanded;
                }

                if let Expression::Identifier(name) = crate::syntax::unspanned_expression(target) {
                    if name == "AsTypeOf!" && arguments.len() == 2 {
                        let target_expr = arguments.pop().unwrap();
                        let src_expr = arguments.pop().unwrap();
                        *expression = Expression::AsTypeOf {
                            expression: Box::new(src_expr),
                            target: Box::new(target_expr),
                        };
                        return self.type_of_expression(expression);
                    }
                    if name == "SizeOf!" && arguments.len() == 1 {
                        let src_expr = arguments.pop().unwrap();
                        *expression = Expression::SizeOf(Box::new(src_expr));
                        return self.type_of_expression(expression);
                    }
                }

                let raw_target_ty = self.type_of_expression(target)?;
                let target_type = self.resolve_type(&raw_target_ty)?;

                let (param_types, return_type, is_variadic, target_uses_ctx) = match &target_type {
                    Type::Function {
                        parameters,
                        return_type,
                        is_variadic,
                        uses_ctx,
                        ..
                    } => (parameters.clone(), *return_type.clone(), *is_variadic, *uses_ctx),
                    _ => {
                        return Err(format!(
                            "{}: error: cannot call non-function type {}",
                            self.current_file_path, self.display_type(&target_type)
                        ));
                    }
                };

                let callee_uses_ctx = target_uses_ctx
                    || if let Expression::Identifier(fn_name) = crate::syntax::unspanned_expression(target) {
                        self.scope
                            .lookup_definition(fn_name)
                            .and_then(|d| d.signature.as_ref())
                            .map(|s| s.uses_ctx)
                            .unwrap_or(false)
                    } else {
                        false
                    };
                if callee_uses_ctx {
                    if let Some(info) = self.lookup_binding("@ctx") {
                        if !info.is_initialized {
                            return Err(format!(
                                "{}: error: '@ctx' must be initialized before calling function requiring '@ctx'",
                                self.current_file_path
                            ));
                        }
                    }
                }

                if is_variadic {
                    if arguments.len() < param_types.len() {
                        return Err(format!(
                            "{}: error: variadic call expects at least {} arguments, found {}",
                            self.current_file_path,
                            param_types.len(),
                            arguments.len()
                        ));
                    }
                } else if arguments.len() != param_types.len() {
                    return Err(format!(
                        "{}: error: call expects {} arguments, found {}",
                        self.current_file_path,
                        param_types.len(),
                        arguments.len()
                    ));
                }

                for (arg, expected_ty) in arguments.iter_mut().zip(param_types.iter()) {
                    let res_expected = self.resolve_type(expected_ty)?;
                    let mut arg_ty = self.type_of_expression(arg)?;
                    arg_ty = self.coerce_expression_to_type(arg, &arg_ty, &res_expected)?;

                    if !self.are_types_compatible(&arg_ty, &res_expected)? {
                        return Err(format!(
                            "{}: error: argument type mismatch: expected {}, found {}",
                            self.current_file_path,
                            self.display_type(expected_ty),
                            self.display_type(&arg_ty)
                        ));
                    }
                }

                for arg in arguments.iter_mut().skip(param_types.len()) {
                    let _ = self.type_of_expression(arg)?;
                }

                Ok(return_type)
            }

            Expression::Index { expression, index } => {
                let raw_expr_ty = self.type_of_expression(expression)?;
                let expression_type = self.resolve_type(&raw_expr_ty)?;
                let raw_idx_ty = self.type_of_expression(index)?;
                let index_type = self.resolve_type(&raw_idx_ty)?;

                if !Self::is_integer_type(&index_type) {
                    return Err(format!(
                        "{}: error: array index must be an integer",
                        self.current_file_path
                    ));
                }

                match expression_type {
                    Type::Array { element, .. } => Ok(*element),
                    Type::Pointer { element, .. } => Ok(*element),
                    ref other if self.is_slice_type(other)? => {
                        let elem = self.slice_element_type(other)?;
                        Ok(elem)
                    }
                    other => Err(format!(
                        "{}: error: cannot index value of type {}",
                        self.current_file_path,
                        self.display_type(&other)
                    )),
                }
            }

            Expression::Dereference(expression) => {
                let raw_pointer_type = self.type_of_expression(expression)?;
                match self.resolve_type(&raw_pointer_type)? {
                    Type::Pointer { element, .. } => {
                        if *element == Type::Opaque {
                            return Err(format!(
                                "{}: error: cannot dereference untyped pointer 'opaque.&'",
                                self.current_file_path
                            ));
                        }
                        Ok(*element)
                    }
                    Type::Function { .. } => Ok(raw_pointer_type),
                    other => Err(format!(
                        "{}: error: cannot dereference non-pointer type {}",
                        self.current_file_path, other
                    )),
                }
            }

            Expression::Member { expression, field } => {
                let raw_expr_type = self.type_of_expression(expression)?;
                let expr_type = self.resolve_type(&raw_expr_type)?;

                if field == "SizeOf!" {
                    let has_field = match &expr_type {
                        Type::Struct(fields) => fields.iter().any(|f| f.name == *field),
                        Type::Pointer { element, .. } => {
                            if let Ok(elem_ty) = self.resolve_type(element) {
                                if let Type::Struct(fields) = elem_ty {
                                    fields.iter().any(|f| f.name == *field)
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        }
                        _ => false,
                    };
                    if !has_field {
                        return Ok(Type::USize);
                    }
                }

                match expr_type {
                    Type::Struct(fields) => {
                        if let Some(f) = fields.iter().find(|f| f.name == *field) {
                            Ok(f.ty.clone())
                        } else {
                            Err(format!(
                                "{}: error: struct has no field named '{}'",
                                self.current_file_path, field
                            ))
                        }
                    }
                    Type::Tuple(elements) => {
                        let idx: usize = field.parse().map_err(|_| {
                            format!(
                                "{}: error: tuple access expects unsigned integer index, found '{}'",
                                self.current_file_path, field
                            )
                        })?;
                        if idx >= elements.len() {
                            return Err(format!(
                                "{}: error: tuple index {} out of bounds for tuple of length {}",
                                self.current_file_path, idx, elements.len()
                            ));
                        }
                        Ok(elements[idx].clone())
                    }
                    Type::Array { element, .. } => match field.as_str() {
                        "ptr" => Ok(Type::Pointer {
                            element,
                            is_mut: false,
                        }),
                        "len" => Ok(Type::USize),
                        _ => Err(format!(
                            "{}: error: unknown array member '.{}'",
                            self.current_file_path, field
                        )),
                    },
                    other => Err(format!(
                        "{}: error: member access '.{}' unsupported on type {}",
                        self.current_file_path, field, other
                    )),
                }
            }

            Expression::AddressOf { expression, is_mut } => {
                if *is_mut {
                    self.check_lvalue_mutability(expression.as_ref())?;
                }
                let target_ty = match expression.as_mut() {
                    Expression::Index { .. } => {
                        self.type_of_expression(expression)?
                    }
                    Expression::Dereference(pointer_expression) => {
                        let pointer_type = self.type_of_expression(pointer_expression)?;
                        match self.resolve_type(&pointer_type)? {
                            Type::Pointer { element, .. } if *element == Type::Opaque => {
                                return Err(format!(
                                    "{}: error: cannot dereference untyped pointer 'opaque.&'",
                                    self.current_file_path
                                ));
                            }
                            Type::Pointer { element, .. } => *element,
                            other => {
                                return Err(format!(
                                    "{}: error: cannot take address of dereference of {}",
                                    self.current_file_path, other
                                ));
                            }
                        }
                    }
                    Expression::Identifier(name) => {
                        if let Some(info) = self.lookup_binding(name) {
                            info.ty
                        } else if let Some(ty) = self.resolved_definitions.get(name) {
                            return Ok(ty.clone());
                        } else if self.scope.definitions.contains_key(name) {
                            let def_ty = self.resolve_definition(name)?;
                            return Ok(def_ty);
                        } else if let Some(ext) = self.scope.lookup_extern(name) {
                            let param_types = ext
                                .signature
                                .parameters
                                .iter()
                                .map(|p| self.resolve_type(&p.ty))
                                .collect::<Result<Vec<_>, _>>()?;
                            let ret_ty = self.resolve_type(ext.signature.return_type.as_ref())?;
                            return Ok(Type::Function {
                                parameters: param_types,
                                return_type: Box::new(ret_ty),
                                is_variadic: ext.signature.is_variadic,
                                uses_ctx: false,
                            });
                        } else {
                            return Err(format!(
                                "{}: error: cannot take address of unknown variable or function '{}'",
                                self.current_file_path, name
                            ));
                        }
                    }
                    Expression::Member { .. } => {
                        self.type_of_expression(expression)?
                    }
                    Expression::Context => {
                        self.type_of_expression(expression)?
                    }
                    _ => {
                        return Err(format!(
                            "{}: error: address-of requires an lvalue (variable, struct member, array index, or dereference)",
                            self.current_file_path
                        ));
                    }
                };
                Ok(Type::Pointer {
                    element: Box::new(target_ty),
                    is_mut: *is_mut,
                })
            }

            Expression::BoxValue(inner) => {
                let _ = self.type_of_expression(inner)?;
                Ok(Self::generic_type())
            }

            Expression::SizeOf(inner) => {
                let _ = self.type_of_expression(inner)?;
                Ok(Type::USize)
            }

            Expression::AsTypeOf { expression: inner, target } => {
                let source_type = self.type_of_expression(inner)?;
                let target_type = self.type_of_expression(target)?;
                let resolved_target = self.resolve_type(&target_type)?;

                let coerced_source = self.coerce_expression_to_type(inner, &source_type, &resolved_target)?;
                if !Self::is_supported_cast_with_aliases(&coerced_source, &resolved_target, &self.alias_targets()) {
                    return Err(format!(
                        "{}: error: unsupported cast from {} to {}",
                        self.current_file_path, coerced_source, resolved_target
                    ));
                }

                *expression = Expression::Cast {
                    expression: inner.clone(),
                    ty: resolved_target.clone(),
                };
                self.type_of_expression(expression)
            }

            Expression::Slice(expr) => {
                let ty = self.type_of_expression(expr)?;
                let resolved = self.resolve_type(&ty)?;
                match resolved {
                    Type::Array { element, .. } => {
                        Ok(Type::Struct(vec![
                            StructFieldType {
                                name: "ptr".to_string(),
                                ty: Type::Pointer {
                                    element,
                                    is_mut: false,
                                },
                            },
                            StructFieldType {
                                name: "len".to_string(),
                                ty: Type::USize,
                            },
                        ]))
                    }
                    Type::Tuple(elements) => {
                        if elements.is_empty() {
                            return Err(format!(
                                "{}: error: slice cannot be created from an empty tuple",
                                self.current_file_path
                            ));
                        }
                        let first = &elements[0];
                        for elem in &elements[1..] {
                            if !self.are_types_compatible(elem, first)? {
                                return Err(format!(
                                    "{}: error: slice on tuple requires all elements to have compatible types, expected {}, found {}",
                                    self.current_file_path, first, elem
                                ));
                            }
                        }
                        Ok(Type::Struct(vec![
                            StructFieldType {
                                name: "ptr".to_string(),
                                ty: Type::Pointer {
                                    element: Box::new(first.clone()),
                                    is_mut: false,
                                },
                            },
                            StructFieldType {
                                name: "len".to_string(),
                                ty: Type::USize,
                            },
                        ]))
                    }
                    other => Err(format!(
                        "{}: error: slice requires an array or tuple, found {}",
                        self.current_file_path, other
                    )),
                }
            }
        }
    }

}
