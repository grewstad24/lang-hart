use std::collections::{HashMap, HashSet};
use crate::sema::ModuleScope;
use crate::syntax::{Definition, Expression, LogicalModule, StructFieldInit, Type};
use super::{
    GeneratedSpecialization, infer_expr_type_with_generated, infer_function_return_type,
    is_function_in_scope, mangle_type, receiver_has_field, resolve_type_alias_deep,
    rewrite_target_identifier, sanitize_identifier, type_matches_pattern, unify_types_to_sum_type,
    unwrap_identifier_name,
};

pub fn unwrap_returns(expr: &mut Expression) {
    unwrap_def_body_returns(expr);
}

pub fn unwrap_def_body_returns(expr: &mut Expression) {
    match expr {
        Expression::Spanned { expression, .. } => unwrap_def_body_returns(expression),
        Expression::Return(inner) => {
            unwrap_def_body_returns(inner);
            *expr = *inner.clone();
        }
        Expression::Discard(inner) => {
            unwrap_def_body_returns(inner);
            *expr = *inner.clone();
        }
        Expression::Block(exprs) => {
            for e in exprs.iter_mut() {
                unwrap_all_returns_in_expr(e);
            }
            if let Some(last) = exprs.last_mut() {
                unwrap_discard_and_return(last);
            }
        }
        _ => {
            unwrap_all_returns_in_expr(expr);
        }
    }
}

fn unwrap_discard_and_return(expr: &mut Expression) {
    match expr {
        Expression::Spanned { expression, .. } => unwrap_discard_and_return(expression),
        Expression::Discard(inner) => {
            unwrap_discard_and_return(inner);
            *expr = *inner.clone();
        }
        Expression::Return(inner) => {
            unwrap_discard_and_return(inner);
            *expr = *inner.clone();
        }
        _ => {}
    }
}

fn unwrap_all_returns_in_expr(expr: &mut Expression) {
    match expr {
        Expression::Spanned { expression, .. } => unwrap_all_returns_in_expr(expression),
        Expression::Return(inner) => {
            unwrap_all_returns_in_expr(inner);
            *expr = *inner.clone();
        }
        Expression::Block(exprs) => {
            for e in exprs {
                unwrap_all_returns_in_expr(e);
            }
        }
        Expression::If { arms } => {
            for arm in arms {
                unwrap_all_returns_in_expr(&mut arm.body);
            }
        }
        Expression::Match { arms, .. } => {
            for arm in arms {
                unwrap_all_returns_in_expr(&mut arm.body);
            }
        }
        Expression::Discard(inner) => {
            unwrap_all_returns_in_expr(inner);
            if matches!(crate::syntax::unspanned_expression(inner), Expression::Return(_)) {
                unwrap_discard_and_return(expr);
            }
        }
        _ => {}
    }
}

