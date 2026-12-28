use std::collections::{HashMap, HashSet};
use crate::sema::ModuleScope;
use crate::syntax::{Expression, StructFieldType, Type};
use super::{
    GeneratedSpecialization, receiver_has_field, substitute_type, unwrap_identifier_name,
};

pub fn resolve_type_alias_deep(ty: &Type, scope: &ModuleScope) -> Type {
    let mut current = ty.clone();
    let mut visited = std::collections::HashSet::new();
    loop {
        match current.clone() {
            Type::Alias(ref name) => {
                if !visited.insert(name.clone()) {
                    break;
                }
                if let Some(alias) = scope.lookup_type_alias(name) {
                    current = alias.target.clone();
                } else if let Some(prov) = scope.home_type_aliases.get(name) {
                    current = prov.item.target.clone();
                } else {
                    break;
                }
            }
            Type::GenericInstance { ref name, ref type_arguments } => {
                let alias_opt = scope
                    .lookup_type_alias(name)
                    .or_else(|| scope.home_type_aliases.get(name).map(|p| &p.item));
                if let Some(alias) = alias_opt {
                    if alias.is_meta && alias.type_parameters.len() == type_arguments.len() {
                        let mut substitutions = HashMap::new();
                        for (param, arg) in alias.type_parameters.iter().zip(type_arguments.iter()) {
                            substitutions.insert(param.clone(), arg.clone());
                        }
                        current = substitute_type(&alias.target, &substitutions);
                        continue;
                    }
                }
                break;
            }
            _ => break,
        }
    }
    current
}

