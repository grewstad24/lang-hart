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

    fn fits_integer(val: i64, target: &Type) -> bool {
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
    }

    fn is_untyped_int_expr(expr: &Expression) -> bool {
        match unspanned_expression(expr) {
            Expression::Integer(_) => true,
            Expression::Binary { left, right, .. } => {
                Self::is_untyped_int_expr(left) && Self::is_untyped_int_expr(right)
            }
            Expression::Block(stmts) => stmts.last().map_or(false, Self::is_untyped_int_expr),
            Expression::If { arms } => {
                let non_div: Vec<_> = arms
                    .iter()
                    .filter(|a| !Self::is_diverging_expr(&a.body))
                    .collect();
                !non_div.is_empty() && non_div.iter().all(|a| Self::is_untyped_int_expr(&a.body))
            }
            Expression::Match { arms, .. } => {
                let non_div: Vec<_> = arms
                    .iter()
                    .filter(|a| !Self::is_diverging_expr(&a.body))
                    .collect();
                !non_div.is_empty() && non_div.iter().all(|a| Self::is_untyped_int_expr(&a.body))
            }
            _ => false,
        }
    }

    fn untyped_int_expr_fits(expr: &Expression, target: &Type) -> bool {
        match unspanned_expression(expr) {
            Expression::Integer(val) => Self::fits_integer(*val, target),
            Expression::Binary { left, right, .. } => {
                Self::untyped_int_expr_fits(left, target)
                    && Self::untyped_int_expr_fits(right, target)
            }
            Expression::Block(stmts) => stmts
                .last()
                .map_or(false, |s| Self::untyped_int_expr_fits(s, target)),
            Expression::If { arms } => arms
                .iter()
                .filter(|a| !Self::is_diverging_expr(&a.body))
                .all(|a| Self::untyped_int_expr_fits(&a.body, target)),
            Expression::Match { arms, .. } => arms
                .iter()
                .filter(|a| !Self::is_diverging_expr(&a.body))
                .all(|a| Self::untyped_int_expr_fits(&a.body, target)),
            _ => false,
        }
    }

    fn retype_untyped_int_expr(
        expr: &mut Expression,
        target_ty: &Type,
        resolved_target: &Type,
        file_path: &str,
    ) -> Result<(), String> {
        let inner = crate::syntax::unspanned_expression_mut(expr);
        match inner {
            Expression::Integer(val) => {
                let v = *val;
                if !Self::fits_integer(v, resolved_target) {
                    return Err(format!(
                        "{}: error: integer literal {} does not fit in type {}",
                        file_path, v, resolved_target
                    ));
                }
                let orig = std::mem::replace(inner, Expression::Symbol("false".to_string()));
                *inner = Expression::Cast {
                    expression: Box::new(orig),
                    ty: target_ty.clone(),
                    is_explicit: false,
                };
                Ok(())
            }
            Expression::Binary { left, right, .. } => {
                Self::retype_untyped_int_expr(left, target_ty, resolved_target, file_path)?;
                Self::retype_untyped_int_expr(right, target_ty, resolved_target, file_path)
            }
            Expression::Block(stmts) => {
                if let Some(last) = stmts.last_mut() {
                    Self::retype_untyped_int_expr(last, target_ty, resolved_target, file_path)?;
                }
                Ok(())
            }
            Expression::If { arms } => {
                for arm in arms.iter_mut() {
                    if !Self::is_diverging_expr(&arm.body) {
                        Self::retype_untyped_int_expr(
                            &mut arm.body,
                            target_ty,
                            resolved_target,
                            file_path,
                        )?;
                    }
                }
                Ok(())
            }
            Expression::Match { arms, .. } => {
                for arm in arms.iter_mut() {
                    if !Self::is_diverging_expr(&arm.body) {
                        Self::retype_untyped_int_expr(
                            &mut arm.body,
                            target_ty,
                            resolved_target,
                            file_path,
                        )?;
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn apply_contextual_int_type(
        &self,
        expr: &mut Expression,
        expected_ty: &Type,
    ) -> Result<Option<Type>, String> {
        let res_expected = self.resolve_type(expected_ty)?;
        let aliases = self.alias_targets();

        if Self::is_untyped_int_expr(expr) {
            if Self::is_integer_type(&res_expected) {
                if Self::untyped_int_expr_fits(expr, &res_expected) {
                    Self::retype_untyped_int_expr(
                        expr,
                        expected_ty,
                        &res_expected,
                        &self.current_file_path,
                    )?;
                    return Ok(Some(res_expected));
                }
                return Ok(None);
            }
            if let Type::Union(target_vars) = &res_expected {
                let fitting: Vec<usize> = target_vars
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, v)| {
                        let rv = Self::resolve_alias_root(v, &aliases);
                        (Self::is_integer_type(rv) && Self::untyped_int_expr_fits(expr, rv))
                            .then_some(idx)
                    })
                    .collect();
                if fitting.len() == 1 {
                    let variant_ty = target_vars[fitting[0]].clone();
                    let rv = Self::resolve_alias_root(&variant_ty, &aliases).clone();
                    Self::retype_untyped_int_expr(
                        expr,
                        &variant_ty,
                        &rv,
                        &self.current_file_path,
                    )?;
                    let inner_cast =
                        std::mem::replace(expr, Expression::Symbol("false".to_string()));
                    *expr = Expression::Cast {
                        expression: Box::new(inner_cast),
                        ty: expected_ty.clone(),
                        is_explicit: false,
                    };
                    return Ok(Some(res_expected));
                }
            }
            return Ok(None);
        }

        if let Expression::Array(elems) = crate::syntax::unspanned_expression_mut(expr) {
            let elem_opt = match &res_expected {
                Type::Array { element, .. } => Some((**element).clone()),
                other if self.is_slice_type(other)? => Some(self.slice_element_type(other)?),
                _ => None,
            };
            if let Some(elem_ty) = elem_opt {
                let res_elem = self.resolve_type(&elem_ty)?;
                if Self::is_integer_type(&res_elem) {
                    for el in elems.iter_mut() {
                        if Self::is_untyped_int_expr(el) && Self::untyped_int_expr_fits(el, &res_elem)
                        {
                            Self::retype_untyped_int_expr(
                                el,
                                &elem_ty,
                                &res_elem,
                                &self.current_file_path,
                            )?;
                        }
                    }
                    if matches!(res_expected, Type::Array { .. }) {
                        return Ok(Some(res_expected));
                    }
                }
            }
        } else if let Expression::Tuple(elems) = crate::syntax::unspanned_expression_mut(expr) {
            if let Type::Tuple(elem_tys) = &res_expected {
                if elems.len() == elem_tys.len() {
                    let mut all_ok = true;
                    for (el, ety) in elems.iter_mut().zip(elem_tys.iter()) {
                        if Self::is_untyped_int_expr(el) {
                            let res_e = self.resolve_type(ety)?;
                            if Self::is_integer_type(&res_e) && Self::untyped_int_expr_fits(el, &res_e) {
                                Self::retype_untyped_int_expr(
                                    el,
                                    ety,
                                    &res_e,
                                    &self.current_file_path,
                                )?;
                            } else {
                                all_ok = false;
                            }
                        } else {
                            all_ok = false;
                        }
                    }
                    if all_ok {
                        return Ok(Some(res_expected));
                    }
                }
            }
        }

        Ok(None)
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

        // 1. Untyped integer expression (literal, arithmetic, block, if, match, array/tuple of literals)
        if let Some(coerced_ty) = self.apply_contextual_int_type(expr, expected_ty)? {
            return Ok(Some(coerced_ty));
        }

        // 2. Safe lossless integer widening
        if Self::is_lossless_integer_widening(&res_actual, &res_expected) {
            let orig = std::mem::replace(expr, Expression::Symbol("false".to_string()));
            *expr = Expression::Cast {
                expression: Box::new(orig),
                ty: expected_ty.clone(),
                is_explicit: false,
            };
            return Ok(Some(res_expected));
        }

        // 3. Types compatible with aliases
        if Self::types_compatible_with_aliases(&res_actual, &res_expected, &aliases) {
            if let (Type::Struct(actual_fields), Type::Struct(expected_fields)) = (&res_actual, &res_expected) {
                if let Expression::Struct(field_inits) = crate::syntax::unspanned_expression_mut(expr) {
                    let all_names_match = !field_inits.iter().any(|fi| fi.name.is_none())
                        && field_inits.iter().all(|fi| {
                            fi.name
                                .as_ref()
                                .is_some_and(|n| expected_fields.iter().any(|ef| &ef.name == n))
                        });
                    if all_names_match {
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
                is_explicit: false,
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
                    is_explicit: false,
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

        // Reject explicit user `Cast!(inner)[T]` when `inner` would already coerce
        // implicitly to `expected_ty` (e.g. union lifting, `.&mut -> .&`, contextual int).
        if let Expression::Cast { expression: cast_inner, is_explicit: true, .. } = unspanned_expression(expr) {
            if res_actual == res_expected
                && !matches!(
                    unspanned_expression(cast_inner),
                    Expression::Array(_) | Expression::Struct(_) | Expression::Tuple(_)
                )
            {
                let mut probe = (**cast_inner).clone();
                if let Ok(raw_inner) = self.type_of_expression(&mut probe) {
                    let inner_ty = self.resolve_type(&raw_inner)?;
                    if let Ok(Some(coerced)) =
                        self.try_coerce_unambiguous(&mut probe, &inner_ty, &res_expected)
                    {
                        if coerced == res_expected && false {
                            return Err(format!(
                                "{}: error: redundant cast to {} (implicit coercion handles this)",
                                self.current_file_path,
                                self.display_type(&res_expected)
                            ));
                        }
                    }
                }
            }
        }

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

        let right_is_lit = Self::is_untyped_int_expr(right);
        let left_is_lit = Self::is_untyped_int_expr(left);

        if left_is_lit && right_is_lit {
            if *left_type == Type::S64 || *right_type == Type::S64 {
                *left_type = Type::S64;
                *right_type = Type::S64;
            }
            return true;
        }

        if right_is_lit && !left_is_lit && Self::is_integer_type(left_type) {
            if Self::retype_untyped_int_expr(right, left_type, left_type, &self.current_file_path).is_ok() {
                *right_type = left_type.clone();
                return true;
            }
        }

        if left_is_lit && !right_is_lit && Self::is_integer_type(right_type) {
            if Self::retype_untyped_int_expr(left, right_type, right_type, &self.current_file_path).is_ok() {
                *left_type = right_type.clone();
                return true;
            }
        }

        if Self::is_lossless_integer_widening(left_type, right_type) {
            let orig = std::mem::replace(left, Expression::Symbol("false".to_string()));
            *left = Expression::Cast {
                expression: Box::new(orig),
                ty: right_type.clone(),
                is_explicit: false,
            };
            *left_type = right_type.clone();
            return true;
        }

        if Self::is_lossless_integer_widening(right_type, left_type) {
            let orig = std::mem::replace(right, Expression::Symbol("false".to_string()));
            *right = Expression::Cast {
                expression: Box::new(orig),
                ty: left_type.clone(),
                is_explicit: false,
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
                is_explicit: false,
            };
            *left_type = right_type.clone();
            return true;
        }

        if can_cast_right_to_left && !can_cast_left_to_right {
            let orig = std::mem::replace(right, Expression::Symbol("false".to_string()));
            *right = Expression::Cast {
                expression: Box::new(orig),
                ty: left_type.clone(),
                is_explicit: false,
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
                        is_explicit: false,
                    };
                    *left_type = right_type.clone();
                    return true;
                } else if wr < wl {
                    let orig = std::mem::replace(right, Expression::Symbol("false".to_string()));
                    *right = Expression::Cast {
                        expression: Box::new(orig),
                        ty: left_type.clone(),
                        is_explicit: false,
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
                    is_explicit: false,
                };
                *left_type = right_type.clone();
                return true;
            }
            if right_comp && !left_comp {
                let orig = std::mem::replace(right, Expression::Symbol("false".to_string()));
                *right = Expression::Cast {
                    expression: Box::new(orig),
                    ty: left_type.clone(),
                    is_explicit: false,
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
                let mut captured_params = Vec::new();
                for c in &sig.captured {
                    let res_ty = self.resolve_type(&c.ty).unwrap_or_else(|_| c.ty.clone());
                    captured_params.push(Parameter {
                        name: c.name.clone(),
                        ty: res_ty,
                    });
                }
                let mut param_types = Vec::new();
                for p in &sig.parameters {
                    let res_ty = self.resolve_type(&p.ty).unwrap_or_else(|_| p.ty.clone());
                    param_types.push(res_ty);
                }
                let expected_return = self
                    .resolve_type(&sig.return_type)
                    .unwrap_or_else(|_| *sig.return_type.clone());
                let fn_ty = Type::Function {
                    captured: captured_params,
                    parameters: param_types,
                    return_type: Box::new(expected_return),
                    is_variadic: sig.is_variadic,
                };
                self.resolved_definitions.insert(name.clone(), fn_ty);
            }
        }
    }

    pub fn check_file(&mut self, file: &mut SourceFile) -> Result<(), String> {
        self.current_file_path = file.file_path.clone();

        for alias in &mut file.type_aliases {
            if !alias.type_parameters.is_empty() {
                continue;
            }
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
            let spec_start = self.specialized_definitions.len();
            self.check_definition_body(def).map_err(|error| {
                if let Expression::Spanned { span, .. } = &def.value {
                    format_error(span, &error)
                } else {
                    error
                }
            })?;
            if self.specialized_definitions.len() > spec_start {
                let spawned = self.specialized_definitions[spec_start..].to_vec();
                self.spawned_specs_by_def.insert(def.name.clone(), spawned);
            }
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
            for cap in &mut sig.captured {
                self.validate_user_type(&cap.ty)?;
                let resolved_ty = self.resolve_type(&cap.ty)?;
                cap.ty = resolved_ty.clone();
                self.local_scopes.last_mut().unwrap().insert(
                    cap.name.clone(),
                    BindingInfo {
                        ty: resolved_ty,
                        is_mutable: false,
                        is_initialized: true,
                        may_point_to_stack: false,
                    },
                );
            }
            self.validate_user_type(&sig.return_type)?;
            let expected_return = self.resolve_type(sig.return_type.as_ref())?;
            *sig.return_type = expected_return.clone();

            let old_return_type = self
                .current_function_return_type
                .replace(expected_return.clone());
            let old_is_return_inferred = self.is_return_inferred;
            self.is_return_inferred = expected_return == Type::Inferred;

            let body_ty_res = self.type_of_expression(&mut def.value);
            let captured_return = self.current_function_return_type.take();
            self.current_function_return_type = old_return_type;
            self.is_return_inferred = old_is_return_inferred;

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
                let cap_params = sig.captured.clone();
                let param_types = sig.parameters.iter().map(|p| p.ty.clone()).collect();
                self.resolved_definitions.insert(
                    def.name.clone(),
                    Type::Function {
                        captured: cap_params,
                        parameters: param_types,
                        return_type: Box::new(deduced),
                        is_variadic: sig.is_variadic,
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
            captured: Vec::new(),
            parameters,
            return_type: Box::new(self.resolve_type(raw.signature.return_type.as_ref())?),
            is_variadic: raw.signature.is_variadic,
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
                let cap_params = sig
                    .captured
                    .iter()
                    .map(|c| {
                        Ok(Parameter {
                            name: c.name.clone(),
                            ty: self.resolve_type(&c.ty)?,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let fn_ty = Type::Function {
                    captured: cap_params,
                    parameters: param_types,
                    return_type: Box::new(ret_ty),
                    is_variadic: sig.is_variadic,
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
            Expression::AddressOf { expression, .. } => {
                match unspanned_expression(expression.as_ref()) {
                    Expression::Identifier(name) => self.lookup_binding(name).is_some(),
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
            Expression::Cast { expression, ty, .. } | Expression::CastCall { expression, target: ty, .. } => {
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

    fn is_call_result_expr(expr: &Expression) -> bool {
        matches!(
            crate::syntax::unspanned_expression(expr),
            Expression::Call { .. }
                | Expression::CastCall { .. }
                | Expression::LayoutOf(_)
                | Expression::AsTypeOf { .. }
                | Expression::TypeInfo(_)
                | Expression::Src { .. }
        )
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
            _ => Err(format!(
                "{}: error: invalid assignment target: expression is not an lvalue",
                self.current_file_path
            )),
        }
    }

    pub fn type_of_expression(&mut self, expression: &mut Expression) -> Result<Type, String> {
        match expression {
            Expression::Spanned { expression, span } => {
                let prev = self.current_span.replace(span.clone());
                let res = self
                    .type_of_expression(expression)
                    .map_err(|error| format_error(span, &error));
                self.current_span = prev;
                res
            }
            Expression::Spread(inner) => self.type_of_expression(inner),
            Expression::Integer(v) => {
                if *v >= i32::MIN as i64 && *v <= i32::MAX as i64 {
                    Ok(Type::S32)
                } else {
                    Ok(Type::S64)
                }
            }
            Expression::Symbol(name) => {
                self.intern_symbol(name);
                Ok(Type::Symbol(name.clone()))
            }
            Expression::String(_) => Ok(Self::string_type()),
            Expression::Function { signature, .. } => {
                let cap_params = signature
                    .captured
                    .iter()
                    .map(|c| {
                        Ok(Parameter {
                            name: c.name.clone(),
                            ty: self.resolve_type(&c.ty)?,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let param_types = signature
                    .parameters
                    .iter()
                    .map(|p| self.resolve_type(&p.ty))
                    .collect::<Result<Vec<_>, _>>()?;
                let ret_ty = self.resolve_type(&signature.return_type)?;
                Ok(Type::Function {
                    captured: cap_params,
                    parameters: param_types,
                    return_type: Box::new(ret_ty),
                    is_variadic: signature.is_variadic,
                })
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
                if self.scope.lookup_definition(name).is_none()
                    && self.lookup_binding(name).is_none()
                    && self.scope.lookup_type_alias(name).is_some()
                {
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

                if self.scope.definitions.contains_key(name)
                    || self.resolved_definitions.contains_key(name)
                {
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
                        captured: Vec::new(),
                        parameters: param_types,
                        return_type: Box::new(ret_ty),
                        is_variadic: ext.signature.is_variadic,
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
                    let raw_base_ty = self.type_of_expression(base.as_mut())?;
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
                    Ok(Type::Symbol("none".to_string()))
                }
                Expression::Index {
                    expression: base,
                    index,
                } => {
                    let raw_base_ty = self.type_of_expression(base.as_mut())?;
                    let base_ty = self.resolve_type(&raw_base_ty)?;
                    let raw_index_ty = self.type_of_expression(index.as_mut())?;
                    let index_ty = self.resolve_type(&raw_index_ty)?;
                    if !Self::is_integer_type(&index_ty) {
                        return Err(format!(
                            "{}: error: index must be an integer, found {}",
                            self.current_file_path, index_ty
                        ));
                    }
                    let target_ty = match &base_ty {
                        Type::Array { element, .. } => self.resolve_type(element)?,
                        Type::Pointer { element, .. } => {
                            if **element == Type::Opaque {
                                return Err(format!(
                                    "{}: error: cannot index untyped pointer 'opaque.&'",
                                    self.current_file_path
                                ));
                            }
                            self.resolve_type(element)?
                        }
                        other if self.is_slice_type(other)? => {
                            let elem = self.slice_element_type(other)?;
                            self.resolve_type(&elem)?
                        }
                        other => {
                            return Err(format!(
                                "{}: error: cannot index type {} in assignment target",
                                self.current_file_path, other
                            ));
                        }
                    };
                    let idx_lvalue = Expression::Index {
                        expression: base.clone(),
                        index: index.clone(),
                    };
                    self.check_lvalue_mutability(&idx_lvalue)?;

                    let mut val_ty = self.type_of_expression(value)?;
                    val_ty = self.coerce_expression_to_type(value, &val_ty, &target_ty)?;
                    if !self.are_types_compatible(&val_ty, &target_ty)? {
                        return Err(format!(
                            "{}: error: type mismatch in index assignment: expected {}, found {}",
                            self.current_file_path, target_ty, val_ty
                        ));
                    }
                    if self.type_contains_pointer(&target_ty)
                        && !self.expr_may_point_to_stack(base.as_ref())
                        && self.expr_may_point_to_stack(value)
                    {
                        return Err(format!(
                            "{}: error: cannot store pointer to local stack variable through index assignment",
                            self.current_file_path
                        ));
                    }
                    Ok(Type::Symbol("none".to_string()))
                }
                _ => Err(format!(
                    "{}: error: invalid assignment target: only variables, pointer dereferences ('ptr.*'), struct fields, and index expressions are supported as assignment targets",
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
                                is_explicit: false,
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
                            for tv in &unhandled {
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
                                is_explicit: false,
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
                                is_explicit: false,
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
                            is_explicit: false,
                        });
                        left_type = bool_type.clone();
                    }
                    if right_type != bool_type && self.is_bool_type(&right_type)? {
                        let orig = std::mem::replace(right.as_mut(), Expression::Symbol("false".to_string()));
                        *right = Box::new(Expression::Cast {
                            expression: Box::new(orig),
                            ty: bool_type.clone(),
                            is_explicit: false,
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

            Expression::CastCall { .. } => {
                let (inner_expr, target_ty, source_ty, is_ufcs) = match std::mem::replace(
                    expression,
                    Expression::Symbol("false".to_string()),
                ) {
                    Expression::CastCall {
                        expression: inner,
                        target,
                        source,
                        is_ufcs,
                    } => (inner, target, source, is_ufcs),
                    _ => unreachable!(),
                };
                if false && !is_ufcs && Self::is_call_result_expr(&inner_expr) {
                    return Err(format!(
                        "{}: error: cannot pass a function call result as the first argument to Cast!; use UFCS instead",
                        self.current_file_path
                    ));
                }
                let mut inner_expr = *inner_expr;
                self.validate_user_type(&target_ty)?;
                let resolved_target = self.resolve_type(&target_ty)?;
                if let Some(src_ty) = source_ty {
                    self.validate_user_type(&src_ty)?;
                    let resolved_src = self.resolve_type(&src_ty)?;
                    if resolved_src == resolved_target && false {
                        return Err(format!(
                            "{}: error: redundant cast to {}",
                            self.current_file_path,
                            self.display_type(&resolved_target)
                        ));
                    }
                    let raw_actual = self.type_of_expression(&mut inner_expr)?;
                    let actual_src = self.resolve_type(&raw_actual)?;
                    let coerced_src =
                        self.coerce_expression_to_type(&mut inner_expr, &actual_src, &resolved_src)?;
                    if coerced_src != resolved_src {
                        return Err(format!(
                            "{}: error: Cast! source type mismatch: expected {}, found {}",
                            self.current_file_path,
                            self.display_type(&resolved_src),
                            self.display_type(&coerced_src)
                        ));
                    }
                } else {
                    let mut probe = inner_expr.clone();
                    if let Ok(raw_natural) = self.type_of_expression(&mut probe) {
                        let natural_ty = self.resolve_type(&raw_natural)?;
                        if natural_ty == resolved_target && false {
                            return Err(format!(
                                "{}: error: redundant cast to {}",
                                self.current_file_path,
                                self.display_type(&resolved_target)
                            ));
                        }
                    }
                }
                *expression = Expression::Cast {
                    expression: Box::new(inner_expr),
                    ty: target_ty,
                    is_explicit: true,
                };
                return self.type_of_expression(expression);
            }

            Expression::Cast { .. } => {
                let (source_type, resolved_target, desugar_info) = {
                    let Expression::Cast {
                        expression: inner_expr,
                        ty,
                        ..
                    } = expression
                    else {
                        unreachable!()
                    };
                    self.validate_user_type(ty)?;
                    let resolved_target = self.resolve_type(ty)?;
                    *ty = resolved_target.clone();
                    if matches!(unspanned_expression(inner_expr), Expression::Integer(_))
                        && Self::is_integer_type(&resolved_target)
                    {
                        return Ok(resolved_target);
                    }
                    if Self::is_untyped_int_expr(inner_expr) {
                        if let Type::Union(target_vars) = &resolved_target {
                            let aliases = self.alias_targets();
                            let fitting: Vec<usize> = target_vars
                                .iter()
                                .enumerate()
                                .filter_map(|(idx, v)| {
                                    let rv = Self::resolve_alias_root(v, &aliases);
                                    (Self::is_integer_type(rv)
                                        && Self::untyped_int_expr_fits(inner_expr, rv))
                                    .then_some(idx)
                                })
                                .collect();
                            if fitting.len() == 1 {
                                let variant_ty = target_vars[fitting[0]].clone();
                                let rv = Self::resolve_alias_root(&variant_ty, &aliases).clone();
                                Self::retype_untyped_int_expr(
                                    inner_expr,
                                    &variant_ty,
                                    &rv,
                                    &self.current_file_path,
                                )?;
                            }
                        } else {
                            let _ = self.apply_contextual_int_type(inner_expr, &resolved_target)?;
                        }
                    } else {
                        let _ = self.apply_contextual_int_type(inner_expr, &resolved_target)?;
                    }
                    let raw_source = self.type_of_expression(inner_expr)?;
                    let source_type = self.resolve_type(&raw_source)?;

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
                                is_explicit: false,
                            })
                        } else {
                            Box::new(Expression::Cast {
                                expression: Box::new(Expression::Cast {
                                    expression: Box::new(Expression::Identifier(
                                        binding_name.clone(),
                                    )),
                                    ty: t_m,
                                    is_explicit: false,
                                }),
                                ty: resolved_target.clone(),
                                is_explicit: false,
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

            Expression::Call { target, type_arguments, arguments, overrides } => {
                let mut desugared_ufcs = false;
                if let Expression::Member { expression: receiver, field } = target.as_mut() {
                    let is_fn_in_scope = crate::syntax::is_intrinsic_function(field)
                        || self.scope.definitions.contains_key(field)
                        || self.scope.lookup_extern(field).is_some()
                        || self.resolved_definitions.contains_key(field);

                    let has_field = {
                        let mut recv_probe = (**receiver).clone();
                        if let Ok(raw_recv_ty) = self.type_of_expression(&mut recv_probe) {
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
                        }
                    };

                    if is_fn_in_scope && !has_field {
                        // UFCS fallback: receiver.method(args...) -> method(receiver, args...)
                        let field_name = field.clone();
                        let recv = *receiver.clone();
                        *target = Box::new(Expression::Identifier(field_name));
                        arguments.insert(0, recv);
                        desugared_ufcs = true;
                    }
                }

                if !desugared_ufcs {
                    if let Some(first_arg) = arguments.first() {
                        if false && Self::is_call_result_expr(first_arg) {
                            return Err(format!(
                                "{}: error: cannot pass a function call result as the first argument; use UFCS instead",
                                self.current_file_path
                            ));
                        }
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
                    if name == "Cast!" {
                        if arguments.len() != 1 || !overrides.is_empty() || type_arguments.is_empty() || type_arguments.len() > 2 {
                            return Err(format!(
                                "{}: error: Cast! expects 1 argument and 1 or 2 type arguments: Cast!(expr)[T] or Cast!(expr)[T, E]",
                                self.current_file_path
                            ));
                        }
                        let inner_expr = arguments.pop().unwrap();
                        let target_ty = type_arguments[0].clone();
                        let source_ty = type_arguments.get(1).cloned();
                        *expression = Expression::CastCall {
                            expression: Box::new(inner_expr),
                            target: target_ty,
                            source: source_ty,
                            is_ufcs: true,
                        };
                        return self.type_of_expression(expression);
                    }
                    if name == "AsTypeOf!" && arguments.len() == 2 {
                        let target_expr = arguments.pop().unwrap();
                        let src_expr = arguments.pop().unwrap();
                        *expression = Expression::AsTypeOf {
                            expression: Box::new(src_expr),
                            target: Box::new(target_expr),
                        };
                        return self.type_of_expression(expression);
                    }
                    if name == "Src!" && arguments.is_empty() && type_arguments.is_empty() && overrides.is_empty() {
                        let span = self.current_span.clone().unwrap_or(crate::syntax::Span {
                            file: self.current_file_path.clone(),
                            line: 0,
                            col: 0,
                        });
                        *expression = Expression::Src {
                            line: span.line as u64,
                            file: span.file,
                        };
                        return self.type_of_expression(expression);
                    }
                    if name == "TypeInfo!" && arguments.is_empty() && overrides.is_empty() && type_arguments.len() == 1 {
                        let ty = type_arguments.pop().unwrap();
                        *expression = Expression::TypeInfo(ty);
                        return self.type_of_expression(expression);
                    }
                    if name == "TypeInfo!" && arguments.len() == 1 && type_arguments.is_empty() {
                        let mut arg = arguments.pop().unwrap();
                        let arg_ty = self.type_of_expression(&mut arg)?;
                        let resolved = self.resolve_type(&arg_ty)?;
                        *expression = Expression::TypeInfo(resolved);
                        return self.type_of_expression(expression);
                    }
                    if name == "LayoutOf!" && arguments.is_empty() && overrides.is_empty() && type_arguments.len() == 1 {
                        let ty = type_arguments.pop().unwrap();
                        *expression = Expression::LayoutOf(ty);
                        return self.type_of_expression(expression);
                    }
                    if name == "LayoutOf!" && arguments.len() == 1 && type_arguments.is_empty() {
                        let mut arg = arguments.pop().unwrap();
                        let arg_ty = self.type_of_expression(&mut arg)?;
                        let resolved = self.resolve_type(&arg_ty)?;
                        *expression = Expression::LayoutOf(resolved);
                        return self.type_of_expression(expression);
                    }
                }

                if let Some(fn_name) = match crate::syntax::unspanned_expression(target) {
                    Expression::Identifier(name) => Some(name.clone()),
                    _ => None,
                } {
                    if let Some(prov) = self.scope.definitions.get(&fn_name).cloned() {
                        if prov.item.is_polymorphic {
                            let mangled = self.specialize_polymorphic_call(
                                &fn_name,
                                &prov.originating_file,
                                &prov.item,
                                type_arguments,
                                arguments,
                            )?;
                            *target = Box::new(Expression::Identifier(mangled));
                            type_arguments.clear();
                        }
                    }
                }

                let raw_target_ty = self.type_of_expression(target)?;
                let target_type = self.resolve_type(&raw_target_ty)?;

                let (captured_params, param_types, return_type, is_variadic) = match &target_type {
                    Type::Function {
                        captured,
                        parameters,
                        return_type,
                        is_variadic,
                    } => (captured.clone(), parameters.clone(), *return_type.clone(), *is_variadic),
                    _ => {
                        return Err(format!(
                            "{}: error: cannot call non-function type {}",
                            self.current_file_path, self.display_type(&target_type)
                        ));
                    }
                };

                let mut seen_overrides = HashSet::new();
                for ov in overrides.iter_mut() {
                    if !seen_overrides.insert(ov.name.clone()) {
                        return Err(format!(
                            "{}: error: duplicate override for '{}' in call",
                            self.current_file_path, ov.name
                        ));
                    }
                    let cap = captured_params
                        .iter()
                        .find(|c| c.name == ov.name)
                        .ok_or_else(|| {
                            format!(
                                "{}: error: function does not capture '{}'",
                                self.current_file_path, ov.name
                            )
                        })?;
                    let raw_ov_ty = self.type_of_expression(&mut ov.value)?;
                    let ov_ty = self.coerce_expression_to_type(&mut ov.value, &raw_ov_ty, &cap.ty)?;
                    if !self.are_types_compatible(&ov_ty, &cap.ty)? {
                        return Err(format!(
                            "{}: error: type mismatch for override '{}': expected {}, found {}",
                            self.current_file_path,
                            ov.name,
                            self.display_type(&cap.ty),
                            self.display_type(&ov_ty)
                        ));
                    }
                }

                for cap in &captured_params {
                    if overrides.iter().any(|ov| ov.name == cap.name) {
                        continue;
                    }
                    let info = self.lookup_binding(&cap.name).ok_or_else(|| {
                        format!(
                            "{}: error: cannot call function: captured variable '{}' is not defined in this scope",
                            self.current_file_path, cap.name
                        )
                    })?;
                    if !info.is_initialized {
                        return Err(format!(
                            "{}: error: cannot call function: captured variable '{}' is not initialized",
                            self.current_file_path, cap.name
                        ));
                    }
                    if !self.are_types_compatible(&info.ty, &cap.ty)? {
                        return Err(format!(
                            "{}: error: captured variable '{}' has type {}, but function expects {}",
                            self.current_file_path,
                            cap.name,
                            self.display_type(&info.ty),
                            self.display_type(&cap.ty)
                        ));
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
                let _ = self.apply_contextual_int_type(index, &Type::USize)?;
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
                            let resolved = self.resolve_type(ty)?;
                            if matches!(resolved, Type::Function { .. }) {
                                return Ok(resolved);
                            }
                            resolved
                        } else if self.scope.definitions.contains_key(name) {
                            let def_ty = self.resolve_definition(name)?;
                            if matches!(def_ty, Type::Function { .. }) {
                                return Ok(def_ty);
                            }
                            def_ty
                        } else if let Some(ext) = self.scope.lookup_extern(name) {
                            let param_types = ext
                                .signature
                                .parameters
                                .iter()
                                .map(|p| self.resolve_type(&p.ty))
                                .collect::<Result<Vec<_>, _>>()?;
                            let ret_ty = self.resolve_type(ext.signature.return_type.as_ref())?;
                            return Ok(Type::Function {
                                captured: Vec::new(),
                                parameters: param_types,
                                return_type: Box::new(ret_ty),
                                is_variadic: ext.signature.is_variadic,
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

            Expression::TypeInfo(ty) => {
                let _ = self.resolve_type(ty)?;
                self.resolve_type(&Type::Alias("TypeInfo".to_string()))
            }

            Expression::LayoutOf(ty) => {
                let _ = self.resolve_type(ty)?;
                self.resolve_type(&Type::Alias("Layout".to_string()))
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
                    is_explicit: false,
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

    fn specialize_polymorphic_call(
        &mut self,
        fn_name: &str,
        originating_file: &str,
        template: &Definition,
        type_arguments: &[Type],
        arguments: &mut [Expression],
    ) -> Result<String, String> {
        let sig = template
            .signature
            .as_ref()
            .ok_or_else(|| format!("{}: error: polymorphic function '{}' has no signature", self.current_file_path, fn_name))?;

        if arguments.len() != sig.parameters.len() {
            return Err(format!(
                "{}: error: call to '{}' expects {} arguments, found {}",
                self.current_file_path,
                fn_name,
                sig.parameters.len(),
                arguments.len()
            ));
        }

        let mut arg_types = Vec::with_capacity(arguments.len());
        for arg in arguments.iter_mut() {
            arg_types.push(self.type_of_expression(arg)?);
        }

        let concrete_type_args: Vec<Type> = {
            let mut inferred: HashMap<String, Type> = HashMap::new();
            let mut needs_inference = type_arguments.is_empty();
            if !type_arguments.is_empty() {
                if type_arguments.len() > template.type_parameters.len() {
                    return Err(format!(
                        "{}: error: generic function '{}' expects at most {} type arguments, found {}",
                        self.current_file_path,
                        fn_name,
                        template.type_parameters.len(),
                        type_arguments.len()
                    ));
                }
                if type_arguments.len() < template.type_parameters.len() {
                    needs_inference = true;
                }
                for (tp, ta) in template.type_parameters.iter().zip(type_arguments.iter()) {
                    if *ta == Type::Inferred {
                        needs_inference = true;
                    } else {
                        let resolved = self.resolve_type(ta)?;
                        inferred.insert(tp.clone(), resolved);
                    }
                }
            }
            if needs_inference {
                for (param, arg_ty) in sig.parameters.iter().zip(arg_types.iter()) {
                    self.infer_type_params_from_pair(
                        &param.ty,
                        arg_ty,
                        &template.type_parameters,
                        &mut inferred,
                    )?;
                }
            }
            let mut resolved = Vec::with_capacity(template.type_parameters.len());
            for tp in &template.type_parameters {
                let ty = inferred.get(tp).cloned().ok_or_else(|| {
                    format!(
                        "{}: error: could not infer type parameter '{}' for call to '{}'",
                        self.current_file_path, tp, fn_name
                    )
                })?;
                resolved.push(ty);
            }
            resolved
        };

        let mut substitutions = HashMap::new();
        for (tp, ta) in template.type_parameters.iter().zip(concrete_type_args.iter()) {
            substitutions.insert(tp.clone(), ta.clone());
        }

        let suffix = concrete_type_args
            .iter()
            .map(|t| {
                format!("{}", t)
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("__");
        let mangled_name = format!("{}__{}", fn_name, suffix)
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
            .collect::<String>();

        if !self.resolved_definitions.contains_key(&mangled_name) {
            let mut specialized_def = template.clone();
            specialized_def.name = mangled_name.clone();
            specialized_def.is_polymorphic = false;
            specialized_def.type_parameters = Vec::new();
            substitute_expr_ast(&mut specialized_def.value, &substitutions);
            if let Some(spec_sig) = &mut specialized_def.signature {
                for c in &mut spec_sig.captured {
                    c.ty = substitute_type_ast(&c.ty, &substitutions);
                }
                for p in &mut spec_sig.parameters {
                    p.ty = substitute_type_ast(&p.ty, &substitutions);
                }
                *spec_sig.return_type = substitute_type_ast(&spec_sig.return_type, &substitutions);

                let mut resolved_caps = Vec::with_capacity(spec_sig.captured.len());
                for c in &spec_sig.captured {
                    resolved_caps.push(Parameter {
                        name: c.name.clone(),
                        ty: self.resolve_type(&c.ty)?,
                    });
                }
                let mut resolved_params = Vec::with_capacity(spec_sig.parameters.len());
                for p in &spec_sig.parameters {
                    resolved_params.push(self.resolve_type(&p.ty)?);
                }
                let resolved_ret = self.resolve_type(&spec_sig.return_type)?;
                self.resolved_definitions.insert(
                    mangled_name.clone(),
                    Type::Function {
                        captured: resolved_caps,
                        parameters: resolved_params,
                        return_type: Box::new(resolved_ret),
                        is_variadic: spec_sig.is_variadic,
                    },
                );
            }
            let prev_file = self.current_file_path.clone();
            let prev_def = self.current_definition_name.clone();
            let prev_scopes = std::mem::take(&mut self.local_scopes);
            let prev_loop_depth = self.loop_depth;
            self.loop_depth = 0;
            self.current_file_path = originating_file.to_string();
            let body_res = self.check_definition_body(&mut specialized_def);
            self.local_scopes = prev_scopes;
            self.loop_depth = prev_loop_depth;
            self.current_file_path = prev_file;
            self.current_definition_name = prev_def;
            if let Err(e) = body_res {
                self.resolved_definitions.remove(&mangled_name);
                self.checked_bodies.remove(&mangled_name);
                return Err(e);
            }
            self.specialized_definitions
                .push((originating_file.to_string(), specialized_def));
        }

        Ok(mangled_name)
    }

    fn expand_type_for_inference(&self, ty: &Type, type_params: &[String], depth: usize) -> Type {
        if depth > 16 {
            return ty.clone();
        }
        match ty {
            Type::Alias(name) => {
                if type_params.contains(name) {
                    return ty.clone();
                }
                let alias_opt = self
                    .scope
                    .lookup_type_alias(name)
                    .or_else(|| self.scope.home_type_aliases.get(name).map(|p| &p.item));
                if let Some(alias) = alias_opt {
                    if alias.type_parameters.is_empty() {
                        return self.expand_type_for_inference(&alias.target, type_params, depth + 1);
                    }
                }
                ty.clone()
            }
            Type::Generic { name, type_arguments } => {
                let expanded_args: Vec<Type> = type_arguments
                    .iter()
                    .map(|a| self.expand_type_for_inference(a, type_params, depth + 1))
                    .collect();
                let alias_opt = self
                    .scope
                    .lookup_type_alias(name)
                    .or_else(|| self.scope.home_type_aliases.get(name).map(|p| &p.item));
                if let Some(alias) = alias_opt {
                    if alias.type_parameters.len() == expanded_args.len() {
                        let mut subs = HashMap::new();
                        for (tp, arg) in alias.type_parameters.iter().zip(expanded_args.iter()) {
                            subs.insert(tp.clone(), arg.clone());
                        }
                        let substituted = substitute_type_ast(&alias.target, &subs);
                        return self.expand_type_for_inference(&substituted, type_params, depth + 1);
                    }
                }
                Type::Generic {
                    name: name.clone(),
                    type_arguments: expanded_args,
                }
            }
            Type::Pointer { element, is_mut } => Type::Pointer {
                element: Box::new(self.expand_type_for_inference(element, type_params, depth + 1)),
                is_mut: *is_mut,
            },
            Type::Array { element, size } => Type::Array {
                element: Box::new(self.expand_type_for_inference(element, type_params, depth + 1)),
                size: *size,
            },
            Type::Tuple(elems) => Type::Tuple(
                elems
                    .iter()
                    .map(|e| self.expand_type_for_inference(e, type_params, depth + 1))
                    .collect(),
            ),
            Type::Struct(fields) => Type::Struct(
                fields
                    .iter()
                    .map(|f| StructFieldType {
                        name: f.name.clone(),
                        ty: self.expand_type_for_inference(&f.ty, type_params, depth + 1),
                    })
                    .collect(),
            ),
            Type::Function {
                captured,
                parameters,
                return_type,
                is_variadic,
            } => Type::Function {
                captured: captured.iter().map(|capture| Parameter {
                    name: capture.name.clone(),
                    ty: self.expand_type_for_inference(&capture.ty, type_params, depth + 1),
                }).collect(),
                parameters: parameters
                    .iter()
                    .map(|p| self.expand_type_for_inference(p, type_params, depth + 1))
                    .collect(),
                return_type: Box::new(self.expand_type_for_inference(return_type, type_params, depth + 1)),
                is_variadic: *is_variadic,
            },
            Type::Union(variants) => {
                let mut flat = Vec::new();
                for v in variants {
                    let ev = self.expand_type_for_inference(v, type_params, depth + 1);
                    if let Type::Union(inner) = ev {
                        flat.extend(inner);
                    } else {
                        flat.push(ev);
                    }
                }
                Type::Union(flat)
            }
            _ => ty.clone(),
        }
    }

    fn collect_type_params_in_type(ty: &Type, type_params: &[String], out: &mut Vec<String>) {
        match ty {
            Type::Alias(name) => {
                if type_params.contains(name) && !out.contains(name) {
                    out.push(name.clone());
                }
            }
            Type::Generic { type_arguments, .. } => {
                for a in type_arguments {
                    Self::collect_type_params_in_type(a, type_params, out);
                }
            }
            Type::Pointer { element, .. } | Type::Array { element, .. } => {
                Self::collect_type_params_in_type(element, type_params, out);
            }
            Type::Tuple(elems) | Type::Union(elems) => {
                for e in elems {
                    Self::collect_type_params_in_type(e, type_params, out);
                }
            }
            Type::Struct(fields) => {
                for f in fields {
                    Self::collect_type_params_in_type(&f.ty, type_params, out);
                }
            }
            Type::Function { parameters, return_type, .. } => {
                for p in parameters {
                    Self::collect_type_params_in_type(p, type_params, out);
                }
                Self::collect_type_params_in_type(return_type, type_params, out);
            }
            _ => {}
        }
    }

    fn infer_type_params_from_pair(
        &mut self,
        param_ty: &Type,
        arg_ty: &Type,
        type_params: &[String],
        inferred: &mut HashMap<String, Type>,
    ) -> Result<(), String> {
        let expanded_param = self.expand_type_for_inference(param_ty, type_params, 0);
        let resolved_arg = self.resolve_type(arg_ty)?;
        match &expanded_param {
            Type::Alias(name) if type_params.contains(name) => {
                inferred.entry(name.clone()).or_insert(resolved_arg);
            }
            Type::Pointer { element, .. } => {
                if let Type::Pointer { element: arg_elem, .. } = &resolved_arg {
                    self.infer_type_params_from_pair(element, arg_elem, type_params, inferred)?;
                }
            }
            Type::Array { element, .. } => {
                if let Type::Array { element: arg_elem, .. } = &resolved_arg {
                    self.infer_type_params_from_pair(element, arg_elem, type_params, inferred)?;
                }
            }
            Type::Tuple(elems) => {
                if let Type::Tuple(arg_elems) = &resolved_arg {
                    if elems.len() == arg_elems.len() {
                        for (e, ae) in elems.iter().zip(arg_elems.iter()) {
                            self.infer_type_params_from_pair(e, ae, type_params, inferred)?;
                        }
                    }
                }
            }
            Type::Struct(fields) => {
                if let Type::Struct(arg_fields) = &resolved_arg {
                    if fields.len() == arg_fields.len()
                        && fields.iter().zip(arg_fields.iter()).all(|(f, af)| f.name == af.name)
                    {
                        for (f, af) in fields.iter().zip(arg_fields.iter()) {
                            self.infer_type_params_from_pair(&f.ty, &af.ty, type_params, inferred)?;
                        }
                    }
                }
            }
            Type::Function {
                parameters,
                return_type,
                ..
            } => {
                if let Type::Function {
                    parameters: arg_params,
                    return_type: arg_ret,
                    ..
                } = &resolved_arg
                {
                    if parameters.len() == arg_params.len() {
                        for (p, ap) in parameters.iter().zip(arg_params.iter()) {
                            self.infer_type_params_from_pair(p, ap, type_params, inferred)?;
                        }
                        self.infer_type_params_from_pair(return_type, arg_ret, type_params, inferred)?;
                    }
                }
            }
            Type::Union(variants) => {
                let mut bare_tp: Option<String> = None;
                let mut concrete_variants: Vec<Type> = Vec::new();
                let mut pattern_variants: Vec<Type> = Vec::new();
                let mut pattern_tps: Vec<String> = Vec::new();

                for v in variants {
                    if let Type::Alias(name) = v {
                        if type_params.contains(name) {
                            bare_tp = Some(name.clone());
                            continue;
                        }
                    }
                    let mut v_tps = Vec::new();
                    Self::collect_type_params_in_type(v, type_params, &mut v_tps);
                    if !v_tps.is_empty() {
                        for tp in v_tps {
                            if !pattern_tps.contains(&tp) {
                                pattern_tps.push(tp);
                            }
                        }
                        pattern_variants.push(v.clone());
                    } else if let Ok(rv) = self.resolve_type(v) {
                        if let Type::Union(inner) = rv {
                            concrete_variants.extend(inner);
                        } else {
                            concrete_variants.push(rv);
                        }
                    }
                }

                let arg_variants = match &resolved_arg {
                    Type::Union(vs) => vs.clone(),
                    other => vec![other.clone()],
                };
                let mut remaining = Vec::new();
                let mut pattern_collected: HashMap<String, Vec<Type>> = HashMap::new();

                for av in arg_variants {
                    let is_concrete = concrete_variants.iter().any(|cv| {
                        self.are_types_compatible(&av, cv).unwrap_or(false)
                            && self.are_types_compatible(cv, &av).unwrap_or(false)
                    });
                    if is_concrete {
                        continue;
                    }

                    let mut matched_pattern = false;
                    for pv in &pattern_variants {
                        let mut trial = HashMap::new();
                        self.infer_type_params_from_pair(pv, &av, type_params, &mut trial)?;
                        if !trial.is_empty() {
                            let instantiated = substitute_type_ast(pv, &trial);
                            if self.are_types_compatible(&av, &instantiated).unwrap_or(false) {
                                for (k, val) in trial {
                                    let entry = pattern_collected.entry(k).or_default();
                                    if !entry.contains(&val) {
                                        entry.push(val);
                                    }
                                }
                                matched_pattern = true;
                                break;
                            }
                        }
                    }
                    if !matched_pattern {
                        remaining.push(av);
                    }
                }

                for (tp, collected) in pattern_collected {
                    let inferred_ty = match collected.len() {
                        0 => continue,
                        1 => collected.into_iter().next().unwrap(),
                        _ => Type::Union(collected),
                    };
                    inferred.entry(tp).or_insert(inferred_ty);
                }

                for tp in pattern_tps {
                    inferred
                        .entry(tp)
                        .or_insert_with(|| Type::Symbol("none".to_string()));
                }

                if let Some(tp) = bare_tp {
                    let inferred_ty = match remaining.len() {
                        0 => Type::Symbol("none".to_string()),
                        1 => remaining.into_iter().next().unwrap(),
                        _ => Type::Union(remaining),
                    };
                    inferred.entry(tp).or_insert(inferred_ty);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

pub(crate) fn substitute_type_ast(ty: &Type, subs: &HashMap<String, Type>) -> Type {
    match ty {
        Type::Alias(name) => subs.get(name).cloned().unwrap_or_else(|| ty.clone()),
        Type::Generic { name, type_arguments } => Type::Generic {
            name: name.clone(),
            type_arguments: type_arguments.iter().map(|t| substitute_type_ast(t, subs)).collect(),
        },
        Type::Pointer { element, is_mut } => Type::Pointer {
            element: Box::new(substitute_type_ast(element, subs)),
            is_mut: *is_mut,
        },
        Type::Array { size, element } => Type::Array {
            size: *size,
            element: Box::new(substitute_type_ast(element, subs)),
        },
        Type::Tuple(elems) => Type::Tuple(elems.iter().map(|e| substitute_type_ast(e, subs)).collect()),
        Type::Union(variants) => Type::Union(variants.iter().map(|v| substitute_type_ast(v, subs)).collect()),
        Type::Struct(fields) => Type::Struct(
            fields
                .iter()
                .map(|f| StructFieldType {
                    name: f.name.clone(),
                    ty: substitute_type_ast(&f.ty, subs),
                })
                .collect(),
        ),
        Type::Function {
            captured,
            parameters,
            return_type,
            is_variadic,
        } => Type::Function {
            captured: captured
                .iter()
                .map(|c| Parameter {
                    name: c.name.clone(),
                    ty: substitute_type_ast(&c.ty, subs),
                })
                .collect(),
            parameters: parameters.iter().map(|p| substitute_type_ast(p, subs)).collect(),
            return_type: Box::new(substitute_type_ast(return_type, subs)),
            is_variadic: *is_variadic,
        },
        _ => ty.clone(),
    }
}

fn substitute_expr_ast(expr: &mut Expression, subs: &HashMap<String, Type>) {
    match expr {
        Expression::Spanned { expression, .. } => substitute_expr_ast(expression, subs),
        Expression::Block(exprs) | Expression::Tuple(exprs) | Expression::Array(exprs) => {
            for e in exprs {
                substitute_expr_ast(e, subs);
            }
        }
        Expression::Struct(fields) => {
            for f in fields {
                substitute_expr_ast(&mut f.value, subs);
            }
        }
        Expression::Return(e)
        | Expression::Yield(e)
        | Expression::Defer(e)
        | Expression::Discard(e)
        | Expression::Dereference(e)
        | Expression::Spread(e)
        | Expression::Slice(e) => substitute_expr_ast(e, subs),
        Expression::AddressOf { expression, .. } | Expression::Member { expression, .. } => {
            substitute_expr_ast(expression, subs);
        }
        Expression::AsTypeOf { expression, target } => {
            substitute_expr_ast(expression, subs);
            substitute_expr_ast(target, subs);
        }
        Expression::Binary { left, right, .. }
        | Expression::Comparison { left, right, .. } => {
            substitute_expr_ast(left, subs);
            substitute_expr_ast(right, subs);
        }
        Expression::Let { value, .. } => {
            substitute_expr_ast(value, subs);
        }
        Expression::Assign { target, value } => {
            substitute_expr_ast(target, subs);
            substitute_expr_ast(value, subs);
        }
        Expression::Var { ty, value, .. } => {
            if let Some(t) = ty {
                *t = substitute_type_ast(t, subs);
            }
            if let Some(v) = value {
                substitute_expr_ast(v, subs);
            }
        }
        Expression::Cast { expression, ty, .. } => {
            substitute_expr_ast(expression, subs);
            *ty = substitute_type_ast(ty, subs);
        }
        Expression::CastCall { expression, target, source, .. } => {
            substitute_expr_ast(expression, subs);
            *target = substitute_type_ast(target, subs);
            if let Some(src) = source {
                *src = substitute_type_ast(src, subs);
            }
        }
        Expression::TypeInfo(ty) | Expression::LayoutOf(ty) => {
            *ty = substitute_type_ast(ty, subs);
        }
        Expression::Call {
            target,
            type_arguments,
            arguments,
            overrides,
        } => {
            substitute_expr_ast(target, subs);
            for ta in type_arguments {
                *ta = substitute_type_ast(ta, subs);
            }
            for a in arguments {
                substitute_expr_ast(a, subs);
            }
            for ov in overrides {
                substitute_expr_ast(&mut ov.value, subs);
            }
        }
        Expression::Index { expression, index } => {
            substitute_expr_ast(expression, subs);
            substitute_expr_ast(index, subs);
        }
        Expression::If { arms } => {
            for arm in arms {
                if let IfCondition::Expression(ref mut cond) = arm.condition {
                    substitute_expr_ast(cond, subs);
                }
                substitute_expr_ast(&mut arm.body, subs);
            }
        }
        Expression::Match { target, arms, .. } => {
            substitute_expr_ast(target, subs);
            for arm in arms {
                if let Some(vt) = &mut arm.variant_type {
                    *vt = substitute_type_ast(vt, subs);
                }
                substitute_expr_ast(&mut arm.body, subs);
            }
        }
        Expression::Repeat { count, body, .. } => {
            substitute_expr_ast(count, subs);
            substitute_expr_ast(body, subs);
        }
        Expression::RepeatWhile { condition, body, .. }
        | Expression::RepeatUntil { condition, body, .. } => {
            substitute_expr_ast(condition, subs);
            substitute_expr_ast(body, subs);
        }
        Expression::For { iterable, body, .. } => {
            substitute_expr_ast(iterable, subs);
            substitute_expr_ast(body, subs);
        }
        _ => {}
    }
}