fn scan_and_monomorphize_def(
    expr: &mut Expression,
    scope: &ModuleScope,
    def_templates: &HashMap<String, (String, Definition)>,
    local_types: &mut HashMap<String, Type>,
    generated: &mut Vec<GeneratedSpecialization>,
    changed: &mut bool,
) -> Result<(), String> {
    match expr {
        Expression::Spanned { expression, .. } => {
            scan_and_monomorphize_def(
                expression,
                scope,
                def_templates,
                local_types,
                generated,
                changed,
            )?;
        }
        Expression::Block(exprs) => {
            let orig_locals = local_types.clone();
            for stmt in exprs.iter_mut() {
                scan_and_monomorphize_def(
                    stmt,
                    scope,
                    def_templates,
                    local_types,
                    generated,
                    changed,
                )?;
                let mut unspanned = crate::syntax::unspanned_expression(stmt);
                while let Expression::Discard(inner) = unspanned {
                    unspanned = crate::syntax::unspanned_expression(inner);
                }
                match unspanned {
                    Expression::Let { name, value } => {
                        if let Some(t) = infer_expr_type_with_generated(value, local_types, scope, generated) {
                            local_types.insert(name.clone(), t);
                        }
                    }
                    Expression::Var { name, ty, value } => {
                        if let Some(t) = ty {
                            if *t != Type::Inferred {
                                local_types.insert(name.clone(), t.clone());
                            } else if let Some(v) = value {
                                if let Some(t) = infer_expr_type_with_generated(v, local_types, scope, generated) {
                                    local_types.insert(name.clone(), t);
                                }
                            }
                        } else if let Some(v) = value {
                            if let Some(t) = infer_expr_type_with_generated(v, local_types, scope, generated) {
                                local_types.insert(name.clone(), t);
                            }
                        }
                    }
                    Expression::Assign { target, value } => {
                        match crate::syntax::unspanned_expression(target) {
                            Expression::Identifier(name) => {
                                if !local_types.contains_key(name) {
                                    if let Some(t) = infer_expr_type_with_generated(value, local_types, scope, generated) {
                                        local_types.insert(name.clone(), t);
                                    }
                                }
                            }
                            Expression::Context => {
                                if !local_types.contains_key("@ctx") {
                                    if let Some(t) = infer_expr_type_with_generated(value, local_types, scope, generated) {
                                        local_types.insert("@ctx".to_string(), t);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            *local_types = orig_locals;
        }
        Expression::Call { target, arguments } => {
            if let Expression::Member { expression: receiver, field } = target.as_mut() {
                if is_function_in_scope(field, scope, def_templates)
                    && !receiver_has_field(receiver, field, local_types, scope, generated)
                {
                    let field_name = field.clone();
                    let recv = *receiver.clone();
                    let mut new_args = vec![recv];
                    new_args.append(arguments);
                    *expr = Expression::Call {
                        target: Box::new(Expression::Identifier(field_name)),
                        arguments: new_args,
                    };
                    *changed = true;
                    return scan_and_monomorphize_def(expr, scope, def_templates, local_types, generated, changed);
                }
            }

            for arg in arguments.iter_mut() {
                scan_and_monomorphize_def(arg, scope, def_templates, local_types, generated, changed)?;
            }
            scan_and_monomorphize_def(target, scope, def_templates, local_types, generated, changed)?;

            if let Expression::Identifier(name) = crate::syntax::unspanned_expression(target) {
                if name == "@asTypeOf" && arguments.len() == 2 {
                    let target_expr = arguments.pop().unwrap();
                    let src_expr = arguments.pop().unwrap();
                    *expr = Expression::AsTypeOf {
                        expression: Box::new(src_expr),
                        target: Box::new(target_expr),
                    };
                    *changed = true;
                    return scan_and_monomorphize_def(expr, scope, def_templates, local_types, generated, changed);
                }
                if name == "@sizeOf" && arguments.len() == 1 {
                    let src_expr = arguments.pop().unwrap();
                    *expr = Expression::SizeOf(Box::new(src_expr));
                    *changed = true;
                    return scan_and_monomorphize_def(expr, scope, def_templates, local_types, generated, changed);
                }
            }

            if arguments.iter().any(|e| matches!(crate::syntax::unspanned_expression(e), Expression::Spread(_))) {
                let mut expanded = Vec::new();
                let mut all_known = true;
                for el in arguments.iter() {
                    if let Expression::Spread(inner) = crate::syntax::unspanned_expression(el) {
                        if let Some(t) = infer_expr_type_with_generated(inner, local_types, scope, generated) {
                            let resolved = resolve_type_alias_deep(&t, scope);
                            match resolved {
                                Type::Array { size, .. } => {
                                    for i in 0..size {
                                        expanded.push(Expression::Index {
                                            expression: inner.clone(),
                                            index: Box::new(Expression::Integer(i as i64)),
                                        });
                                    }
                                }
                                Type::Tuple(tys) => {
                                    for i in 0..tys.len() {
                                        expanded.push(Expression::Member {
                                            expression: inner.clone(),
                                            field: i.to_string(),
                                        });
                                    }
                                }
                                _ => {
                                    all_known = false;
                                    break;
                                }
                            }
                        } else {
                            all_known = false;
                            break;
                        }
                    } else {
                        expanded.push(el.clone());
                    }
                }
                if all_known {
                    *arguments = expanded;
                    *changed = true;
                }
            }

            if let Some(fn_name) = unwrap_identifier_name(target) {
                let template_opt = if let Some(prov) = scope.definitions.get(&fn_name) {
                    if prov.item.is_polymorphic {
                        Some((prov.originating_file.clone(), prov.item.clone()))
                    } else {
                        None
                    }
                } else {
                    def_templates.get(&fn_name).cloned()
                };
                if let Some((originating_file, template)) = template_opt {
                    let sig = template
                        .signature
                        .as_ref()
                        .ok_or_else(|| format!("polymorphic function '{}' has no signature", fn_name))?;

                    if arguments.len() != sig.parameters.len() {
                        return Err(format!(
                            "polymorphic function '{}' expects {} arguments, found {}",
                            fn_name,
                            sig.parameters.len(),
                            arguments.len()
                        ));
                    }

                    let mut arg_types = Vec::with_capacity(arguments.len());
                    for (param, arg) in sig.parameters.iter().zip(arguments.iter()) {
                        if param.ty != Type::Inferred {
                            arg_types.push(param.ty.clone());
                        } else {
                            let ty = infer_expr_type_with_generated(arg, local_types, scope, generated).unwrap_or(Type::Inferred);
                            if ty == Type::Inferred {
                                return Err(format!("cannot infer argument type for '{}'", fn_name));
                            }
                            arg_types.push(ty.clone());
                        }
                    }

                    let mangled_suffix = arg_types
                        .iter()
                        .map(mangle_type)
                        .collect::<Vec<_>>()
                        .join("__");
                    let mangled_name =
                        sanitize_identifier(&format!("{}__{}", fn_name, mangled_suffix));

                    let already_exists = generated.iter().any(|g| g.specialized_def.name == mangled_name)
                        || scope.definitions.contains_key(&mangled_name);

                    if !already_exists {
                        let mut specialized_def = template.clone();
                        specialized_def.name = mangled_name.clone();
                        specialized_def.is_polymorphic = false;

                        let mut param_types_map = HashMap::new();
                        if let Some(spec_sig) = &mut specialized_def.signature {
                            for (p, arg_ty) in spec_sig.parameters.iter_mut().zip(arg_types.iter()) {
                                if p.ty == Type::Inferred && *arg_ty != Type::Inferred {
                                    p.ty = arg_ty.clone();
                                }
                                param_types_map.insert(p.name.clone(), p.ty.clone());
                            }
                        }

                        if let Some(spec_sig) = &mut specialized_def.signature {
                            if *spec_sig.return_type == Type::Inferred {
                                let ret_ty = infer_function_return_type(&specialized_def.value, &param_types_map, scope, generated, &mut HashSet::new(), 0)
                                    .unwrap_or(Type::Symbol("none".to_string()));
                                if ret_ty != Type::Never {
                                    spec_sig.return_type = Box::new(ret_ty);
                                }
                            }
                        }

                        generated.push(GeneratedSpecialization {
                            base_name: fn_name.clone(),
                            originating_file: originating_file.clone(),
                            specialized_def,
                        });
                    }

                    rewrite_target_identifier(target, mangled_name);
                    *changed = true;
                }
            }
        }
        Expression::For { iterable, binder, body } => {
            scan_and_monomorphize_def(iterable, scope, def_templates, local_types, generated, changed)?;
            let orig_locals = local_types.clone();
            if let Some(iter_ty) = infer_expr_type_with_generated(iterable, local_types, scope, generated) {
                let resolved = resolve_type_alias_deep(&iter_ty, scope);
                match resolved {
                    Type::Array { element, .. } => {
                        if let Some(b) = binder {
                            local_types.insert(b.clone(), *element);
                        }
                    }
                    Type::Struct(fields)
                        if fields.len() == 2 && fields[0].name == "ptr" && fields[1].name == "len" =>
                    {
                        if let Type::Pointer { element, .. } = resolve_type_alias_deep(&fields[0].ty, scope) {
                            if let Some(b) = binder {
                                local_types.insert(b.clone(), *element);
                            }
                        }
                    }
                    _ => {}
                }
            }
            scan_and_monomorphize_def(body, scope, def_templates, local_types, generated, changed)?;
            *local_types = orig_locals;
        }
        Expression::Repeat { count, body, binder } => {
            scan_and_monomorphize_def(count, scope, def_templates, local_types, generated, changed)?;
            let orig_locals = local_types.clone();
            if let Some(b) = binder {
                local_types.insert(b.clone(), Type::USize);
            }
            scan_and_monomorphize_def(body, scope, def_templates, local_types, generated, changed)?;
            *local_types = orig_locals;
        }
        Expression::RepeatWhile { condition, binder, body } => {
            scan_and_monomorphize_def(condition, scope, def_templates, local_types, generated, changed)?;
            let orig_locals = local_types.clone();
            if let Some(b) = binder {
                local_types.insert(b.clone(), Type::USize);
            }
            scan_and_monomorphize_def(body, scope, def_templates, local_types, generated, changed)?;
            *local_types = orig_locals;
        }
        Expression::RepeatUntil { condition, binder, body } => {
            let orig_locals = local_types.clone();
            if let Some(b) = binder {
                local_types.insert(b.clone(), Type::USize);
            }
            scan_and_monomorphize_def(body, scope, def_templates, local_types, generated, changed)?;
            *local_types = orig_locals;
            scan_and_monomorphize_def(condition, scope, def_templates, local_types, generated, changed)?;
        }
        Expression::If { arms } => {
            for arm in arms {
                let orig_locals = local_types.clone();
                if let crate::syntax::IfCondition::Expression(cond) = &mut arm.condition {
                    scan_and_monomorphize_def(cond, scope, def_templates, local_types, generated, changed)?;
                }
                scan_and_monomorphize_def(&mut arm.body, scope, def_templates, local_types, generated, changed)?;
                *local_types = orig_locals;
            }
        }
        Expression::Match { target, arms, binding_name } => {
            scan_and_monomorphize_def(target, scope, def_templates, local_types, generated, changed)?;
            if let Some(target_ty) = infer_expr_type_with_generated(target, local_types, scope, generated) {
                let resolved_target = resolve_type_alias_deep(&target_ty, scope);
                if !matches!(resolved_target, Type::Union(_)) {
                    let mut matched_arm_idx = None;
                    for (idx, arm) in arms.iter().enumerate() {
                        if let Some(vt) = &arm.variant_type {
                            if type_matches_pattern(&target_ty, vt, scope) {
                                matched_arm_idx = Some(idx);
                                break;
                            }
                        } else {
                            matched_arm_idx = Some(idx);
                            break;
                        }
                    }

                    if let Some(matched_idx) = matched_arm_idx {
                        let matched_arm = arms[matched_idx].clone();
                        let target_expr = (**target).clone();
                        let b_name = binding_name.clone();

                        let mut rewritten = if b_name.is_empty() {
                            Expression::Block(vec![
                                Expression::Discard(Box::new(target_expr)),
                                *matched_arm.body,
                            ])
                        } else {
                            Expression::Block(vec![
                                Expression::Let {
                                    name: b_name,
                                    value: Box::new(target_expr),
                                },
                                *matched_arm.body,
                            ])
                        };

                        scan_and_monomorphize_def(&mut rewritten, scope, def_templates, local_types, generated, changed)?;
                        *expr = rewritten;
                        *changed = true;
                        return Ok(());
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
                let orig_locals = local_types.clone();
                if let Some(vt) = &arm.variant_type {
                    local_types.insert(binding_name.clone(), vt.clone());
                } else if !unhandled_variants.is_empty() {
                    let narrowed = if unhandled_variants.len() == 1 {
                        unhandled_variants[0].clone()
                    } else {
                        unify_types_to_sum_type(&unhandled_variants, scope)
                    };
                    local_types.insert(binding_name.clone(), narrowed);
                } else if !binding_name.is_empty() {
                    if let Some(target_ty) = infer_expr_type_with_generated(target, local_types, scope, generated) {
                        local_types.insert(binding_name.clone(), target_ty);
                    }
                }
                scan_and_monomorphize_def(&mut arm.body, scope, def_templates, local_types, generated, changed)?;
                *local_types = orig_locals;
            }
        }
        Expression::Binary { left, right, .. } | Expression::Comparison { left, right, .. } => {
            scan_and_monomorphize_def(left, scope, def_templates, local_types, generated, changed)?;
            scan_and_monomorphize_def(right, scope, def_templates, local_types, generated, changed)?;
        }
        Expression::Cast { expression, .. }
        | Expression::Slice(expression)
        | Expression::SizeOf(expression)
        | Expression::AddressOf { expression, .. }
        | Expression::Dereference(expression)
        | Expression::Defer(expression)
        | Expression::Discard(expression)
        | Expression::Return(expression)
        | Expression::Yield(expression) => {
            scan_and_monomorphize_def(expression, scope, def_templates, local_types, generated, changed)?;
        }
        Expression::AsTypeOf { expression, target } => {
            scan_and_monomorphize_def(expression, scope, def_templates, local_types, generated, changed)?;
            scan_and_monomorphize_def(target, scope, def_templates, local_types, generated, changed)?;
        }
        Expression::Index { expression, index } => {
            scan_and_monomorphize_def(expression, scope, def_templates, local_types, generated, changed)?;
            scan_and_monomorphize_def(index, scope, def_templates, local_types, generated, changed)?;
        }
        Expression::Member { expression, .. } => {
            scan_and_monomorphize_def(expression, scope, def_templates, local_types, generated, changed)?;
        }
        Expression::Array(elements) | Expression::Tuple(elements) => {
            for el in elements.iter_mut() {
                scan_and_monomorphize_def(el, scope, def_templates, local_types, generated, changed)?;
            }
            if elements.iter().any(|e| matches!(crate::syntax::unspanned_expression(e), Expression::Spread(_))) {
                let mut expanded = Vec::new();
                let mut all_known = true;
                for el in elements.iter() {
                    if let Expression::Spread(inner) = crate::syntax::unspanned_expression(el) {
                        if let Some(t) = infer_expr_type_with_generated(inner, local_types, scope, generated) {
                            let resolved = resolve_type_alias_deep(&t, scope);
                            match resolved {
                                Type::Array { size, .. } => {
                                    for i in 0..size {
                                        expanded.push(Expression::Index {
                                            expression: inner.clone(),
                                            index: Box::new(Expression::Integer(i as i64)),
                                        });
                                    }
                                }
                                Type::Tuple(tys) => {
                                    for i in 0..tys.len() {
                                        expanded.push(Expression::Member {
                                            expression: inner.clone(),
                                            field: i.to_string(),
                                        });
                                    }
                                }
                                _ => {
                                    all_known = false;
                                    break;
                                }
                            }
                        } else {
                            all_known = false;
                            break;
                        }
                    } else {
                        expanded.push(el.clone());
                    }
                }
                if all_known {
                    *elements = expanded;
                    *changed = true;
                }
            }
        }
        Expression::Struct(fields) => {
            for f in fields.iter_mut() {
                scan_and_monomorphize_def(&mut f.value, scope, def_templates, local_types, generated, changed)?;
            }
            if fields.iter().any(|f| f.name.is_none()) {
                let mut expanded_fields: Vec<StructFieldInit> = Vec::new();
                let mut all_known = true;
                for f in fields.iter() {
                    if f.name.is_none() {
                        if let Some(t) = infer_expr_type_with_generated(&f.value, local_types, scope, generated) {
                            let resolved = resolve_type_alias_deep(&t, scope);
                            match resolved {
                                Type::Struct(s_fields) => {
                                    for sf in s_fields {
                                        let member_expr = Expression::Member {
                                            expression: Box::new(f.value.clone()),
                                            field: sf.name.clone(),
                                        };
                                        if let Some(existing) = expanded_fields.iter_mut().find(|ex| ex.name.as_ref() == Some(&sf.name)) {
                                            existing.value = member_expr;
                                        } else {
                                            expanded_fields.push(StructFieldInit {
                                                name: Some(sf.name),
                                                value: member_expr,
                                            });
                                        }
                                    }
                                }
                                _ => {
                                    all_known = false;
                                    break;
                                }
                            }
                        } else {
                            all_known = false;
                            break;
                        }
                    } else {
                        let name = f.name.as_ref().unwrap();
                        if let Some(existing) = expanded_fields.iter_mut().find(|ex| ex.name.as_ref() == Some(name)) {
                            existing.value = f.value.clone();
                        } else {
                            expanded_fields.push(f.clone());
                        }
                    }
                }
                if all_known {
                    *fields = expanded_fields;
                    *changed = true;
                }
            }
        }
        Expression::Let { value, .. } => {
            scan_and_monomorphize_def(value, scope, def_templates, local_types, generated, changed)?;
        }
        Expression::Var { value, .. } => {
            if let Some(v) = value {
                scan_and_monomorphize_def(v, scope, def_templates, local_types, generated, changed)?;
            }
        }
        Expression::Assign { target, value } => {
            scan_and_monomorphize_def(target, scope, def_templates, local_types, generated, changed)?;
            scan_and_monomorphize_def(value, scope, def_templates, local_types, generated, changed)?;
        }
        Expression::Spread(inner) => {
            scan_and_monomorphize_def(inner, scope, def_templates, local_types, generated, changed)?;
        }
        Expression::Identifier(_)
        | Expression::Integer(_)
        | Expression::String(_)
        | Expression::Symbol(_)
        | Expression::Break
        | Expression::Continue
        | Expression::Context
        | Expression::CallerSourceLocation
        | Expression::Src { .. } => {}
    }
    Ok(())
}

pub fn specialise_def_functions(
    modules: &mut [LogicalModule],
    module_scopes: &mut [ModuleScope],
) -> Result<(), String> {
    let mut changed = true;
    let mut iterations = 0;

    while changed {
        changed = false;
        iterations += 1;
        if iterations > 128 {
            return Err(
                "def function specialisation depth limit exceeded (possible cyclic recursion)"
                    .to_string(),
            );
        }

        let mut def_templates: HashMap<String, (String, Definition)> = HashMap::new();
        for scope in module_scopes.iter() {
            for (name, prov) in &scope.definitions {
                if prov.item.is_polymorphic {
                    def_templates.insert(name.clone(), (prov.originating_file.clone(), prov.item.clone()));
                }
            }
        }
        for module in modules.iter() {
            for file in &module.source_files {
                for def in &file.definitions {
                    if def.is_polymorphic {
                        def_templates.insert(def.name.clone(), (file.file_path.clone(), def.clone()));
                    }
                }
            }
        }

        if def_templates.is_empty() {
            break;
        }

        let mut all_generated = Vec::new();

        for (module, scope) in modules.iter_mut().zip(module_scopes.iter()) {
            for file in &mut module.source_files {
                for def in &mut file.definitions {
                    if def.is_polymorphic {
                        continue;
                    }
                    let mut local_types = HashMap::new();
                    if let Some(sig) = &def.signature {
                        for p in &sig.parameters {
                            local_types.insert(p.name.clone(), p.ty.clone());
                        }
                    }
                    scan_and_monomorphize_def(
                        &mut def.value,
                        scope,
                        &def_templates,
                        &mut local_types,
                        &mut all_generated,
                        &mut changed,
                    )?;
                }
            }
        }

        for item in all_generated {
            let spec_name = item.specialized_def.name.clone();

            for module in modules.iter_mut() {
                for file in &mut module.source_files {
                    if file.file_path == item.originating_file {
                        if !file.definitions.iter().any(|d| d.name == spec_name) {
                            file.definitions.push(item.specialized_def.clone());
                        }
                        break;
                    }
                }
            }

            for scope in module_scopes.iter_mut() {
                if scope.definitions.contains_key(&item.base_name)
                    && !scope.definitions.contains_key(&spec_name)
                {
                    scope.definitions.insert(
                        spec_name.clone(),
                        crate::sema::SymbolProvenance {
                            item: item.specialized_def.clone(),
                            originating_file: item.originating_file.clone(),
                        },
                    );
                }
            }
        }

        for (module, scope) in modules.iter().zip(module_scopes.iter_mut()) {
            for file in &module.source_files {
                for def in &file.definitions {
                    if let Some(prov) = scope.definitions.get_mut(&def.name) {
                        prov.item = def.clone();
                    }
                }
            }
        }
    }

    Ok(())
}