pub fn unify_types_to_sum_type(types: &[Type], scope: &ModuleScope) -> Type {
    if types.is_empty() {
        return Type::Symbol("none".to_string());
    }

    let mut flattened = Vec::new();
    for t in types {
        let resolved = resolve_type_alias_deep(t, scope);
        match resolved {
            Type::Union(variants) => {
                for v in variants {
                    flattened.push(resolve_type_alias_deep(&v, scope));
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

    let mut non_never: Vec<Type> = unique
        .into_iter()
        .filter(|t| *t != Type::Never && *t != Type::Inferred)
        .collect();
    if non_never.is_empty() {
        return Type::Never;
    }
    if non_never.len() == 1 {
        return non_never.remove(0);
    }

    non_never.sort_by_key(crate::sema::Checker::canonical_type_key);
    Type::Union(non_never)
}

fn collect_returns(
    expr: &Expression,
    local_types: &HashMap<String, Type>,
    scope: &ModuleScope,
    generated: &[GeneratedSpecialization],
    returns: &mut Vec<Type>,
    visiting: &mut HashSet<String>,
    depth: usize,
) {
    if depth > 20 {
        return;
    }
    let unspanned = crate::syntax::unspanned_expression(expr);
    match unspanned {
        Expression::Return(r) | Expression::Yield(r) => {
            if let Some(t) = infer_expr_type_internal(r, local_types, scope, generated, visiting, depth + 1) {
                if t != Type::Never && t != Type::Inferred && !returns.contains(&t) {
                    returns.push(t);
                }
            }
        }
        Expression::Block(exprs) => {
            let mut block_locals = local_types.clone();
            for stmt in exprs {
                let mut unspanned_stmt = crate::syntax::unspanned_expression(stmt);
                while let Expression::Discard(inner) = unspanned_stmt {
                    unspanned_stmt = crate::syntax::unspanned_expression(inner);
                }
                match unspanned_stmt {
                    Expression::Let { name, value } => {
                        if let Some(t) = infer_expr_type_internal(value, &block_locals, scope, generated, visiting, depth + 1) {
                            block_locals.insert(name.clone(), t);
                        }
                    }
                    Expression::Var { name, ty, value } => {
                        if let Some(t) = ty {
                            if *t != Type::Inferred {
                                block_locals.insert(name.clone(), t.clone());
                            } else if let Some(v) = value {
                                if let Some(t) = infer_expr_type_internal(v, &block_locals, scope, generated, visiting, depth + 1) {
                                    block_locals.insert(name.clone(), t);
                                }
                            }
                        } else if let Some(v) = value {
                            if let Some(t) = infer_expr_type_internal(v, &block_locals, scope, generated, visiting, depth + 1) {
                                block_locals.insert(name.clone(), t);
                            }
                        }
                    }
                    Expression::Assign { target, value } => {
                        if let Expression::Identifier(name) = crate::syntax::unspanned_expression(target) {
                            if let Some(t) = infer_expr_type_internal(value, &block_locals, scope, generated, visiting, depth + 1) {
                                block_locals.insert(name.clone(), t);
                            }
                        }
                    }
                    _ => {}
                }
                collect_returns(stmt, &block_locals, scope, generated, returns, visiting, depth + 1);
            }
        }
        Expression::If { arms } => {
            for arm in arms {
                collect_returns(&arm.body, local_types, scope, generated, returns, visiting, depth + 1);
            }
        }
        Expression::Match { target, binding_name, arms } => {
            let target_ty_opt = infer_expr_type_internal(target, local_types, scope, generated, visiting, depth + 1);
            if let Some(ref target_ty) = target_ty_opt {
                let resolved_target = resolve_type_alias_deep(target_ty, scope);
                if !matches!(resolved_target, Type::Union(_)) {
                    let mut matched_arm_idx = None;
                    for (idx, arm) in arms.iter().enumerate() {
                        if let Some(vt) = &arm.variant_type {
                            if type_matches_pattern(target_ty, vt, scope) {
                                matched_arm_idx = Some(idx);
                                break;
                            }
                        } else {
                            matched_arm_idx = Some(idx);
                            break;
                        }
                    }
                    if let Some(idx) = matched_arm_idx {
                        let arm = &arms[idx];
                        let mut arm_locals = local_types.clone();
                        if !binding_name.is_empty() {
                            arm_locals.insert(binding_name.clone(), target_ty.clone());
                        }
                        collect_returns(&arm.body, &arm_locals, scope, generated, returns, visiting, depth + 1);
                        return;
                    }
                }
            }

            let unhandled_variants: Vec<Type> = if let Some(target_ty) = infer_expr_type_with_generated(target, local_types, scope, generated) {
                let resolved = resolve_type_alias_deep(&target_ty, scope);
                if let Type::Union(variants) = resolved {
                    variants
                        .into_iter()
                        .filter(|v| {
                            !arms.iter().any(|a| {
                                if let Some(vt) = &a.variant_type {
                                    type_matches_pattern(v, vt, scope)
                                } else {
                                    false
                                }
                            })
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

            for arm in arms {
                let mut arm_locals = local_types.clone();
                if !binding_name.is_empty() {
                    if let Some(vt) = &arm.variant_type {
                        arm_locals.insert(binding_name.clone(), vt.clone());
                    } else if !unhandled_variants.is_empty() {
                        let narrowed = if unhandled_variants.len() == 1 {
                            unhandled_variants[0].clone()
                        } else {
                            unify_types_to_sum_type(&unhandled_variants, scope)
                        };
                        arm_locals.insert(binding_name.clone(), narrowed);
                    } else if let Some(target_ty) = infer_expr_type_internal(target, local_types, scope, generated, visiting, depth + 1) {
                        arm_locals.insert(binding_name.clone(), target_ty);
                    }
                }
                collect_returns(&arm.body, &arm_locals, scope, generated, returns, visiting, depth + 1);
            }
        }
        Expression::Repeat { count: _, body, binder } => {
            let mut loop_locals = local_types.clone();
            if let Some(b) = binder {
                loop_locals.insert(b.clone(), Type::USize);
            }
            collect_returns(body, &loop_locals, scope, generated, returns, visiting, depth + 1);
        }
        Expression::RepeatWhile { condition: _, binder, body } => {
            let mut loop_locals = local_types.clone();
            if let Some(b) = binder {
                loop_locals.insert(b.clone(), Type::USize);
            }
            collect_returns(body, &loop_locals, scope, generated, returns, visiting, depth + 1);
        }
        Expression::RepeatUntil { condition: _, binder, body } => {
            let mut loop_locals = local_types.clone();
            if let Some(b) = binder {
                loop_locals.insert(b.clone(), Type::USize);
            }
            collect_returns(body, &loop_locals, scope, generated, returns, visiting, depth + 1);
        }
        Expression::For { iterable, binder, body } => {
            let mut loop_locals = local_types.clone();
            if let Some(iter_ty) = infer_expr_type_internal(iterable, local_types, scope, generated, visiting, depth + 1) {
                let resolved = resolve_type_alias_deep(&iter_ty, scope);
                match resolved {
                    Type::Array { element, .. } => {
                        if let Some(b) = binder {
                            loop_locals.insert(b.clone(), *element);
                        }
                    }
                    ref other if crate::sema::Checker::new(scope).is_slice_type(other).unwrap_or(false) => {
                        if let Ok(elem) = crate::sema::Checker::new(scope).slice_element_type(other) {
                            if let Some(b) = binder {
                                loop_locals.insert(b.clone(), elem);
                            }
                        }
                    }
                    _ => {}
                }
            }
            collect_returns(body, &loop_locals, scope, generated, returns, visiting, depth + 1);
        }
        Expression::Discard(inner) => {
            collect_returns(inner, local_types, scope, generated, returns, visiting, depth + 1);
        }
        Expression::Let { value, .. } | Expression::Assign { value, .. } => {
            collect_returns(value, local_types, scope, generated, returns, visiting, depth + 1);
        }
        Expression::Var { value: Some(v), .. } => {
            collect_returns(v, local_types, scope, generated, returns, visiting, depth + 1);
        }
        _ => {}
    }
}

pub fn infer_expr_type(
    expr: &Expression,
    local_types: &HashMap<String, Type>,
    scope: &ModuleScope,
) -> Option<Type> {
    infer_expr_type_with_generated(expr, local_types, scope, &[])
}

fn collect_block_yield_types(
    expr: &Expression,
    local_types: &HashMap<String, Type>,
    scope: &ModuleScope,
    generated: &[GeneratedSpecialization],
    yields: &mut Vec<Type>,
    visiting: &mut HashSet<String>,
    depth: usize,
) {
    if depth > 20 {
        return;
    }
    match crate::syntax::unspanned_expression(expr) {
        Expression::Yield(inner) => {
            if let Some(t) = infer_expr_type_internal(inner, local_types, scope, generated, visiting, depth + 1) {
                if t != Type::Never && t != Type::Inferred && !yields.contains(&t) {
                    yields.push(t);
                }
            }
        }
        Expression::Block(_) => {}
        Expression::If { arms } => {
            for arm in arms {
                collect_block_yield_types(&arm.body, local_types, scope, generated, yields, visiting, depth + 1);
            }
        }
        Expression::Match { arms, .. } => {
            for arm in arms {
                collect_block_yield_types(&arm.body, local_types, scope, generated, yields, visiting, depth + 1);
            }
        }
        Expression::Discard(inner) => {
            collect_block_yield_types(inner, local_types, scope, generated, yields, visiting, depth + 1);
        }
        _ => {}
    }
}

pub(super) fn infer_function_return_type(
    def_value: &Expression,
    local_types: &HashMap<String, Type>,
    scope: &ModuleScope,
    generated: &[GeneratedSpecialization],
    visiting: &mut HashSet<String>,
    depth: usize,
) -> Option<Type> {
    let mut returns = Vec::new();
    collect_returns(def_value, local_types, scope, generated, &mut returns, visiting, depth + 1);
    let fallthrough = infer_expr_type_internal(def_value, local_types, scope, generated, visiting, depth + 1);
    if let Some(ref ft) = fallthrough {
        if *ft != Type::Never && *ft != Type::Inferred && !returns.contains(ft) {
            returns.push(ft.clone());
        }
    }
    if returns.is_empty() {
        fallthrough
    } else if returns.len() == 1 {
        Some(returns.remove(0))
    } else {
        Some(unify_types_to_sum_type(&returns, scope))
    }
}

pub(crate) fn infer_expr_type_with_generated(
    expr: &Expression,
    local_types: &HashMap<String, Type>,
    scope: &ModuleScope,
    generated: &[GeneratedSpecialization],
) -> Option<Type> {
    let mut visiting = HashSet::new();
    infer_expr_type_internal(expr, local_types, scope, generated, &mut visiting, 0)
}

fn infer_expr_type_internal(
    expr: &Expression,
    local_types: &HashMap<String, Type>,
    scope: &ModuleScope,
    generated: &[GeneratedSpecialization],
    visiting: &mut HashSet<String>,
    depth: usize,
) -> Option<Type> {
    if depth > 20 {
        return None;
    }
    match expr {
        Expression::Spanned { expression, .. } => {
            infer_expr_type_internal(expression, local_types, scope, generated, visiting, depth + 1)
        }
        Expression::Integer(v) => {
            if *v >= i32::MIN as i64 && *v <= i32::MAX as i64 {
                Some(Type::S32)
            } else {
                Some(Type::S64)
            }
        }
        Expression::String(_) => Some(crate::sema::Checker::string_type()),
        Expression::Symbol(name) => {
            if name == "true" || name == "false" {
                Some(crate::sema::Checker::bool_type())
            } else {
                Some(Type::Symbol(name.clone()))
            }
        }
        Expression::LayoutOf(_) => Some(Type::Alias("Layout".to_string())),
        Expression::AsTypeOf { target, .. } => {
            infer_expr_type_internal(target, local_types, scope, generated, visiting, depth + 1)
        }
        Expression::Identifier(name) => {
            if let Some(ty) = local_types.get(name) {
                return Some(ty.clone());
            }
            if name == "T" && local_types.len() == 1 {
                return Some(local_types.values().next().unwrap().clone());
            }
            match name.as_str() {
                "s8" => return Some(Type::S8),
                "s16" => return Some(Type::S16),
                "s32" => return Some(Type::S32),
                "s64" => return Some(Type::S64),
                "u8" => return Some(Type::U8),
                "u16" => return Some(Type::U16),
                "u32" => return Some(Type::U32),
                "u64" => return Some(Type::U64),
                "usize" => return Some(Type::USize),
                "ssize" => return Some(Type::SSize),
                _ => {}
            }
            if let Some(prov) = scope.definitions.get(name) {
                if let Some(sig) = &prov.item.signature {
                    return Some(Type::Function {
                        captured: sig.captured.clone(),
                        parameters: sig.parameters.iter().map(|p| p.ty.clone()).collect(),
                        return_type: sig.return_type.clone(),
                        is_variadic: sig.is_variadic,
                    });
                } else if let Some(ct) = &prov.item.const_type {
                    return Some(ct.clone());
                } else if !visiting.contains(name) {
                    visiting.insert(name.clone());
                    let res = infer_expr_type_internal(&prov.item.value, &HashMap::new(), scope, generated, visiting, depth + 1);
                    visiting.remove(name);
                    return res;
                }
            }
            if let Some(ext) = scope.lookup_extern(name) {
                return Some(Type::Function {
                    captured: Vec::new(),
                    parameters: ext.signature.parameters.iter().map(|p| p.ty.clone()).collect(),
                    return_type: ext.signature.return_type.clone(),
                    is_variadic: ext.signature.is_variadic,
                });
            }
            if let Some(ext) = scope.extern_functions.get(name) {
                return Some(Type::Function {
                    captured: Vec::new(),
                    parameters: ext.item.signature.parameters.iter().map(|p| p.ty.clone()).collect(),
                    return_type: ext.item.signature.return_type.clone(),
                    is_variadic: ext.item.signature.is_variadic,
                });
            }
            if let Some(alias) = scope.lookup_type_alias(name) {
                return Some(Type::Alias(alias.name.clone()));
            }
            None
        }
        Expression::Cast { ty, .. } => Some(ty.clone()),
        Expression::CastCall { target, .. } => Some(target.clone()),
        Expression::AddressOf { expression, is_mut } => {
            infer_expr_type_internal(expression, local_types, scope, generated, visiting, depth + 1).map(|el| Type::Pointer {
                element: Box::new(el),
                is_mut: *is_mut,
            })
        }
        Expression::Dereference(expression) => {
            infer_expr_type_internal(expression, local_types, scope, generated, visiting, depth + 1).and_then(|t| {
                match resolve_type_alias_deep(&t, scope) {
                    Type::Pointer { element, .. } => Some(*element),
                    _ => None,
                }
            })
        }
        Expression::Array(elements) => {
            if elements.is_empty() {
                Some(Type::Array {
                    element: Box::new(Type::U8),
                    size: 0,
                })
            } else {
                let mut elem_types = Vec::new();
                for el in elements {
                    let unspanned = crate::syntax::unspanned_expression(el);
                    if let Expression::Spread(inner) = unspanned {
                        if let Some(t) = infer_expr_type_internal(inner, local_types, scope, generated, visiting, depth + 1) {
                            let resolved = resolve_type_alias_deep(&t, scope);
                            match resolved {
                                Type::Array { element, .. } => {
                                    elem_types.push(*element);
                                }
                                Type::Tuple(tys) => {
                                    for ty in tys {
                                        elem_types.push(ty);
                                    }
                                }
                                _ => elem_types.push(t),
                            }
                        } else {
                            return None;
                        }
                    } else if let Some(t) = infer_expr_type_internal(el, local_types, scope, generated, visiting, depth + 1) {
                        elem_types.push(t);
                    } else {
                        return None;
                    }
                }
                let unified = unify_types_to_sum_type(&elem_types, scope);
                Some(Type::Array {
                    element: Box::new(unified),
                    size: elements.len(),
                })
            }
        }
        Expression::Tuple(elements) => {
            let mut elem_types = Vec::with_capacity(elements.len());
            for elem in elements {
                if let Some(t) = infer_expr_type_internal(elem, local_types, scope, generated, visiting, depth + 1) {
                    elem_types.push(t);
                } else {
                    return None;
                }
            }
            Some(Type::Tuple(elem_types))
        }
        Expression::Struct(fields) => {
            let mut struct_fields = Vec::with_capacity(fields.len());
            for f in fields {
                if let Some(name) = &f.name {
                    if let Some(t) = infer_expr_type_internal(&f.value, local_types, scope, generated, visiting, depth + 1) {
                        if let Some(existing) = struct_fields.iter_mut().find(|sf: &&mut StructFieldType| sf.name == *name) {
                            existing.ty = t;
                        } else {
                            struct_fields.push(StructFieldType {
                                name: name.clone(),
                                ty: t,
                            });
                        }
                    } else {
                        return None;
                    }
                } else {
                    if let Some(t) = infer_expr_type_internal(&f.value, local_types, scope, generated, visiting, depth + 1) {
                        let resolved = resolve_type_alias_deep(&t, scope);
                        if let Type::Struct(s_fields) = resolved {
                            for sf in s_fields {
                                if let Some(existing) = struct_fields.iter_mut().find(|existing: &&mut StructFieldType| existing.name == sf.name) {
                                    existing.ty = sf.ty;
                                } else {
                                    struct_fields.push(sf);
                                }
                            }
                        }
                    } else {
                        return None;
                    }
                }
            }
            Some(Type::Struct(struct_fields))
        }
        Expression::Slice(inner) => {
            if let Some(inner_ty) = infer_expr_type_internal(inner, local_types, scope, generated, visiting, depth + 1) {
                let resolved = resolve_type_alias_deep(&inner_ty, scope);
                match resolved {
                    Type::Array { element, .. } => Some(crate::sema::Checker::slice_type(*element)),
                    Type::Tuple(elements) => elements.first().cloned().map(crate::sema::Checker::slice_type),
                    _ => None,
                }
            } else {
                None
            }
        }
        Expression::Member { expression, field } => {
            if let Some(expr_ty) = infer_expr_type_internal(expression, local_types, scope, generated, visiting, depth + 1) {
                let resolved = resolve_type_alias_deep(&expr_ty, scope);
                match resolved {
                    Type::Struct(fields) => {
                        fields.iter().find(|f| f.name == *field).map(|f| f.ty.clone())
                    }
                    Type::Tuple(elements) => {
                        field.parse::<usize>().ok().and_then(|idx| elements.get(idx).cloned())
                    }
                    Type::GenericInstance { name, type_arguments } => {
                        if let Some(alias) = scope.lookup_type_alias(&name) {
                            if alias.is_meta && alias.type_parameters.len() == type_arguments.len() {
                                let mut substitutions = HashMap::new();
                                for (param, arg) in alias.type_parameters.iter().zip(type_arguments.iter()) {
                                    substitutions.insert(param.clone(), arg.clone());
                                }
                                let target_concrete = substitute_type(&alias.target, &substitutions);
                                let resolved_target = resolve_type_alias_deep(&target_concrete, scope);
                                match resolved_target {
                                    Type::Struct(fields) => {
                                        fields.iter().find(|f| f.name == *field).map(|f| f.ty.clone())
                                    }
                                    Type::Tuple(elements) => {
                                        field.parse::<usize>().ok().and_then(|idx| elements.get(idx).cloned())
                                    }
                                    _ => None,
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    }
                    Type::Array { .. } if field == "len" => Some(Type::USize),
                    Type::Pointer { element, .. } => {
                        let resolved_elem = resolve_type_alias_deep(&element, scope);
                        if let Type::Struct(fields) = resolved_elem {
                            fields.iter().find(|f| f.name == *field).map(|f| f.ty.clone())
                        } else {
                            None
                        }
                    }
                    _ => None,
                }
            } else {
                None
            }
        }
        Expression::Index { expression, index } => {
            if let Some(expr_ty) = infer_expr_type_internal(expression, local_types, scope, generated, visiting, depth + 1) {
                let resolved = resolve_type_alias_deep(&expr_ty, scope);
                match resolved {
                    Type::Array { element, .. } => Some(*element),
                    Type::Pointer { element, .. } => Some(*element),
                    Type::Struct(fields)
                        if fields.len() == 2 && fields[0].name == "ptr" && fields[1].name == "len" =>
                    {
                        if let Type::Pointer { element, .. } = resolve_type_alias_deep(&fields[0].ty, scope) {
                            Some(*element)
                        } else {
                            None
                        }
                    }
                    Type::Tuple(elements) => {
                        if let Expression::Integer(i) = crate::syntax::unspanned_expression(index) {
                            elements.get(*i as usize).cloned()
                        } else {
                            None
                        }
                    }
                    _ => None,
                }
            } else {
                None
            }
        }
        Expression::Binary { left, right, .. } => {
            let lt = infer_expr_type_internal(left, local_types, scope, generated, visiting, depth + 1)?;
            let rt = infer_expr_type_internal(right, local_types, scope, generated, visiting, depth + 1)?;
            let rlt = resolve_type_alias_deep(&lt, scope);
            let rrt = resolve_type_alias_deep(&rt, scope);
            if crate::sema::Checker::is_integer_type(&rlt) && crate::sema::Checker::is_integer_type(&rrt) {
                Some(lt)
            } else {
                None
            }
        }
        Expression::Comparison { .. } => Some(crate::sema::Checker::bool_type()),
        Expression::Block(exprs) => {
            let mut block_locals = local_types.clone();
            for stmt in exprs {
                let mut unspanned = crate::syntax::unspanned_expression(stmt);
                while let Expression::Discard(inner) = unspanned {
                    unspanned = crate::syntax::unspanned_expression(inner);
                }
                match unspanned {
                    Expression::Let { name, value } => {
                        if let Some(t) = infer_expr_type_internal(value, &block_locals, scope, generated, visiting, depth + 1) {
                            block_locals.insert(name.clone(), t);
                        }
                    }
                    Expression::Var { name, ty, value } => {
                        if let Some(t) = ty {
                            if *t != Type::Inferred {
                                block_locals.insert(name.clone(), t.clone());
                            } else if let Some(v) = value {
                                if let Some(t) = infer_expr_type_internal(v, &block_locals, scope, generated, visiting, depth + 1) {
                                    block_locals.insert(name.clone(), t);
                                }
                            }
                        } else if let Some(v) = value {
                            if let Some(t) = infer_expr_type_internal(v, &block_locals, scope, generated, visiting, depth + 1) {
                                block_locals.insert(name.clone(), t);
                            }
                        }
                    }
                    Expression::Assign { target, value } => {
                        if let Expression::Identifier(name) = crate::syntax::unspanned_expression(target) {
                            if let Some(t) = infer_expr_type_internal(value, &block_locals, scope, generated, visiting, depth + 1) {
                                block_locals.insert(name.clone(), t);
                            }
                        }
                    }
                    _ => {}
                }
            }

            let mut yields = Vec::new();
            for stmt in exprs {
                collect_block_yield_types(stmt, &block_locals, scope, generated, &mut yields, visiting, depth + 1);
            }
            if !yields.is_empty() {
                if yields.len() == 1 {
                    Some(yields.remove(0))
                } else {
                    Some(unify_types_to_sum_type(&yields, scope))
                }
            } else {
                exprs.last().and_then(|e| infer_expr_type_internal(e, &block_locals, scope, generated, visiting, depth + 1))
            }
        }
        Expression::If { arms } => {
            let mut arm_types = Vec::new();
            for arm in arms {
                if let Some(t) = infer_expr_type_internal(&arm.body, local_types, scope, generated, visiting, depth + 1) {
                    if t != Type::Never && t != Type::Inferred && !arm_types.contains(&t) {
                        arm_types.push(t);
                    }
                }
            }
            if arm_types.is_empty() {
                Some(Type::Never)
            } else if arm_types.len() == 1 {
                Some(arm_types.remove(0))
            } else {
                Some(unify_types_to_sum_type(&arm_types, scope))
            }
        }
        Expression::Match { target, binding_name, arms } => {
            let target_ty_opt = infer_expr_type_internal(target, local_types, scope, generated, visiting, depth + 1);
            if let Some(ref target_ty) = target_ty_opt {
                let resolved_target = resolve_type_alias_deep(target_ty, scope);
                if !matches!(resolved_target, Type::Union(_)) {
                    let mut matched_arm_idx = None;
                    for (idx, arm) in arms.iter().enumerate() {
                        if let Some(vt) = &arm.variant_type {
                            if type_matches_pattern(target_ty, vt, scope) {
                                matched_arm_idx = Some(idx);
                                break;
                            }
                        } else {
                            matched_arm_idx = Some(idx);
                            break;
                        }
                    }
                    if let Some(idx) = matched_arm_idx {
                        let arm = &arms[idx];
                        let mut arm_locals = local_types.clone();
                        if !binding_name.is_empty() {
                            arm_locals.insert(binding_name.clone(), target_ty.clone());
                        }
                        return infer_expr_type_internal(&arm.body, &arm_locals, scope, generated, visiting, depth + 1);
                    }
                }
            }

            let unhandled_variants: Vec<Type> = if let Some(target_ty) = infer_expr_type_with_generated(target, local_types, scope, generated) {
                let resolved = resolve_type_alias_deep(&target_ty, scope);
                if let Type::Union(variants) = resolved {
                    variants
                        .into_iter()
                        .filter(|v| {
                            !arms.iter().any(|a| {
                                if let Some(vt) = &a.variant_type {
                                    type_matches_pattern(v, vt, scope)
                                } else {
                                    false
                                }
                            })
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

            let mut arm_types = Vec::new();
            for arm in arms {
                let mut arm_locals = local_types.clone();
                if !binding_name.is_empty() {
                    if let Some(vt) = &arm.variant_type {
                        arm_locals.insert(binding_name.clone(), vt.clone());
                    } else if !unhandled_variants.is_empty() {
                        let narrowed = if unhandled_variants.len() == 1 {
                            unhandled_variants[0].clone()
                        } else {
                            unify_types_to_sum_type(&unhandled_variants, scope)
                        };
                        arm_locals.insert(binding_name.clone(), narrowed);
                    } else if let Some(target_ty) = infer_expr_type_internal(target, local_types, scope, generated, visiting, depth + 1) {
                        arm_locals.insert(binding_name.clone(), target_ty);
                    }
                }
                if let Some(t) = infer_expr_type_internal(&arm.body, &arm_locals, scope, generated, visiting, depth + 1) {
                    if t != Type::Never && t != Type::Inferred && !arm_types.contains(&t) {
                        arm_types.push(t);
                    }
                }
            }
            if arm_types.is_empty() {
                Some(Type::Never)
            } else if arm_types.len() == 1 {
                Some(arm_types.remove(0))
            } else {
                Some(unify_types_to_sum_type(&arm_types, scope))
            }
        }
        Expression::Return(_) => Some(Type::Never),
        Expression::Yield(inner) => infer_expr_type_internal(inner, local_types, scope, generated, visiting, depth + 1),
        Expression::Defer(_) => Some(Type::Symbol("none".to_string())),
        Expression::Break | Expression::Continue => Some(Type::Never),
        Expression::Src { .. } => Some(crate::sema::Checker::source_location_type()),
        Expression::Discard(inner) => {
            let mut unspanned = crate::syntax::unspanned_expression(inner);
            while let Expression::Discard(d) = unspanned {
                unspanned = crate::syntax::unspanned_expression(d);
            }
            if let Expression::Return(_) = unspanned {
                Some(Type::Never)
            } else {
                let inner_ty = infer_expr_type_internal(unspanned, local_types, scope, generated, visiting, depth + 1);
                if let Some(Type::Never) = inner_ty {
                    Some(Type::Never)
                } else {
                    Some(Type::Symbol("none".to_string()))
                }
            }
        }
        Expression::Call { target, arguments, .. } => {
            if matches!(crate::syntax::unspanned_expression(target), Expression::Member { .. }) {
                if let Some(target_ty) = infer_expr_type_internal(target, local_types, scope, generated, visiting, depth + 1) {
                    let resolved = resolve_type_alias_deep(&target_ty, scope);
                    if let Type::Function { return_type, .. } = resolved {
                        return Some(*return_type);
                    }
                }
            }
            let fn_name_opt = unwrap_identifier_name(target).or_else(|| {
                if let Expression::Member { field, .. } = crate::syntax::unspanned_expression(target) {
                    Some(field.clone())
                } else {
                    None
                }
            });
            if let Some(fn_name) = fn_name_opt {
                if fn_name == "AsTypeOf!" && !arguments.is_empty() {
                    return infer_expr_type_internal(arguments.last().unwrap(), local_types, scope, generated, visiting, depth + 1);
                }
                if fn_name == "LayoutOf!" {
                    return Some(Type::Alias("Layout".to_string()));
                }
                if fn_name == "Src!" {
                    return Some(crate::sema::Checker::source_location_type());
                }
                if fn_name == "TypeInfo!" {
                    return Some(Type::Pointer {
                        element: Box::new(Type::Alias("TypeInfo".to_string())),
                        is_mut: false,
                    });
                }
                if let Some(g) = generated.iter().rev().find(|g| g.specialized_def.name == fn_name) {
                    if let Some(sig) = &g.specialized_def.signature {
                        if *sig.return_type != Type::Inferred {
                            return Some(*sig.return_type.clone());
                        } else if !visiting.contains(&fn_name) {
                            visiting.insert(fn_name.clone());
                            let spec_locals: HashMap<String, Type> = sig.parameters.iter()
                                .filter(|p| p.ty != Type::Inferred)
                                .map(|p| (p.name.clone(), p.ty.clone()))
                                .collect();
                            let res = infer_function_return_type(&g.specialized_def.value, &spec_locals, scope, generated, visiting, depth + 1);
                            visiting.remove(&fn_name);
                            return res;
                        }
                    }
                }
                if let Some(prov) = scope.definitions.get(&fn_name) {
                    if let Some(sig) = &prov.item.signature {
                        if *sig.return_type != Type::Inferred {
                            return Some(*sig.return_type.clone());
                        } else if !visiting.contains(&fn_name) {
                            visiting.insert(fn_name.clone());
                            let spec_locals: HashMap<String, Type> = sig.parameters.iter()
                                .filter(|p| p.ty != Type::Inferred)
                                .map(|p| (p.name.clone(), p.ty.clone()))
                                .collect();
                            let res = infer_function_return_type(&prov.item.value, &spec_locals, scope, generated, visiting, depth + 1);
                            visiting.remove(&fn_name);
                            return res;
                        }
                    } else if !visiting.contains(&fn_name) {
                        visiting.insert(fn_name.clone());
                        let res = infer_function_return_type(&prov.item.value, &HashMap::new(), scope, generated, visiting, depth + 1);
                        visiting.remove(&fn_name);
                        return res;
                    }
                }
                if let Some(ext) = scope.lookup_extern(&fn_name) {
                    return Some(*ext.signature.return_type.clone());
                }
                if let Some(ext) = scope.extern_functions.get(&fn_name) {
                    return Some(*ext.item.signature.return_type.clone());
                }
            }
            if let Some(target_ty) = infer_expr_type_internal(target, local_types, scope, generated, visiting, depth + 1) {
                let resolved = resolve_type_alias_deep(&target_ty, scope);
                if let Type::Function { return_type, .. } = resolved {
                    return Some(*return_type);
                }
            }
            None
        }
        _ => None,
    }
}



pub fn type_matches_pattern(target: &Type, pattern: &Type, scope: &ModuleScope) -> bool {
    type_matches_pattern_depth(target, pattern, scope, 0)
}

fn type_matches_pattern_depth(target: &Type, pattern: &Type, scope: &ModuleScope, depth: usize) -> bool {
    if depth > 16 {
        return false;
    }
    let resolved_target = resolve_type_alias_deep(target, scope);
    let resolved_pattern = resolve_type_alias_deep(pattern, scope);

    if resolved_target == resolved_pattern {
        return true;
    }

    if matches!(resolved_target, Type::Symbol(_)) {
        if let Type::Struct(p_fields) = &resolved_pattern {
            if p_fields.len() == 2 && p_fields[0].name == "ptr" && p_fields[1].name == "len" {
                if let Type::Pointer { element, .. } = &p_fields[0].ty {
                    if resolve_type_alias_deep(element, scope) == Type::U8 {
                        return true;
                    }
                }
            }
        }
    }

    if let Type::Array { element: t_elem, .. } = &resolved_target {
        if let Type::Struct(p_fields) = &resolved_pattern {
            if p_fields.len() == 2 && p_fields[0].name == "ptr" && p_fields[1].name == "len" {
                if let Type::Pointer { element: p_elem, .. } = &p_fields[0].ty {
                    let p_res = resolve_type_alias_deep(p_elem, scope);
                    return type_matches_pattern_depth(t_elem, &p_res, scope, depth + 1);
                }
            }
        }
    }

    if let (Type::Struct(t_fields), Type::Struct(p_fields)) = (&resolved_target, &resolved_pattern) {
        if t_fields.len() == p_fields.len() {
            if t_fields.len() == 2
                && t_fields[0].name == "ptr"
                && t_fields[1].name == "len"
                && p_fields[0].name == "ptr"
                && p_fields[1].name == "len"
            {
                if let (
                    Type::Pointer { element: t_elem, .. },
                    Type::Pointer { element: p_elem, .. },
                ) = (&t_fields[0].ty, &p_fields[0].ty)
                {
                    let p_res = resolve_type_alias_deep(p_elem, scope);
                    if let Type::Union(_) = &p_res {
                        return type_matches_pattern_depth(t_elem, &p_res, scope, depth + 1);
                    }
                    return type_matches_pattern_depth(t_elem, p_elem, scope, depth + 1);
                }
            }
        }
    }

    if let Type::Union(t_vars) = &resolved_target {
        return t_vars.iter().all(|tv| type_matches_pattern_depth(tv, pattern, scope, depth + 1));
    }

    match &resolved_pattern {
        Type::Union(variants) => {
            variants.iter().any(|v| type_matches_pattern_depth(target, v, scope, depth + 1))
        }
        Type::Tuple(p_elems) => {
            if let Type::Tuple(t_elems) = &resolved_target {
                if p_elems.len() == t_elems.len() {
                    return p_elems.iter().zip(t_elems.iter()).all(|(p, t)| {
                        let p_res = resolve_type_alias_deep(p, scope);
                        if let Type::Union(_) = &p_res {
                            return type_matches_pattern_depth(t, &p_res, scope, depth + 1);
                        }
                        type_matches_pattern_depth(t, p, scope, depth + 1)
                    });
                }
            }
            false
        }
        Type::GenericInstance { name: p_name, type_arguments: p_args } => {
            if let Type::GenericInstance { name: t_name, type_arguments: t_args } = &resolved_target {
                if p_name == t_name && p_args.len() == t_args.len() {
                    return p_args.iter().zip(t_args.iter()).all(|(p, t)| {
                        let p_res = resolve_type_alias_deep(p, scope);
                        if let Type::Union(_) = &p_res {
                            return type_matches_pattern_depth(t, &p_res, scope, depth + 1);
                        }
                        type_matches_pattern_depth(t, p, scope, depth + 1)
                    });
                }
            }
            if let Some(template) = scope.lookup_type_alias(p_name) {
                if template.is_meta && template.type_parameters.len() == p_args.len() {
                    let mut subs = HashMap::new();
                    for (param, arg) in template.type_parameters.iter().zip(p_args.iter()) {
                        subs.insert(param.clone(), arg.clone());
                    }
                    let substituted = substitute_type(&template.target, &subs);
                    return type_matches_pattern_depth(target, &substituted, scope, depth + 1);
                }
            }
            false
        }
        _ => false,
    }
}
