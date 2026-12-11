use std::collections::HashMap;
use inkwell::types::{BasicMetadataTypeEnum, BasicType, FunctionType, StructType};
use inkwell::values::{BasicValueEnum, IntValue, PointerValue};
use inkwell::{AddressSpace, IntPredicate};
use crate::sema::Checker;
use crate::syntax::{
    BinaryOperator, ComparisonOperator, Expression, IfArm, IfCondition, MatchArm, Signature,
    StructFieldInit, StructFieldType, Type, format_error, unspanned_expression,
};
use super::{Binding, BlockContext, Codegen, LocalVar, LoopContext, block_contains_yield};

impl<'ctx> Codegen<'ctx> {
    pub(super) fn codegen_box_value(&mut self, expression: &Expression) -> Result<Binding<'ctx>, String> {
        let value = self.codegen_expression(expression)?;
        let value_type = self.binding_type(&value)?;
        let value_llvm_type = self.llvm_type(&value_type)?;
        let function = self.builder.get_insert_block()
            .and_then(|block| block.get_parent())
            .ok_or_else(|| ".&box cannot be evaluated outside a function".to_string())?;
        let storage = self.create_entry_block_alloca(function, value_llvm_type, "boxed.value")?;
        self.builder.build_store(storage, self.binding_basic_value(&value)?)
            .map_err(|error| error.to_string())?;

        let raw_pointer_type = self.context.ptr_type(AddressSpace::default());
        let data_pointer = self.builder.build_pointer_cast(storage, raw_pointer_type, "boxed.data")
            .map_err(|error| error.to_string())?;
        let info_pointer = self.type_info_pointer(&value_type)?;
        let boxed_type = self.llvm_type(&Checker::generic_type())?.into_struct_type();
        let boxed_value = boxed_type.const_zero();
        let boxed_value = self.builder.build_insert_value(boxed_value, data_pointer, 0, "boxed.data.field")
            .map_err(|error| error.to_string())?.into_struct_value();
        let boxed_value = self.builder.build_insert_value(boxed_value, info_pointer, 1, "boxed.info.field")
            .map_err(|error| error.to_string())?.into_struct_value();

        Ok(Binding::Struct {
            ty: Checker::generic_type(),
            value: boxed_value,
            storage: None,
        })
    }

    pub(super) fn codegen_expression(&mut self, expression: &Expression) -> Result<Binding<'ctx>, String> {
        match expression {
            Expression::Spanned { expression, span } => {
                let old_span = self.current_span.replace(span.clone());
                let res = self
                    .codegen_expression(expression)
                    .map_err(|error| format_error(span, &error));
                self.current_span = old_span;
                res
            }
            Expression::Integer(value) => Ok(Binding::Integer {
                ty: Type::S32,
                value: self.context.i32_type().const_int(*value as u64, true),
            }),
            Expression::Symbol(name) => {
                let empty_struct = self.context.struct_type(&[], false).const_zero();
                Ok(Binding::Symbol {
                    name: name.clone(),
                    value: empty_struct,
                })
            }
            Expression::String(value) => self.codegen_string_literal(value),
            Expression::Struct(fields) => self.codegen_struct_literal(fields),
            Expression::Spread(inner) => self.codegen_expression(inner),
            Expression::Tuple(elements) => self.codegen_tuple_literal(elements),
            Expression::Context => {
                let ptr = self
                    .current_context_ptr
                    .ok_or_else(|| "missing @ctx in current function".to_string())?;
                let ctx_ty = Checker::context_type();
                let llvm_ty = self.llvm_type(&ctx_ty)?;
                let loaded = self
                    .builder
                    .build_load(llvm_ty, ptr, "ctx_val")
                    .map_err(|e| e.to_string())?
                    .into_struct_value();
                Ok(Binding::Struct {
                    ty: ctx_ty,
                    value: loaded,
                    storage: Some(ptr),
                })
            }
            Expression::CallerSourceLocation => {
                let loc_val = self
                    .current_caller_source_location
                    .ok_or_else(|| "@caller_source_location used in function without '@caller_source_location' in signature".to_string())?;
                Ok(Binding::Struct {
                    ty: Checker::source_location_type(),
                    value: loc_val.into_struct_value(),
                    storage: None,
                })
            }
            Expression::Src { line, file } => {
                let fields = vec![
                    crate::syntax::StructFieldInit {
                        name: Some("line".to_string()),
                        value: Expression::Cast {
                            expression: Box::new(Expression::Integer(*line as i64)),
                            ty: Type::U64,
                        },
                    },
                    crate::syntax::StructFieldInit {
                        name: Some("file".to_string()),
                        value: Expression::String(file.as_bytes().to_vec()),
                    },
                ];
                let mut binding = self.codegen_struct_literal(&fields)?;
                if let Binding::Struct { ty, .. } = &mut binding {
                    *ty = Checker::source_location_type();
                }
                Ok(binding)
            }
            Expression::Identifier(name) => {
                if let Some(local) = self.lookup_local(name) {
                    let resolved_local_ty = self.resolve_alias_root(&local.ty)?;
                    if matches!(resolved_local_ty, Type::Struct(_) | Type::Tuple(_)) {
                        let loaded = self
                            .builder
                            .build_load(self.llvm_type(&local.ty)?, local.alloca, name)
                            .map_err(|e| e.to_string())?
                            .into_struct_value();

                        return Ok(Binding::Struct {
                            ty: local.ty.clone(),
                            value: loaded,
                            storage: Some(local.alloca),
                        });
                    }

                    if let Type::Union(_) = resolved_local_ty {
                        let loaded = self
                            .builder
                            .build_load(self.llvm_type(&local.ty)?, local.alloca, name)
                            .map_err(|e| e.to_string())?
                            .into_struct_value();

                        return Ok(Binding::Union {
                            ty: local.ty.clone(),
                            value: loaded,
                            storage: Some(local.alloca),
                        });
                    }

                    if let Type::Array { .. } = resolved_local_ty {
                        let loaded = self
                            .builder
                            .build_load(self.llvm_type(&local.ty)?, local.alloca, name)
                            .map_err(|e| e.to_string())?
                            .into_array_value();

                        return Ok(Binding::Array {
                            ty: local.ty.clone(),
                            value: loaded,
                            storage: Some(local.alloca),
                        });
                    }

                    let loaded = self
                        .builder
                        .build_load(self.llvm_type(&local.ty)?, local.alloca, name)
                        .map_err(|e| e.to_string())?;
                    return self.binding_from_basic_value(&local.ty, loaded);
                }

                if let Some(global_var) = self.resolve_global(name).cloned() {
                    let resolved_global_ty = self.resolve_alias_root(&global_var.ty)?;
                    if matches!(resolved_global_ty, Type::Struct(_) | Type::Tuple(_)) {
                        let loaded = self
                            .builder
                            .build_load(self.llvm_type(&global_var.ty)?, global_var.pointer, name)
                            .map_err(|e| e.to_string())?
                            .into_struct_value();

                        return Ok(Binding::Struct {
                            ty: global_var.ty.clone(),
                            value: loaded,
                            storage: Some(global_var.pointer),
                        });
                    }

                    if let Type::Union(_) = resolved_global_ty {
                        let loaded = self
                            .builder
                            .build_load(self.llvm_type(&global_var.ty)?, global_var.pointer, name)
                            .map_err(|e| e.to_string())?
                            .into_struct_value();

                        return Ok(Binding::Union {
                            ty: global_var.ty.clone(),
                            value: loaded,
                            storage: Some(global_var.pointer),
                        });
                    }

                    if let Type::Array { .. } = resolved_global_ty {
                        let loaded = self
                            .builder
                            .build_load(self.llvm_type(&global_var.ty)?, global_var.pointer, name)
                            .map_err(|e| e.to_string())?
                            .into_array_value();

                        return Ok(Binding::Array {
                            ty: global_var.ty.clone(),
                            value: loaded,
                            storage: Some(global_var.pointer),
                        });
                    }

                    let loaded = self
                        .builder
                        .build_load(self.llvm_type(&global_var.ty)?, global_var.pointer, name)
                        .map_err(|e| e.to_string())?;
                    return self.binding_from_basic_value(&global_var.ty, loaded);
                }

                if let Some((function, sig_opt)) = self.resolve_function(name) {
                    let sig = sig_opt.unwrap_or(Signature {
                        parameters: vec![],
                        return_type: Box::new(Type::Symbol("none".to_string())),
                        is_variadic: false,
                        uses_ctx: false,
                        uses_caller_location: false,
                    });
                    return Ok(Binding::Function {
                        signature: sig,
                        value: function,
                    });
                }

                Err(format!("unknown identifier '{}'", name))
            }
            Expression::Block(exprs) => {
                if exprs.iter().any(block_contains_yield) {
                    if let Some(current_bb) = self.builder.get_insert_block() {
                        if let Some(current_fn) = current_bb.get_parent() {
                            let id = self.branch_counter;
                            self.branch_counter += 1;
                            let merge_bb = self
                                .context
                                .append_basic_block(current_fn, &format!("block.merge.{}", id));

                            let defer_scope_idx = self.defer_stack.len();
                            self.defer_stack.push(Vec::new());

                            self.block_stack.push(BlockContext {
                                merge_bb,
                                result_slot: None,
                                result_ty: None,
                                defer_scope_idx,
                            });

                            self.local_scopes.push(HashMap::new());
                            let mut last_binding = self.symbol_binding("none");
                            for expr in exprs {
                                if let Some(bb) = self.builder.get_insert_block() {
                                    if bb.get_terminator().is_some() {
                                        break;
                                    }
                                }
                                last_binding = self.codegen_expression(expr)?;
                            }

                            let has_no_terminator = self
                                .builder
                                .get_insert_block()
                                .map_or(false, |bb| bb.get_terminator().is_none());

                            let block_defers = self.defer_stack.pop().unwrap_or_default();
                            if has_no_terminator {
                                for d in block_defers.into_iter().rev() {
                                    self.codegen_expression(&d)?;
                                }
                            }
                            self.local_scopes.pop();

                            let block_ctx = self.block_stack.pop().unwrap();

                            if let Some(bb) = self.builder.get_insert_block() {
                                if bb.get_terminator().is_none() {
                                    self.builder
                                        .build_unconditional_branch(merge_bb)
                                        .map_err(|e| e.to_string())?;
                                }
                            }

                            self.builder.position_at_end(merge_bb);

                            if let (Some(alloca), Some(ty)) = (block_ctx.result_slot, block_ctx.result_ty) {
                                let llvm_ty = self.llvm_type(&ty)?;
                                let loaded = self
                                    .builder
                                    .build_load(llvm_ty, alloca, "yield.val")
                                    .map_err(|e| e.to_string())?;
                                return self.binding_from_basic_value(&ty, loaded);
                            } else {
                                return Ok(last_binding);
                            }
                        }
                    }
                }

                self.defer_stack.push(Vec::new());
                self.local_scopes.push(HashMap::new());
                let mut last_binding = self.symbol_binding("none");
                for expr in exprs {
                    if let Some(bb) = self.builder.get_insert_block() {
                        if bb.get_terminator().is_some() {
                            break;
                        }
                    }
                    last_binding = self.codegen_expression(expr)?;
                }

                let has_no_terminator = self
                    .builder
                    .get_insert_block()
                    .map_or(false, |bb| bb.get_terminator().is_none());

                let block_defers = self.defer_stack.pop().unwrap_or_default();
                if has_no_terminator {
                    for d in block_defers.into_iter().rev() {
                        self.codegen_expression(&d)?;
                    }
                }
                self.local_scopes.pop();
                Ok(last_binding)
            }
            Expression::Discard(expr) => {
                self.codegen_expression(expr)?;
                Ok(self.symbol_binding("none"))
            }
            Expression::Defer(expr) => {
                if let Some(scope) = self.defer_stack.last_mut() {
                    scope.push(*expr.clone());
                }
                Ok(self.symbol_binding("none"))
            }
            Expression::Return(expr) => {
                let mut binding = self.codegen_expression(expr)?;
                if let Some(bb) = self.builder.get_insert_block() {
                    if bb.get_terminator().is_some() {
                        return Ok(self.symbol_binding("none"));
                    }
                }
                if let Some(target_ty) = self.current_function_return_type.clone() {
                    if target_ty != Type::Never && target_ty != Type::Inferred {
                        let actual_ty = self.binding_type(&binding)?;
                        if actual_ty != target_ty {
                            if let Ok(cast_val) = self.codegen_cast(binding.clone(), target_ty) {
                                binding = cast_val;
                            }
                        }
                    }
                }
                self.run_all_defers()?;
                self.exit_current_scope()?;
                self.build_return(&binding)?;
                Ok(self.symbol_binding("none"))
            }
            Expression::Yield(expr) => {
                let mut binding = self.codegen_expression(expr)?;
                let ty = self.binding_type(&binding)?;

                if self.block_stack.is_empty() {
                    return Err("cannot yield outside of block".to_string());
                }

                let (merge_bb, existing_slot, target_ty_opt, defer_scope_idx) = {
                    let ctx = self.block_stack.last().unwrap();
                    (ctx.merge_bb, ctx.result_slot, ctx.result_ty.clone(), ctx.defer_scope_idx)
                };

                let alloca = match existing_slot {
                    Some(slot) => {
                        if let Some(target_ty) = target_ty_opt {
                            if target_ty != ty {
                                if let Ok(cast_val) = self.codegen_cast(binding.clone(), target_ty) {
                                    binding = cast_val;
                                }
                            }
                        }
                        slot
                    }
                    None => {
                        let current_fn = self.builder.get_insert_block().unwrap().get_parent().unwrap();
                        let llvm_ty = self.llvm_type(&ty)?;
                        let slot = self.create_entry_block_alloca(current_fn, llvm_ty, "yield.slot")?;
                        let ctx = self.block_stack.last_mut().unwrap();
                        ctx.result_slot = Some(slot);
                        ctx.result_ty = Some(ty);
                        slot
                    }
                };

                let val = self.binding_basic_value(&binding)?;
                self.builder.build_store(alloca, val).map_err(|e| e.to_string())?;
                self.run_defers_down_to(defer_scope_idx)?;
                self.builder.build_unconditional_branch(merge_bb).map_err(|e| e.to_string())?;

                Ok(self.symbol_binding("none"))
            }
            Expression::Break => {
                let loop_ctx = self
                    .loop_stack
                    .last()
                    .ok_or_else(|| "cannot break outside of loop".to_string())?
                    .clone();
                self.run_defers_down_to(loop_ctx.defer_depth)?;
                self.builder
                    .build_unconditional_branch(loop_ctx.break_bb)
                    .map_err(|e| e.to_string())?;
                Ok(self.symbol_binding("none"))
            }
            Expression::Continue => {
                let loop_ctx = self
                    .loop_stack
                    .last()
                    .ok_or_else(|| "cannot continue outside of loop".to_string())?
                    .clone();
                self.run_defers_down_to(loop_ctx.defer_depth)?;
                self.builder
                    .build_unconditional_branch(loop_ctx.continue_bb)
                    .map_err(|e| e.to_string())?;
                Ok(self.symbol_binding("none"))
            }
            Expression::Let { name, value } => {
                let current_binding = self.codegen_expression(value)?;
                let ty = self.binding_type(&current_binding)?;
                let llvm_ty = self.llvm_type(&ty)?;

                let alloca = self
                    .builder
                    .build_alloca(llvm_ty, name)
                    .map_err(|e| e.to_string())?;

                let val = self.binding_basic_value(&current_binding)?;
                self.builder
                    .build_store(alloca, val)
                    .map_err(|e| e.to_string())?;

                self.local_scopes
                    .last_mut()
                    .unwrap()
                    .insert(name.clone(), LocalVar { ty, alloca });
                Ok(self.symbol_binding("none"))
            }
            Expression::Var { name, ty, value } => {
                if let Some(val_expr) = value {
                    let current_binding = self.codegen_expression(val_expr)?;
                    let expr_ty = self.binding_type(&current_binding)?;
                    let final_ty = ty.as_ref().unwrap_or(&expr_ty);
                    let coerced_binding = self.coerce_to_type(current_binding, final_ty)?;
                    let llvm_ty = self.llvm_type(final_ty)?;

                    let alloca = self
                        .builder
                        .build_alloca(llvm_ty, name)
                        .map_err(|e| e.to_string())?;

                    let val = self.binding_basic_value(&coerced_binding)?;
                    self.builder
                        .build_store(alloca, val)
                        .map_err(|e| e.to_string())?;

                    self.local_scopes.last_mut().unwrap().insert(
                        name.clone(),
                        LocalVar {
                            ty: final_ty.clone(),
                            alloca,
                        },
                    );
                } else if let Some(decl_ty) = ty {
                    let llvm_ty = self.llvm_type(decl_ty)?;

                    let alloca = self
                        .builder
                        .build_alloca(llvm_ty, name)
                        .map_err(|e| e.to_string())?;

                    self.local_scopes.last_mut().unwrap().insert(
                        name.clone(),
                        LocalVar {
                            ty: decl_ty.clone(),
                            alloca,
                        },
                    );
                }
                Ok(self.symbol_binding("none"))
            }
            Expression::Assign { target, value } => {
                let current_binding = self.codegen_expression(value)?;
                match unspanned_expression(target) {
                    Expression::Context => {
                        let ptr = self.ensure_context_is_local()?;
                        let ctx_ty = Checker::context_type();
                        let coerced_binding = self.coerce_to_type(current_binding, &ctx_ty)?;
                        let val = self.binding_basic_value(&coerced_binding)?;
                        self.builder
                            .build_store(ptr, val)
                            .map_err(|e| e.to_string())?;

                        Ok(self.symbol_binding("none"))
                    }
                    Expression::Identifier(name) => {
                        let (local_alloca, local_ty) = if let Some(local) = self.lookup_local(name) {
                            (local.alloca, local.ty.clone())
                        } else {
                            let ty = self.binding_type(&current_binding)?;
                            let llvm_ty = self.llvm_type(&ty)?;
                            let alloca = self
                                .builder
                                .build_alloca(llvm_ty, name)
                                .map_err(|e| e.to_string())?;
                            self.local_scopes.last_mut().unwrap().insert(
                                name.clone(),
                                LocalVar {
                                    ty: ty.clone(),
                                    alloca,
                                },
                            );
                            (alloca, ty)
                        };

                        let coerced_binding = self.coerce_to_type(current_binding, &local_ty)?;
                        let val = self.binding_basic_value(&coerced_binding)?;
                        self.builder
                            .build_store(local_alloca, val)
                            .map_err(|e| e.to_string())?;

                        Ok(self.symbol_binding("none"))
                    }
                    Expression::Dereference(ptr_expr) => {
                        let ptr_binding = self.codegen_expression(ptr_expr)?;
                        let ptr_type = self.binding_type(&ptr_binding)?;
                        let Type::Pointer { element, .. } = ptr_type else {
                            return Err(format!(
                                "expected pointer type for dereference assignment, found {}",
                                ptr_type
                            ));
                        };
                        if *element == Type::Opaque {
                            return Err(
                                "cannot assign through untyped pointer 'opaque.&'".to_string()
                            );
                        }
                        let dest_ptr = match ptr_binding {
                            Binding::Pointer { value, .. } => value,
                            _ => {
                                return Err("expected pointer binding for dereference assignment"
                                    .to_string());
                            }
                        };

                        let coerced_binding = self.coerce_to_type(current_binding, &element)?;
                        let val = self.binding_basic_value(&coerced_binding)?;
                        self.builder
                            .build_store(dest_ptr, val)
                            .map_err(|e| e.to_string())?;

                        Ok(self.symbol_binding("none"))
                    }
                    Expression::Member { .. } => {
                        if let Expression::Member { expression: base, .. } = unspanned_expression(target) {
                            if matches!(unspanned_expression(base), Expression::Context) {
                                self.ensure_context_is_local()?;
                            }
                        }
                        let dest_ptr_binding = self.codegen_address_of(target)?;
                        let Type::Pointer { element, .. } = self.binding_type(&dest_ptr_binding)? else {
                            return Err("expected pointer from address-of member in assignment".to_string());
                        };
                        let dest_ptr = match dest_ptr_binding {
                            Binding::Pointer { value, .. } => value,
                            _ => return Err("expected pointer binding for member assignment".to_string()),
                        };
                        let coerced_binding = self.coerce_to_type(current_binding, &element)?;
                        let val = self.binding_basic_value(&coerced_binding)?;
                        self.builder
                            .build_store(dest_ptr, val)
                            .map_err(|e| e.to_string())?;

                        Ok(self.symbol_binding("none"))
                    }
                    _ => Err("unsupported assignment target".to_string()),
                }
            }
            Expression::Repeat {
                count,
                binder,
                body,
            } => {
                let count_binding = self.codegen_expression(count)?;
                let count_val = self.binding_int_value(&count_binding)?;
                let count_ty = self.binding_type(&count_binding)?;
                let count_is_signed = self.is_signed(&count_ty);

                let limit = if count_is_signed {
                    self.builder.build_int_s_extend_or_bit_cast(
                        count_val,
                        self.ptr_sized_int_type(),
                        "repeat_limit",
                    )
                } else {
                    self.builder.build_int_z_extend_or_bit_cast(
                        count_val,
                        self.ptr_sized_int_type(),
                        "repeat_limit",
                    )
                }
                .map_err(|e| e.to_string())?;

                let current_block = self
                    .builder
                    .get_insert_block()
                    .ok_or_else(|| "cannot generate repeat outside basic block".to_string())?;
                let current_fn = current_block
                    .get_parent()
                    .ok_or_else(|| "current block has no parent function".to_string())?;

                let id = self.branch_counter;
                self.branch_counter += 1;

                let cond_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("repeat.cond.{}", id));
                let body_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("repeat.body.{}", id));
                let step_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("repeat.step.{}", id));
                let merge_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("repeat.merge.{}", id));

                let counter_alloca = self
                    .builder
                    .build_alloca(self.ptr_sized_int_type(), &format!("repeat.counter.{}", id))
                    .map_err(|e| e.to_string())?;

                self.builder
                    .build_store(counter_alloca, self.ptr_sized_int_type().const_zero())
                    .map_err(|e| e.to_string())?;

                let binder_alloca = if let Some(name) = binder {
                    let binder_llvm_ty = self.llvm_type(&count_ty)?;
                    let alloca = self
                        .builder
                        .build_alloca(binder_llvm_ty, &format!("repeat.binder.{}.{}", name, id))
                        .map_err(|e| e.to_string())?;
                    Some(alloca)
                } else {
                    None
                };

                self.builder
                    .build_unconditional_branch(cond_bb)
                    .map_err(|e| e.to_string())?;

                // --- Condition Block ---
                self.builder.position_at_end(cond_bb);
                let current_idx = self
                    .builder
                    .build_load(self.ptr_sized_int_type(), counter_alloca, "i")
                    .map_err(|e| e.to_string())?
                    .into_int_value();

                let has_next = self
                    .builder
                    .build_int_compare(
                        if count_is_signed {
                            IntPredicate::SLT
                        } else {
                            IntPredicate::ULT
                        },
                        current_idx,
                        limit,
                        "repeat_cmp",
                    )
                    .map_err(|e| e.to_string())?;

                self.builder
                    .build_conditional_branch(has_next, body_bb, merge_bb)
                    .map_err(|e| e.to_string())?;

                // --- Body Block ---
                self.builder.position_at_end(body_bb);
                if let (Some(name), Some(alloca)) = (binder, binder_alloca) {
                    self.local_scopes.push(HashMap::new());
                    let idx_binding = Binding::Integer {
                        ty: Type::USize,
                        value: current_idx,
                    };
                    let casted_binding = self.codegen_cast(idx_binding, count_ty.clone())?;
                    let val = self.binding_basic_value(&casted_binding)?;
                    self.builder
                        .build_store(alloca, val)
                        .map_err(|e| e.to_string())?;
                    self.local_scopes.last_mut().unwrap().insert(
                        name.clone(),
                        LocalVar {
                            ty: count_ty.clone(),
                            alloca,
                        },
                    );
                }

                let loop_defer_depth = self.defer_stack.len();
                self.loop_stack.push(LoopContext {
                    continue_bb: step_bb,
                    break_bb: merge_bb,
                    defer_depth: loop_defer_depth,
                });
                self.codegen_expression(body)?;
                self.loop_stack.pop();

                if binder.is_some() {
                    self.local_scopes.pop();
                }

                if let Some(bb) = self.builder.get_insert_block() {
                    if bb.get_terminator().is_none() {
                        self.builder
                            .build_unconditional_branch(step_bb)
                            .map_err(|e| e.to_string())?;
                    }
                }

                // --- Step Block ---
                self.builder.position_at_end(step_bb);
                let cur = self
                    .builder
                    .build_load(self.ptr_sized_int_type(), counter_alloca, "cur_i")
                    .map_err(|e| e.to_string())?
                    .into_int_value();
                let next = self
                    .builder
                    .build_int_add(
                        cur,
                        self.ptr_sized_int_type().const_int(1, false),
                        "next_i",
                    )
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_store(counter_alloca, next)
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_unconditional_branch(cond_bb)
                    .map_err(|e| e.to_string())?;

                self.builder.position_at_end(merge_bb);
                Ok(self.symbol_binding("none"))
            }
            Expression::For {
                iterable,
                binder,
                body,
            } => {
                let iter_binding = self.codegen_expression(iterable)?;
                let iter_ty = self.binding_type(&iter_binding)?;

                let (element_ty, len_val, data_ptr) = match iter_ty {
                    Type::Array { ref element, size } => {
                        let len = self.ptr_sized_int_type().const_int(size as u64, false);
                        let elem_clone = (**element).clone();
                        let storage = self.array_storage(iter_binding, &elem_clone, size)?;
                        let llvm_array_type = self
                            .llvm_type(&Type::Array {
                                element: Box::new(elem_clone.clone()),
                                size,
                            })?
                            .into_array_type();
                        let zero = self.ptr_sized_int_type().const_zero();
                        let first_elem_ptr = unsafe {
                            self.builder
                                .build_gep(llvm_array_type, storage, &[zero, zero], "for_arr_data")
                                .map_err(|e| e.to_string())?
                        };
                        (elem_clone, len, first_elem_ptr)
                    }
                    ref other if self.is_slice_type(other)? => {
                        let elem_ty = self.slice_element_type(other)?;
                        let slice_struct = match iter_binding {
                            Binding::Struct { value, .. } => value,
                            _ => self.binding_basic_value(&iter_binding)?.into_struct_value(),
                        };
                        let ptr_val = self
                            .builder
                            .build_extract_value(slice_struct, 0, "sliceptr")
                            .map_err(|e| e.to_string())?
                            .into_pointer_value();
                        let len_val = self
                            .builder
                            .build_extract_value(slice_struct, 1, "slicelen")
                            .map_err(|e| e.to_string())?
                            .into_int_value();
                        (elem_ty, len_val, ptr_val)
                    }
                    other => return Err(format!("cannot iterate over type {}", other)),
                };

                let current_block = self
                    .builder
                    .get_insert_block()
                    .ok_or_else(|| "cannot generate for loop outside basic block".to_string())?;
                let current_fn = current_block
                    .get_parent()
                    .ok_or_else(|| "current block has no parent function".to_string())?;

                let id = self.branch_counter;
                self.branch_counter += 1;

                let cond_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("for.cond.{}", id));
                let body_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("for.body.{}", id));
                let step_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("for.step.{}", id));
                let merge_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("for.merge.{}", id));

                let counter_alloca = self
                    .builder
                    .build_alloca(self.ptr_sized_int_type(), &format!("for.counter.{}", id))
                    .map_err(|e| e.to_string())?;

                self.builder
                    .build_store(counter_alloca, self.ptr_sized_int_type().const_zero())
                    .map_err(|e| e.to_string())?;

                let binder_alloca = if let Some(name) = binder {
                    let binder_llvm_ty = self.llvm_type(&element_ty)?;
                    let alloca = self
                        .builder
                        .build_alloca(binder_llvm_ty, &format!("for.binder.{}.{}", name, id))
                        .map_err(|e| e.to_string())?;
                    Some(alloca)
                } else {
                    None
                };

                self.builder
                    .build_unconditional_branch(cond_bb)
                    .map_err(|e| e.to_string())?;

                // --- Condition Block ---
                self.builder.position_at_end(cond_bb);
                let current_idx = self
                    .builder
                    .build_load(self.ptr_sized_int_type(), counter_alloca, "i")
                    .map_err(|e| e.to_string())?
                    .into_int_value();

                let has_next = self
                    .builder
                    .build_int_compare(IntPredicate::ULT, current_idx, len_val, "for_cmp")
                    .map_err(|e| e.to_string())?;

                self.builder
                    .build_conditional_branch(has_next, body_bb, merge_bb)
                    .map_err(|e| e.to_string())?;

                // --- Body Block ---
                self.builder.position_at_end(body_bb);

                if let (Some(name), Some(alloca)) = (binder, binder_alloca) {
                    let elem_llvm_ty = self.llvm_type(&element_ty)?;
                    let elem_ptr = unsafe {
                        self.builder
                            .build_gep(elem_llvm_ty, data_ptr, &[current_idx], "for_elem_ptr")
                            .map_err(|e| e.to_string())?
                    };
                    let loaded = self
                        .builder
                        .build_load(elem_llvm_ty, elem_ptr, "for_elem_val")
                        .map_err(|e| e.to_string())?;

                    self.builder
                        .build_store(alloca, loaded)
                        .map_err(|e| e.to_string())?;

                    self.local_scopes.push(HashMap::new());
                    self.local_scopes.last_mut().unwrap().insert(
                        name.clone(),
                        LocalVar {
                            ty: element_ty.clone(),
                            alloca,
                        },
                    );
                }

                let loop_defer_depth = self.defer_stack.len();
                self.loop_stack.push(LoopContext {
                    continue_bb: step_bb,
                    break_bb: merge_bb,
                    defer_depth: loop_defer_depth,
                });
                self.codegen_expression(body)?;
                self.loop_stack.pop();

                if binder.is_some() {
                    self.local_scopes.pop();
                }

                if let Some(bb) = self.builder.get_insert_block() {
                    if bb.get_terminator().is_none() {
                        self.builder
                            .build_unconditional_branch(step_bb)
                            .map_err(|e| e.to_string())?;
                    }
                }

                // --- Step Block ---
                self.builder.position_at_end(step_bb);
                let cur = self
                    .builder
                    .build_load(self.ptr_sized_int_type(), counter_alloca, "cur_i")
                    .map_err(|e| e.to_string())?
                    .into_int_value();
                let next = self
                    .builder
                    .build_int_add(
                        cur,
                        self.ptr_sized_int_type().const_int(1, false),
                        "next_i",
                    )
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_store(counter_alloca, next)
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_unconditional_branch(cond_bb)
                    .map_err(|e| e.to_string())?;

                self.builder.position_at_end(merge_bb);
                Ok(self.symbol_binding("none"))
            }
            Expression::RepeatWhile {
                condition,
                binder,
                body,
            } => {
                let current_block = self
                    .builder
                    .get_insert_block()
                    .ok_or_else(|| "cannot generate while outside basic block".to_string())?;
                let current_fn = current_block
                    .get_parent()
                    .ok_or_else(|| "current block has no parent function".to_string())?;

                let id = self.branch_counter;
                self.branch_counter += 1;

                let counter_alloca = if let Some(name) = binder {
                    let alloca = self.create_entry_block_alloca(
                        current_fn,
                        self.ptr_sized_int_type().into(),
                        name,
                    )?;
                    self.builder
                        .build_store(alloca, self.ptr_sized_int_type().const_int(0, false))
                        .map_err(|e| e.to_string())?;
                    Some((name.clone(), alloca))
                } else {
                    None
                };

                let cond_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("while.cond.{}", id));
                let body_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("while.body.{}", id));
                let step_bb = if counter_alloca.is_some() {
                    Some(
                        self.context
                            .append_basic_block(current_fn, &format!("while.step.{}", id)),
                    )
                } else {
                    None
                };
                let merge_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("while.merge.{}", id));

                self.builder
                    .build_unconditional_branch(cond_bb)
                    .map_err(|e| e.to_string())?;

                if let Some((ref name, alloca)) = counter_alloca {
                    self.local_scopes.push(HashMap::new());
                    self.local_scopes.last_mut().unwrap().insert(
                        name.clone(),
                        LocalVar {
                            ty: Type::USize,
                            alloca,
                        },
                    );
                }

                self.builder.position_at_end(cond_bb);
                let cond_binding = self.codegen_expression(condition)?;
                let cond_val = self.binding_to_bool_val(&cond_binding)?;
                self.builder
                    .build_conditional_branch(cond_val, body_bb, merge_bb)
                    .map_err(|e| e.to_string())?;

                let next_bb = step_bb.unwrap_or(cond_bb);
                self.builder.position_at_end(body_bb);
                let loop_defer_depth = self.defer_stack.len();
                self.loop_stack.push(LoopContext {
                    continue_bb: next_bb,
                    break_bb: merge_bb,
                    defer_depth: loop_defer_depth,
                });
                self.codegen_expression(body)?;
                self.loop_stack.pop();

                if counter_alloca.is_some() {
                    self.local_scopes.pop();
                }

                if let Some(bb) = self.builder.get_insert_block() {
                    if bb.get_terminator().is_none() {
                        self.builder
                            .build_unconditional_branch(next_bb)
                            .map_err(|e| e.to_string())?;
                    }
                }

                if let (Some(step_block), Some((_, alloca))) = (step_bb, counter_alloca) {
                    self.builder.position_at_end(step_block);
                    let cur = self
                        .builder
                        .build_load(self.ptr_sized_int_type(), alloca, "cur_i")
                        .map_err(|e| e.to_string())?
                        .into_int_value();
                    let next = self
                        .builder
                        .build_int_add(
                            cur,
                            self.ptr_sized_int_type().const_int(1, false),
                            "next_i",
                        )
                        .map_err(|e| e.to_string())?;
                    self.builder
                        .build_store(alloca, next)
                        .map_err(|e| e.to_string())?;
                    self.builder
                        .build_unconditional_branch(cond_bb)
                        .map_err(|e| e.to_string())?;
                }

                self.builder.position_at_end(merge_bb);
                Ok(self.symbol_binding("none"))
            }
            Expression::RepeatUntil {
                condition,
                binder,
                body,
            } => {
                let current_block = self
                    .builder
                    .get_insert_block()
                    .ok_or_else(|| "cannot generate until outside basic block".to_string())?;
                let current_fn = current_block
                    .get_parent()
                    .ok_or_else(|| "current block has no parent function".to_string())?;

                let id = self.branch_counter;
                self.branch_counter += 1;

                let counter_alloca = if let Some(name) = binder {
                    let alloca = self.create_entry_block_alloca(
                        current_fn,
                        self.ptr_sized_int_type().into(),
                        name,
                    )?;
                    self.builder
                        .build_store(alloca, self.ptr_sized_int_type().const_int(0, false))
                        .map_err(|e| e.to_string())?;
                    Some((name.clone(), alloca))
                } else {
                    None
                };

                let body_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("until.body.{}", id));
                let step_bb = if counter_alloca.is_some() {
                    Some(
                        self.context
                            .append_basic_block(current_fn, &format!("until.step.{}", id)),
                    )
                } else {
                    None
                };
                let cond_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("until.cond.{}", id));
                let merge_bb = self
                    .context
                    .append_basic_block(current_fn, &format!("until.merge.{}", id));

                self.builder
                    .build_unconditional_branch(body_bb)
                    .map_err(|e| e.to_string())?;

                if let Some((ref name, alloca)) = counter_alloca {
                    self.local_scopes.push(HashMap::new());
                    self.local_scopes.last_mut().unwrap().insert(
                        name.clone(),
                        LocalVar {
                            ty: Type::USize,
                            alloca,
                        },
                    );
                }

                let next_bb = step_bb.unwrap_or(cond_bb);
                self.builder.position_at_end(body_bb);
                let loop_defer_depth = self.defer_stack.len();
                self.loop_stack.push(LoopContext {
                    continue_bb: next_bb,
                    break_bb: merge_bb,
                    defer_depth: loop_defer_depth,
                });
                self.codegen_expression(body)?;
                self.loop_stack.pop();

                if let Some(bb) = self.builder.get_insert_block() {
                    if bb.get_terminator().is_none() {
                        self.builder
                            .build_unconditional_branch(next_bb)
                            .map_err(|e| e.to_string())?;
                    }
                }

                self.builder.position_at_end(cond_bb);
                let cond_binding = self.codegen_expression(condition)?;
                let cond_val = self.binding_to_bool_val(&cond_binding)?;
                self.builder
                    .build_conditional_branch(cond_val, merge_bb, body_bb)
                    .map_err(|e| e.to_string())?;

                if counter_alloca.is_some() {
                    self.local_scopes.pop();
                }

                if let (Some(step_block), Some((_, alloca))) = (step_bb, counter_alloca) {
                    self.builder.position_at_end(step_block);
                    let cur = self
                        .builder
                        .build_load(self.ptr_sized_int_type(), alloca, "cur_i")
                        .map_err(|e| e.to_string())?
                        .into_int_value();
                    let next = self
                        .builder
                        .build_int_add(
                            cur,
                            self.ptr_sized_int_type().const_int(1, false),
                            "next_i",
                        )
                        .map_err(|e| e.to_string())?;
                    self.builder
                        .build_store(alloca, next)
                        .map_err(|e| e.to_string())?;
                    self.builder
                        .build_unconditional_branch(cond_bb)
                        .map_err(|e| e.to_string())?;
                }

                self.builder.position_at_end(merge_bb);
                Ok(self.symbol_binding("none"))
            }
            Expression::If { arms } => self.codegen_if_expression(arms),
            Expression::Match {
                target,
                binding_name,
                arms,
            } => self.codegen_match_expression(target, binding_name, arms),
            Expression::Array(elements) => self.codegen_array_literal(elements),
            Expression::Binary {
                left,
                operator,
                right,
            } => {
                let left = self.codegen_expression(left)?;
                let right = self.codegen_expression(right)?;
                self.codegen_binary(&left, operator.clone(), &right)
            }
            Expression::Comparison {
                left,
                operator,
                right,
            } => {
                let left = self.codegen_expression(left)?;
                let right = self.codegen_expression(right)?;
                self.codegen_comparison(&left, operator.clone(), &right)
            }
            Expression::Cast { expression, ty } => {
                let value = self.codegen_expression(expression)?;
                self.codegen_cast(value, ty.clone())
            }
            Expression::Call { target, arguments } => self.codegen_call(target, arguments),
            Expression::Index { expression, index } => self.codegen_index(expression, index),
            Expression::Member { expression, field } => self.codegen_member(expression, field),
            Expression::AddressOf { expression, is_mut } => {
                if *is_mut {
                    if let Expression::Context = unspanned_expression(expression) {
                        self.ensure_context_is_local()?;
                    } else if let Expression::Member { expression: base, .. } = unspanned_expression(expression) {
                        if let Expression::Context = unspanned_expression(base) {
                            self.ensure_context_is_local()?;
                        }
                    }
                }
                let binding = self.codegen_address_of(expression)?;
                match binding {
                    Binding::Pointer {
                        ty: Type::Function { .. },
                        value,
                    } => Ok(Binding::Pointer {
                        ty: self.binding_type(&binding)?,
                        value,
                    }),
                    Binding::Pointer {
                        ty: Type::Pointer { element, .. },
                        value,
                    } => Ok(Binding::Pointer {
                        ty: Type::Pointer {
                            element,
                            is_mut: *is_mut,
                        },
                        value,
                    }),
                    other => Ok(other),
                }
            }
            Expression::Dereference(expression) => self.codegen_dereference(expression),
            Expression::BoxValue(inner) => self.codegen_box_value(inner),
            Expression::SizeOf(inner) => {
                let binding = self.codegen_expression(inner)?;
                let ty = self.binding_type(&binding)?;
                let size = self.llvm_type_size(&ty)?;
                Ok(Binding::Integer {
                    ty: Type::USize,
                    value: self.ptr_sized_int_type().const_int(size, false),
                })
            }
            Expression::AsTypeOf { expression, target } => {
                let binding = self.codegen_expression(expression)?;
                let target_binding = self.codegen_expression(target)?;
                let target_ty = self.binding_type(&target_binding)?;
                self.codegen_cast(binding, target_ty)
            }
            Expression::Slice(expr) => {
                let binding = self.codegen_expression(expr)?;
                self.slice_binding(binding)
            }
        }
    }

    pub(super) fn codegen_dereference(&mut self, expression: &Expression) -> Result<Binding<'ctx>, String> {
        let pointer_binding = self.codegen_expression(expression)?;
        let pointer_type = self.binding_type(&pointer_binding)?;
        if matches!(pointer_type, Type::Function { .. }) {
            return Ok(pointer_binding);
        }
        let Type::Pointer { element, .. } = pointer_type else {
            return Err(format!(
                "cannot dereference non-pointer type {}",
                pointer_type
            ));
        };
        if matches!(element.as_ref(), Type::Function { .. }) {
            return Ok(Binding::Pointer {
                ty: *element,
                value: match pointer_binding {
                    Binding::Pointer { value, .. } => value,
                    _ => return Err("expected pointer binding for dereference".to_string()),
                },
            });
        }
        if *element == Type::Opaque {
            return Err("cannot dereference untyped pointer 'opaque.&'".to_string());
        }
        let pointer_value = match pointer_binding {
            Binding::Pointer { value, .. } => value,
            _ => return Err("expected pointer binding for dereference".to_string()),
        };
        let element_llvm_type = self.llvm_type(&element)?;
        let loaded = self
            .builder
            .build_load(element_llvm_type, pointer_value, "deref_value")
            .map_err(|error| error.to_string())?;

        let resolved_elem = self.resolve_alias_root(&element)?;
        match resolved_elem {
            Type::Struct(_) => Ok(Binding::Struct {
                ty: *element,
                value: loaded.into_struct_value(),
                storage: Some(pointer_value),
            }),
            Type::Union(_) => Ok(Binding::Union {
                ty: *element,
                value: loaded.into_struct_value(),
                storage: Some(pointer_value),
            }),
            Type::Array { .. } => Ok(Binding::Array {
                ty: *element,
                value: loaded.into_array_value(),
                storage: Some(pointer_value),
            }),
            _ => self.binding_from_basic_value(&element, loaded),
        }
    }

    pub(super) fn codegen_struct_literal(
        &mut self,
        fields: &[StructFieldInit],
    ) -> Result<Binding<'ctx>, String> {
        let mut field_types = Vec::with_capacity(fields.len());
        let mut field_values = Vec::with_capacity(fields.len());

        for f in fields {
            let binding = self.codegen_expression(&f.value)?;
            let ty = self.binding_type(&binding)?;
            let val = self.binding_basic_value(&binding)?;

            field_types.push(StructFieldType {
                name: f.name.clone().unwrap_or_default(),
                ty,
            });
            field_values.push(val);
        }

        let struct_type = Type::Struct(field_types);
        let llvm_struct_type = self.llvm_type(&struct_type)?.into_struct_type();

        let struct_val = if self.builder.get_insert_block().is_none() {
            llvm_struct_type.const_named_struct(&field_values)
        } else {
            let mut struct_val = llvm_struct_type.get_undef();
            for (i, val) in field_values.into_iter().enumerate() {
                struct_val = self
                    .builder
                    .build_insert_value(struct_val, val, i as u32, &format!("struct_fld_{}", i))
                    .map_err(|e| e.to_string())?
                    .into_struct_value();
            }
            struct_val
        };

        Ok(Binding::Struct {
            ty: struct_type,
            value: struct_val,
            storage: None,
        })
    }

    pub(super) fn codegen_tuple_literal(
        &mut self,
        elements: &[Expression],
    ) -> Result<Binding<'ctx>, String> {
        let mut element_types = Vec::with_capacity(elements.len());
        let mut element_values = Vec::with_capacity(elements.len());

        for elem in elements {
            let binding = self.codegen_expression(elem)?;
            let ty = self.binding_type(&binding)?;
            let val = self.binding_basic_value(&binding)?;

            element_types.push(ty);
            element_values.push(val);
        }

        let tuple_type = Type::Tuple(element_types);
        let llvm_struct_type = self.llvm_type(&tuple_type)?.into_struct_type();

        let struct_val = if self.builder.get_insert_block().is_none() {
            llvm_struct_type.const_named_struct(&element_values)
        } else {
            let mut struct_val = llvm_struct_type.get_undef();
            for (i, val) in element_values.into_iter().enumerate() {
                struct_val = self
                    .builder
                    .build_insert_value(struct_val, val, i as u32, &format!("tuple_fld_{}", i))
                    .map_err(|e| e.to_string())?
                    .into_struct_value();
            }
            struct_val
        };

        Ok(Binding::Struct {
            ty: tuple_type,
            value: struct_val,
            storage: None,
        })
    }

    pub(super) fn binding_to_bool_val(
        &self,
        binding: &Binding<'ctx>,
    ) -> Result<inkwell::values::IntValue<'ctx>, String> {
        match binding {
            Binding::Union { value, .. } => {
                let tag = self
                    .builder
                    .build_extract_value(*value, 0, "cond_tag")
                    .map_err(|e| e.to_string())?
                    .into_int_value();
                self.builder
                    .build_int_compare(
                        IntPredicate::EQ,
                        tag,
                        self.context.i8_type().const_int(1, false),
                        "is_true",
                    )
                    .map_err(|e| e.to_string())
            }
            Binding::Symbol { name, .. } => {
                if name == "true" {
                    Ok(self.context.bool_type().const_int(1, false))
                } else {
                    Ok(self.context.bool_type().const_int(0, false))
                }
            }
            _ => Err("condition must evaluate to Bool (:true | :false)".to_string()),
        }
    }

    pub(super) fn codegen_if_expression(&mut self, arms: &[IfArm]) -> Result<Binding<'ctx>, String> {
        let current_block = self
            .builder
            .get_insert_block()
            .ok_or_else(|| "cannot generate if outside basic block".to_string())?;

        let current_fn = current_block
            .get_parent()
            .ok_or_else(|| "current block has no parent function".to_string())?;

        let id = self.branch_counter;
        self.branch_counter += 1;

        let merge_bb = self
            .context
            .append_basic_block(current_fn, &format!("if.merge.{}", id));

        let first_test_bb = self
            .context
            .append_basic_block(current_fn, &format!("if.arm.0.{}", id));

        self.builder
            .build_unconditional_branch(first_test_bb)
            .map_err(|e| e.to_string())?;

        let mut next_test_bb = first_test_bb;
        let mut incoming: Vec<(BasicValueEnum<'ctx>, inkwell::basic_block::BasicBlock<'ctx>)> =
            Vec::new();
        let mut result_type: Option<Type> = None;

        for (i, arm) in arms.iter().enumerate() {
            self.builder.position_at_end(next_test_bb);

            match &arm.condition {
                IfCondition::Expression(cond_expr) => {
                    let cond_binding = self.codegen_expression(cond_expr)?;
                    let cond_val = self.binding_to_bool_val(&cond_binding)?;

                    let then_bb = self
                        .context
                        .append_basic_block(current_fn, &format!("if.then.{}.{}", i, id));
                    let false_bb = self
                        .context
                        .append_basic_block(current_fn, &format!("if.arm.{}.{}", i + 1, id));

                    self.builder
                        .build_conditional_branch(cond_val, then_bb, false_bb)
                        .map_err(|e| e.to_string())?;

                    self.builder.position_at_end(then_bb);
                    let body_binding = self.codegen_expression(&arm.body)?;

                    let end_of_arm = self.builder.get_insert_block().unwrap();
                    if end_of_arm.get_terminator().is_none() {
                        if result_type.is_none() {
                            result_type = Some(self.binding_type(&body_binding)?);
                        }
                        if let Ok(val) = self.binding_basic_value(&body_binding) {
                            incoming.push((val, end_of_arm));
                        }
                        self.builder
                            .build_unconditional_branch(merge_bb)
                            .map_err(|e| e.to_string())?;
                    }

                    next_test_bb = false_bb;
                }
                IfCondition::Else => {
                    let body_binding = self.codegen_expression(&arm.body)?;

                    let end_of_arm = self.builder.get_insert_block().unwrap();
                    if end_of_arm.get_terminator().is_none() {
                        if result_type.is_none() {
                            result_type = Some(self.binding_type(&body_binding)?);
                        }
                        if let Ok(val) = self.binding_basic_value(&body_binding) {
                            incoming.push((val, end_of_arm));
                        }
                        self.builder
                            .build_unconditional_branch(merge_bb)
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
        }

        self.builder.position_at_end(merge_bb);

        let ty = result_type.unwrap_or_else(|| Type::Symbol("none".to_string()));
        if incoming.is_empty() {
            self.builder
                .build_unreachable()
                .map_err(|e| e.to_string())?;
            Ok(self.symbol_binding("none"))
        } else {
            let llvm_ty = self.llvm_type(&ty)?;
            let phi = self
                .builder
                .build_phi(llvm_ty, &format!("if.res.{}", id))
                .map_err(|e| e.to_string())?;

            for (val, bb) in &incoming {
                phi.add_incoming(&[(val, *bb)]);
            }

            self.binding_from_basic_value(&ty, phi.as_basic_value())
        }
    }

    pub(super) fn codegen_match_expression(
        &mut self,
        target: &Expression,
        binding_name: &str,
        arms: &[MatchArm],
    ) -> Result<Binding<'ctx>, String> {
        let current_block = self
            .builder
            .get_insert_block()
            .ok_or_else(|| "cannot generate match outside basic block".to_string())?;

        let current_fn = current_block
            .get_parent()
            .ok_or_else(|| "current block has no parent function".to_string())?;

        let target_binding = self.codegen_expression(target)?;
        let target_type = self.binding_type(&target_binding)?;
        let resolved_target_type = self.resolve_alias_root(&target_type)?;

        let target_variants = match resolved_target_type {
            Type::Union(vars) => vars.clone(),
            _ => return Err("match target must be a union type".to_string()),
        };

        let union_llvm_type = self.llvm_type(resolved_target_type)?.into_struct_type();

        let union_storage = match target_binding {
            Binding::Union {
                storage: Some(s), ..
            } => s,
            _ => {
                let val = self.binding_basic_value(&target_binding)?;
                let tmp = self
                    .builder
                    .build_alloca(union_llvm_type, "match_scrutinee")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_store(tmp, val)
                    .map_err(|e| e.to_string())?;
                tmp
            }
        };

        let tag_ptr = self
            .builder
            .build_struct_gep(union_llvm_type, union_storage, 0, "tag_ptr")
            .map_err(|e| e.to_string())?;

        let tag_val = self
            .builder
            .build_load(self.context.i8_type(), tag_ptr, "tag")
            .map_err(|e| e.to_string())?
            .into_int_value();

        let id = self.branch_counter;
        self.branch_counter += 1;

        let merge_bb = self
            .context
            .append_basic_block(current_fn, &format!("match.merge.{}", id));
        let default_bb = self
            .context
            .append_basic_block(current_fn, &format!("match.default.{}", id));

        let mut incoming: Vec<(BasicValueEnum<'ctx>, inkwell::basic_block::BasicBlock<'ctx>)> =
            Vec::new();
        let mut result_type: Option<Type> = None;

        let mut switch_cases: Vec<(IntValue<'ctx>, inkwell::basic_block::BasicBlock<'ctx>)> =
            Vec::new();
        let mut arm_bbs: Vec<inkwell::basic_block::BasicBlock<'ctx>> = Vec::new();

        for (arm_idx, arm) in arms.iter().enumerate() {
            let case_bb = self
                .context
                .append_basic_block(current_fn, &format!("match.arm.{}.{}", arm_idx, id));
            arm_bbs.push(case_bb);

            let variant_type = arm
                .variant_type
                .as_ref()
                .ok_or_else(|| "unresolved match arm type in codegen".to_string())?;

            let covered = match variant_type {
                Type::Union(inner) => inner.clone(),
                single => vec![single.clone()],
            };

            for v in &covered {
                let tag_idx = target_variants
                    .iter()
                    .position(|tv| {
                        Checker::types_compatible_with_aliases(v, tv, &self.type_aliases)
                            && Checker::types_compatible_with_aliases(tv, v, &self.type_aliases)
                    })
                    .ok_or_else(|| format!("variant {} not in union {}", v, target_type))?
                    as u8;

                switch_cases.push((
                    self.context.i8_type().const_int(tag_idx as u64, false),
                    case_bb,
                ));
            }
        }

        self.builder
            .build_switch(tag_val, default_bb, &switch_cases)
            .map_err(|e| e.to_string())?;

        for (arm, case_bb) in arms.iter().zip(arm_bbs.iter()) {
            self.builder.position_at_end(*case_bb);
            self.local_scopes.push(HashMap::new());

            let variant_type = arm.variant_type.as_ref().unwrap();
            let resolved_arm_variant_type = self.resolve_alias_root(variant_type)?.clone();
            let arm_llvm_ty = self.llvm_type(variant_type)?;
            let payload_ptr = self
                .builder
                .build_struct_gep(union_llvm_type, union_storage, 1, "payload_ptr")
                .map_err(|e| e.to_string())?;

            if let Type::Union(inner_vars) = &resolved_arm_variant_type {
                let sub_union_llvm_ty = arm_llvm_ty.into_struct_type();
                let sub_alloca = self
                    .builder
                    .build_alloca(sub_union_llvm_ty, binding_name)
                    .map_err(|e| e.to_string())?;

                self.builder
                    .build_store(sub_alloca, sub_union_llvm_ty.const_zero())
                    .map_err(|e| e.to_string())?;

                let mut mapping_cases = Vec::new();
                for (inner_idx, iv) in inner_vars.iter().enumerate() {
                    let target_idx = target_variants
                        .iter()
                        .position(|tv| {
                            Checker::types_compatible_with_aliases(iv, tv, &self.type_aliases)
                                && Checker::types_compatible_with_aliases(
                                    tv,
                                    iv,
                                    &self.type_aliases,
                                )
                        })
                        .ok_or_else(|| {
                            format!("sub-variant {} not in union {}", iv, target_type)
                        })? as u8;
                    mapping_cases.push((target_idx, inner_idx as u8));
                }

                let sub_tag_val = if mapping_cases.len() == 1 {
                    self.context
                        .i8_type()
                        .const_int(mapping_cases[0].1 as u64, false)
                } else {
                    let map_default_bb = self.context.append_basic_block(current_fn, "tag_map.def");
                    let map_merge_bb = self.context.append_basic_block(current_fn, "tag_map.merge");

                    let mut map_branches = Vec::new();
                    for (t_idx, _) in &mapping_cases {
                        let cbb = self.context.append_basic_block(current_fn, "tag_map.case");
                        map_branches
                            .push((self.context.i8_type().const_int(*t_idx as u64, false), cbb));
                    }

                    self.builder
                        .build_switch(tag_val, map_default_bb, &map_branches)
                        .map_err(|e| e.to_string())?;

                    let mut map_phi_incoming = Vec::new();
                    for ((_, in_idx), (_, cbb)) in mapping_cases.iter().zip(map_branches.iter()) {
                        self.builder.position_at_end(*cbb);
                        let val = self.context.i8_type().const_int(*in_idx as u64, false);
                        map_phi_incoming.push((BasicValueEnum::from(val), *cbb));
                        self.builder
                            .build_unconditional_branch(map_merge_bb)
                            .map_err(|e| e.to_string())?;
                    }

                    self.builder.position_at_end(map_default_bb);
                    self.builder
                        .build_unreachable()
                        .map_err(|e| e.to_string())?;

                    self.builder.position_at_end(map_merge_bb);
                    let phi = self
                        .builder
                        .build_phi(self.context.i8_type(), "translated_sub_tag")
                        .map_err(|e| e.to_string())?;
                    for (val, bb) in &map_phi_incoming {
                        phi.add_incoming(&[(val, *bb)]);
                    }
                    phi.as_basic_value().into_int_value()
                };

                let sub_tag_ptr = self
                    .builder
                    .build_struct_gep(sub_union_llvm_ty, sub_alloca, 0, "sub_tag_ptr")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_store(sub_tag_ptr, sub_tag_val)
                    .map_err(|e| e.to_string())?;

                let sub_payload_ptr = self
                    .builder
                    .build_struct_gep(sub_union_llvm_ty, sub_alloca, 1, "sub_payload_ptr")
                    .map_err(|e| e.to_string())?;

                let sub_payload_size = self.union_payload_size(inner_vars)?;
                if sub_payload_size > 0 {
                    let copy_size = self.ptr_sized_int_type().const_int(sub_payload_size, false);
                    self.builder
                        .build_memcpy(sub_payload_ptr, 1, payload_ptr, 1, copy_size)
                        .map_err(|e| e.to_string())?;
                }

                self.local_scopes.last_mut().unwrap().insert(
                    binding_name.to_string(),
                    LocalVar {
                        ty: variant_type.clone(),
                        alloca: sub_alloca,
                    },
                );
            } else {
                let loaded_variant = if self.llvm_type_size(variant_type)? == 0 {
                    self.zero_value(variant_type)?
                } else {
                    self.builder
                        .build_load(arm_llvm_ty, payload_ptr, binding_name)
                        .map_err(|e| e.to_string())?
                };

                let alloca = self
                    .builder
                    .build_alloca(arm_llvm_ty, binding_name)
                    .map_err(|e| e.to_string())?;

                self.builder
                    .build_store(alloca, loaded_variant)
                    .map_err(|e| e.to_string())?;

                self.local_scopes.last_mut().unwrap().insert(
                    binding_name.to_string(),
                    LocalVar {
                        ty: variant_type.clone(),
                        alloca,
                    },
                );
            }

            let arm_binding = self.codegen_expression(&arm.body)?;
            self.local_scopes.pop();

            let end_bb = self.builder.get_insert_block().unwrap();
            if end_bb.get_terminator().is_none() {
                if result_type.is_none() {
                    result_type = Some(self.binding_type(&arm_binding)?);
                }
                if let Ok(val) = self.binding_basic_value(&arm_binding) {
                    incoming.push((val, end_bb));
                }
                self.builder
                    .build_unconditional_branch(merge_bb)
                    .map_err(|e| e.to_string())?;
            }
        }

        self.builder.position_at_end(default_bb);
        self.builder
            .build_unreachable()
            .map_err(|e| e.to_string())?;

        self.builder.position_at_end(merge_bb);

        let ty = result_type.unwrap_or_else(|| Type::Symbol("none".to_string()));
        if incoming.is_empty() {
            self.builder
                .build_unreachable()
                .map_err(|e| e.to_string())?;
            Ok(self.symbol_binding("none"))
        } else {
            let llvm_ty = self.llvm_type(&ty)?;
            let phi = self
                .builder
                .build_phi(llvm_ty, &format!("match.res.{}", id))
                .map_err(|e| e.to_string())?;

            for (val, bb) in &incoming {
                phi.add_incoming(&[(val, *bb)]);
            }

            self.binding_from_basic_value(&ty, phi.as_basic_value())
        }
    }

    pub(super) fn codegen_member(
        &mut self,
        expression: &Expression,
        field: &str,
    ) -> Result<Binding<'ctx>, String> {
        let binding = self.codegen_expression(expression)?;

        match binding {
            Binding::Struct {
                ref ty,
                value,
                storage,
            } => {
                let resolved_ty = self.resolve_alias_root(ty)?;
                let (idx, field_type) = match resolved_ty {
                    Type::Struct(fields) => {
                        fields
                            .iter()
                            .enumerate()
                            .find(|(_, f)| f.name == field)
                            .map(|(i, f)| (i, f.ty.clone()))
                            .ok_or_else(|| format!("unknown struct field '{}'", field))?
                    }
                    Type::Tuple(elements) => {
                        let idx: usize = field.parse().map_err(|_| format!("unknown tuple field '{}'", field))?;
                        if idx >= elements.len() {
                            return Err(format!("tuple index {} out of bounds", idx));
                        }
                        (idx, elements[idx].clone())
                    }
                    _ => return Err("expected struct or tuple type".to_string()),
                };

                let resolved_field_type = self.resolve_alias_root(&field_type)?;
                if matches!(resolved_field_type, Type::Struct(_) | Type::Tuple(_)) {
                    if let Some(storage_ptr) = storage {
                        let llvm_struct_ty = self.llvm_type(resolved_ty)?.into_struct_type();
                        let field_gep = self
                            .builder
                            .build_struct_gep(llvm_struct_ty, storage_ptr, idx as u32, field)
                            .map_err(|e| e.to_string())?;

                        let loaded = self
                            .builder
                            .build_load(self.llvm_type(&field_type)?, field_gep, field)
                            .map_err(|e| e.to_string())?
                            .into_struct_value();

                        return Ok(Binding::Struct {
                            ty: field_type,
                            value: loaded,
                            storage: Some(field_gep),
                        });
                    }
                }

                if let Type::Array { .. } = resolved_field_type {
                    if let Some(storage_ptr) = storage {
                        let llvm_struct_ty = self.llvm_type(resolved_ty)?.into_struct_type();
                        let field_gep = self
                            .builder
                            .build_struct_gep(llvm_struct_ty, storage_ptr, idx as u32, field)
                            .map_err(|e| e.to_string())?;

                        let loaded = self
                            .builder
                            .build_load(self.llvm_type(&field_type)?, field_gep, field)
                            .map_err(|e| e.to_string())?
                            .into_array_value();

                        return Ok(Binding::Array {
                            ty: field_type,
                            value: loaded,
                            storage: Some(field_gep),
                        });
                    }
                }



                if let Some(storage_ptr) = storage {
                    let llvm_struct_ty = self.llvm_type(resolved_ty)?.into_struct_type();
                    let field_gep = self
                        .builder
                        .build_struct_gep(llvm_struct_ty, storage_ptr, idx as u32, field)
                        .map_err(|e| e.to_string())?;
                    let loaded = self
                        .builder
                        .build_load(self.llvm_type(&field_type)?, field_gep, field)
                        .map_err(|e| e.to_string())?;
                    self.binding_from_basic_value(&field_type, loaded)
                } else {
                    let extracted = self
                        .builder
                        .build_extract_value(value, idx as u32, field)
                        .map_err(|e| e.to_string())?;
                    self.binding_from_basic_value(&field_type, extracted)
                }
            }

            Binding::Array {
                ty: Type::Array { ref element, size },
                ..
            } => match field {
                "ptr" => {
                    let elem_clone = (*element).clone();
                    let storage = self.array_storage(binding, &elem_clone, size)?;
                    let zero = self.ptr_sized_int_type().const_zero();
                    let llvm_array_type = self
                        .llvm_type(&Type::Array {
                            element: elem_clone.clone(),
                            size,
                        })?
                        .into_array_type();

                    let pointer = unsafe {
                        self.builder
                            .build_gep(llvm_array_type, storage, &[zero, zero], "arrayptr")
                            .map_err(|e| e.to_string())?
                    };

                    Ok(Binding::Pointer {
                        ty: Type::Pointer {
                            element: elem_clone,
                            is_mut: false,
                        },
                        value: pointer,
                    })
                }
                "len" => Ok(Binding::Integer {
                    ty: Type::USize,
                    value: self.ptr_sized_int_type().const_int(size as u64, false),
                }),
                _ => Err(format!("unknown array member '.{}'", field)),
            },
            other => {
                let ty = self.binding_type(&other)?;
                Err(format!(
                    "member access '.{}' unsupported on type {}",
                    field, ty
                ))
            }
        }
    }

    pub(super) fn codegen_array_literal(&mut self, elements: &[Expression]) -> Result<Binding<'ctx>, String> {
        if elements.is_empty() {
            let llvm_elem_ty = self.context.i8_type();
            let llvm_arr_ty = llvm_elem_ty.array_type(0);
            let backing_alloca = self
                .builder
                .build_alloca(llvm_arr_ty, "arr_empty_backing")
                .map_err(|e| e.to_string())?;
            let loaded = self
                .builder
                .build_load(llvm_arr_ty, backing_alloca, "arr_empty_val")
                .map_err(|e| e.to_string())?
                .into_array_value();
            return Ok(Binding::Array {
                ty: Type::Array {
                    element: Box::new(Type::U8),
                    size: 0,
                },
                value: loaded,
                storage: Some(backing_alloca),
            });
        }

        let mut bindings = Vec::with_capacity(elements.len());
        for el in elements {
            bindings.push(self.codegen_expression(el)?);
        }

        let b0_ty = self.binding_type(&bindings[0])?;
        let element_type = self.resolve_alias_root(&b0_ty)?.clone();
        for b in &bindings[1..] {
            let b_ty = self.binding_type(b)?;
            let ty = self.resolve_alias_root(&b_ty)?;
            if ty != &element_type {
                return Err(format!(
                    "array literal elements have mismatched types: expected {}, found {}",
                    element_type, ty
                ));
            }
        }

        let llvm_elem_ty = self.llvm_type(&element_type)?;
        let count = elements.len() as u64;

        let llvm_arr_ty = llvm_elem_ty.array_type(count as u32);
        let backing_alloca = self
            .builder
            .build_alloca(llvm_arr_ty, "arr_literal_backing")
            .map_err(|e| e.to_string())?;

        let zero = self.ptr_sized_int_type().const_zero();

        for (i, b) in bindings.into_iter().enumerate() {
            let val = self.binding_basic_value(&b)?;
            let idx = self.ptr_sized_int_type().const_int(i as u64, false);

            let slot_ptr = unsafe {
                self.builder
                    .build_gep(
                        llvm_arr_ty,
                        backing_alloca,
                        &[zero, idx],
                        &format!("slot_{}", i),
                    )
                    .map_err(|e| e.to_string())?
            };
            self.builder
                .build_store(slot_ptr, val)
                .map_err(|e| e.to_string())?;
        }

        let loaded = self
            .builder
            .build_load(llvm_arr_ty, backing_alloca, "arr_literal_val")
            .map_err(|e| e.to_string())?
            .into_array_value();

        Ok(Binding::Array {
            ty: Type::Array {
                element: Box::new(element_type),
                size: count as usize,
            },
            value: loaded,
            storage: Some(backing_alloca),
        })
    }

    pub(super) fn codegen_binary(
        &mut self,
        left: &Binding<'ctx>,
        operator: BinaryOperator,
        right: &Binding<'ctx>,
    ) -> Result<Binding<'ctx>, String> {
        let left_type = self.binding_type(left)?;
        let right_type = self.binding_type(right)?;

        if left_type != right_type {
            return Err(format!(
                "binary operands have different types: {} and {}",
                left_type, right_type
            ));
        }

        let left_value = self.binding_int_value(left)?;
        let right_value = self.binding_int_value(right)?;

        let value = match operator {
            BinaryOperator::Add => self
                .builder
                .build_int_add(left_value, right_value, "addtmp")
                .map_err(|error| error.to_string())?,
            BinaryOperator::Subtract => self
                .builder
                .build_int_sub(left_value, right_value, "subtmp")
                .map_err(|error| error.to_string())?,
            BinaryOperator::Multiply => self
                .builder
                .build_int_mul(left_value, right_value, "multmp")
                .map_err(|error| error.to_string())?,
            BinaryOperator::Divide => {
                if self.is_signed(&left_type) {
                    self.builder
                        .build_int_signed_div(left_value, right_value, "divtmp")
                        .map_err(|error| error.to_string())?
                } else {
                    self.builder
                        .build_int_unsigned_div(left_value, right_value, "divtmp")
                        .map_err(|error| error.to_string())?
                }
            }
            BinaryOperator::Modulo => {
                if self.is_signed(&left_type) {
                    self.builder
                        .build_int_signed_rem(left_value, right_value, "modtmp")
                        .map_err(|error| error.to_string())?
                } else {
                    self.builder
                        .build_int_unsigned_rem(left_value, right_value, "modtmp")
                        .map_err(|error| error.to_string())?
                }
            }
        };

        Ok(Binding::Integer {
            ty: left_type,
            value,
        })
    }

    pub(super) fn codegen_comparison(
        &mut self,
        left: &Binding<'ctx>,
        operator: ComparisonOperator,
        right: &Binding<'ctx>,
    ) -> Result<Binding<'ctx>, String> {
        let left_type = self.binding_type(left)?;
        let right_type = self.binding_type(right)?;

        if left_type != right_type {
            return Err(format!(
                "comparison operands have different types: {} and {}",
                left_type, right_type
            ));
        }

        if let (Binding::Symbol { name: n1, .. }, Binding::Symbol { name: n2, .. }) = (left, right) {
            let is_equal = n1 == n2;
            let result = match operator {
                ComparisonOperator::Equal => is_equal,
                ComparisonOperator::NotEqual => !is_equal,
                _ => return Err("invalid comparison operator for symbols".to_string()),
            };
            let cond = self
                .context
                .bool_type()
                .const_int(if result { 1 } else { 0 }, false);
            return self.bool_binding(cond);
        }

        if let (Binding::Union { value: v1, .. }, Binding::Union { value: v2, .. }) = (left, right) {
            let tag1 = self
                .builder
                .build_extract_value(*v1, 0, "tag1")
                .map_err(|e| e.to_string())?
                .into_int_value();
            let tag2 = self
                .builder
                .build_extract_value(*v2, 0, "tag2")
                .map_err(|e| e.to_string())?
                .into_int_value();
            let predicate = match operator {
                ComparisonOperator::Equal => IntPredicate::EQ,
                ComparisonOperator::NotEqual => IntPredicate::NE,
                _ => return Err("invalid comparison operator for unions".to_string()),
            };
            let value = self
                .builder
                .build_int_compare(predicate, tag1, tag2, "cmptmp")
                .map_err(|e| e.to_string())?;
            return self.bool_binding(value);
        }

        let (left_value, right_value) = (
            self.binding_int_value(left)?,
            self.binding_int_value(right)?,
        );

        let predicate = match operator {
            ComparisonOperator::Equal => IntPredicate::EQ,
            ComparisonOperator::NotEqual => IntPredicate::NE,
            ComparisonOperator::Less => {
                if self.is_signed(&left_type) {
                    IntPredicate::SLT
                } else {
                    IntPredicate::ULT
                }
            }
            ComparisonOperator::LessEqual => {
                if self.is_signed(&left_type) {
                    IntPredicate::SLE
                } else {
                    IntPredicate::ULE
                }
            }
            ComparisonOperator::Greater => {
                if self.is_signed(&left_type) {
                    IntPredicate::SGT
                } else {
                    IntPredicate::UGT
                }
            }
            ComparisonOperator::GreaterEqual => {
                if self.is_signed(&left_type) {
                    IntPredicate::SGE
                } else {
                    IntPredicate::UGE
                }
            }
        };

        let value = self
            .builder
            .build_int_compare(predicate, left_value, right_value, "cmptmp")
            .map_err(|error| error.to_string())?;

        self.bool_binding(value)
    }

    pub(super) fn codegen_call(
        &mut self,
        target: &Expression,
        arguments: &[Expression],
    ) -> Result<Binding<'ctx>, String> {
        let (function_ptr, ret_ty, fn_type, expected_param_types, uses_ctx, uses_caller_location) = match target {
            Expression::Identifier(name) => {
                if let Some((func, sig_opt)) = self.resolve_function(name) {
                    let (return_type, fn_type, param_types, u_ctx, u_loc) = if let Some(sig) = sig_opt {
                        let fn_ty = self.signature_to_function_type(Some(&sig))?;
                        let pts = sig.parameters.iter().map(|p| p.ty.clone()).collect();
                        ((*sig.return_type).clone(), fn_ty, pts, sig.uses_ctx, sig.uses_caller_location)
                    } else {
                        let ret = match func.get_type().get_return_type() {
                            Some(_) => Type::S32,
                            None => Type::Never,
                        };
                        (ret, func.get_type(), Vec::new(), false, false)
                    };
                    Ok((
                        func.as_global_value().as_pointer_value(),
                        return_type,
                        fn_type,
                        param_types,
                        u_ctx,
                        u_loc,
                    ))
                } else if let Some(local) = self.lookup_local(name) {
                    let loaded = self
                        .builder
                        .build_load(self.llvm_type(&local.ty)?, local.alloca, "fn_ptr")
                        .map_err(|e| e.to_string())?
                        .into_pointer_value();

                    let (ret_ty, fn_type) = self.function_type_info(&local.ty)?;
                    let (pts, u_ctx) = match &local.ty {
                        Type::Function { parameters, uses_ctx, .. } => (parameters.clone(), *uses_ctx),
                        _ => (Vec::new(), false),
                    };
                    Ok((loaded, ret_ty, fn_type, pts, u_ctx, false))
                } else if let Some(global_var) = self.resolve_global(name).cloned() {
                    let loaded = self
                        .builder
                        .build_load(
                            self.llvm_type(&global_var.ty)?,
                            global_var.pointer,
                            "fn_ptr",
                        )
                        .map_err(|e| e.to_string())?
                        .into_pointer_value();

                    let (ret_ty, fn_type) = self.function_type_info(&global_var.ty)?;
                    let (pts, u_ctx) = match &global_var.ty {
                        Type::Function { parameters, uses_ctx, .. } => (parameters.clone(), *uses_ctx),
                        _ => (Vec::new(), false),
                    };
                    Ok((loaded, ret_ty, fn_type, pts, u_ctx, false))
                } else {
                    Err(format!("unknown function or callable variable '{}'", name))
                }
            }
            expr => {
                let target_binding = self.codegen_expression(expr)?;
                match target_binding {
                    Binding::Function { signature, value } => {
                        let fn_type = self.signature_to_function_type(Some(&signature))?;
                        let pts = signature.parameters.iter().map(|p| p.ty.clone()).collect();
                        Ok((
                            value.as_global_value().as_pointer_value(),
                            *signature.return_type,
                            fn_type,
                            pts,
                            signature.uses_ctx,
                            signature.uses_caller_location,
                        ))
                    }
                    Binding::Pointer { value, ty } => {
                        let (ret_ty, fn_type) = self.function_type_info(&ty)?;
                        let (pts, u_ctx) = match &ty {
                            Type::Function { parameters, uses_ctx, .. } => (parameters.clone(), *uses_ctx),
                            _ => (Vec::new(), false),
                        };
                        Ok((value, ret_ty, fn_type, pts, u_ctx, false))
                    }
                    _ => Err("called target is not callable".to_string()),
                }
            }
        }?;

        let mut argument_values = Vec::with_capacity(arguments.len() + 2);
        if uses_ctx {
            let ctx_ptr = self
                .current_context_ptr
                .ok_or_else(|| "missing @ctx when calling function requiring '@ctx'".to_string())?;
            argument_values.push(ctx_ptr.into());
        }
        if uses_caller_location {
            let (line, file) = if let Some(span) = &self.current_span {
                (span.line as u64, span.file.clone())
            } else {
                (0u64, String::new())
            };
            let loc_binding = self.codegen_expression(&Expression::Src { line, file })?;
            argument_values.push(self.binding_basic_value(&loc_binding)?.into());
        }
        for (i, argument) in arguments.iter().enumerate() {
            let binding = self.codegen_expression(argument)?;
            let coerced = if let Some(expected_ty) = expected_param_types.get(i) {
                self.coerce_to_type(binding, expected_ty)?
            } else {
                binding
            };
            argument_values.push(self.binding_basic_value(&coerced)?.into());
        }

        let call = self
            .builder
            .build_indirect_call(fn_type, function_ptr, &argument_values, "calltmp")
            .map_err(|error| error.to_string())?;

        if ret_ty == Type::Never {
            self.builder
                .build_unreachable()
                .map_err(|e| e.to_string())?;
            Ok(self.symbol_binding("none"))
        } else {
            let return_value = call
                .try_as_basic_value()
                .basic()
                .ok_or_else(|| "call did not return a value".to_string())?;

            self.binding_from_basic_value(&ret_ty, return_value)
        }
    }

    pub(super) fn function_type_info(&self, ty: &Type) -> Result<(Type, FunctionType<'ctx>), String> {
        match ty {
            Type::Function {
                parameters,
                return_type,
                is_variadic,
                uses_ctx,
                ..
            } => {
                let mut param_types = Vec::with_capacity(parameters.len() + if *uses_ctx { 1 } else { 0 });
                if *uses_ctx {
                    param_types.push(BasicMetadataTypeEnum::from(
                        self.context.ptr_type(inkwell::AddressSpace::default()),
                    ));
                }
                for p in parameters {
                    let llvm_ty = self.llvm_type(p)?;
                    param_types.push(BasicMetadataTypeEnum::from(llvm_ty));
                }

                let fn_type = if **return_type == Type::Never {
                    self.context.void_type().fn_type(&param_types, *is_variadic)
                } else {
                    self.llvm_type(return_type)?
                        .fn_type(&param_types, *is_variadic)
                };

                Ok((*(return_type.clone()), fn_type))
            }
            Type::Pointer { element, .. } => self.function_type_info(element),
            Type::Alias(_) => self.function_type_info(self.resolve_alias_root(ty)?),
            _ => Err(format!(
                "type {} is not a function or function pointer",
                ty
            )),
        }
    }

    pub(super) fn codegen_index(
        &mut self,
        expression: &Expression,
        index: &Expression,
    ) -> Result<Binding<'ctx>, String> {
        let binding = self.codegen_expression(expression)?;
        let index_binding = self.codegen_expression(index)?;
        let index_value = self.binding_int_value(&index_binding)?;
        let index_i64 = self
            .builder
            .build_int_z_extend_or_bit_cast(index_value, self.ptr_sized_int_type(), "idxptr")
            .map_err(|e| e.to_string())?;

        let ty = self.binding_type(&binding)?;
        if self.is_slice_type(&ty)? {
            let slice_struct = self.binding_basic_value(&binding)?.into_struct_value();
            let ptr_val = self
                .builder
                .build_extract_value(slice_struct, 0, "sliceptr")
                .map_err(|e| e.to_string())?
                .into_pointer_value();
            let info_ptr = self.builder
                .build_extract_value(slice_struct, 2, "sliceinfo")
                .map_err(|error| error.to_string())?
                .into_pointer_value();
            let info_type = self.type_aliases.get("TypeInfo")
                .ok_or_else(|| "TypeInfo type is missing from standard library".to_string())?.clone();
            let info_llvm_type = self.llvm_type(&info_type)?;
            let info = self.builder.build_load(info_llvm_type, info_ptr, "slice.typeinfo")
                .map_err(|error| error.to_string())?;
            let info_struct = info.into_struct_value();
            let info_fields = match self.resolve_alias_root(&info_type)? {
                Type::Struct(fields) => fields,
                _ => return Err("TypeInfo must resolve to a struct".to_string()),
            };
            let size_index = info_fields.iter().position(|field| field.name == "size")
                .ok_or_else(|| "TypeInfo has no size field".to_string())?;
            let element_size = self.builder.build_extract_value(info_struct, size_index as u32, "slice.element.size")
                .map_err(|error| error.to_string())?.into_int_value();
            let byte_offset = self.builder.build_int_mul(index_i64, element_size, "slice.byte.offset")
                .map_err(|error| error.to_string())?;
            let base_address = self.builder.build_ptr_to_int(ptr_val, self.ptr_sized_int_type(), "slice.base.address")
                .map_err(|error| error.to_string())?;
            let element_address = self.builder.build_int_add(base_address, byte_offset, "slice.element.address")
                .map_err(|error| error.to_string())?;
            let element_data = self.builder.build_int_to_ptr(element_address, self.context.ptr_type(AddressSpace::default()), "slice.element.data")
                .map_err(|error| error.to_string())?;
            let boxed_type = self.llvm_type(&Checker::generic_type())?.into_struct_type();
            let boxed_value = boxed_type.get_undef();
            let boxed_value = self.builder.build_insert_value(boxed_value, element_data, 0, "slice.element.box.data")
                .map_err(|error| error.to_string())?.into_struct_value();
            let boxed_value = self.builder.build_insert_value(boxed_value, info_ptr, 1, "slice.element.box.info")
                .map_err(|error| error.to_string())?.into_struct_value();
            return Ok(Binding::Struct {
                ty: Checker::generic_type(),
                value: boxed_value,
                storage: None,
            });
        }

        match ty {
            Type::Array { element, size } => {
                if size == 0 {
                    return Err("cannot index empty array".to_string());
                }

                let storage = self.array_storage(binding, &element, size)?;
                let llvm_array_type = self
                    .llvm_type(&Type::Array {
                        element: Box::new((*element).clone()),
                        size,
                    })?
                    .into_array_type();

                let pointer = unsafe {
                    self.builder
                        .build_gep(
                            llvm_array_type,
                            storage,
                            &[self.ptr_sized_int_type().const_zero(), index_i64],
                            "indexptr",
                        )
                        .map_err(|error| error.to_string())?
                };

                let loaded = self
                    .builder
                    .build_load(self.llvm_type(&element)?, pointer, "indextmp")
                    .map_err(|error| error.to_string())?;

                let resolved_elem = self.resolve_alias_root(&element)?;
                if let Type::Struct(_) = resolved_elem {
                    return Ok(Binding::Struct {
                        ty: (*element).clone(),
                        value: loaded.into_struct_value(),
                        storage: Some(pointer),
                    });
                }

                self.binding_from_basic_value(&element, loaded)
            }
            Type::Pointer { element, .. } => {
                let pointer = match binding {
                    Binding::Pointer { value, .. } => value,
                    _ => return Err("expected pointer binding".to_string()),
                };
                let element_llvm_type = self.llvm_type(&element)?;
                let element_pointer = unsafe {
                    self.builder
                        .build_gep(element_llvm_type, pointer, &[index_i64], "ptr_idx")
                        .map_err(|error| error.to_string())?
                };
                let loaded = self
                    .builder
                    .build_load(element_llvm_type, element_pointer, "ptr_val")
                    .map_err(|error| error.to_string())?;

                let resolved_elem = self.resolve_alias_root(&element)?;
                if let Type::Struct(_) = resolved_elem {
                    return Ok(Binding::Struct {
                        ty: (*element).clone(),
                        value: loaded.into_struct_value(),
                        storage: Some(element_pointer),
                    });
                }

                self.binding_from_basic_value(&element, loaded)
            }
            other => Err(format!("cannot index value of type {}", other)),
        }
    }

    pub(super) fn codegen_address_of(&mut self, expression: &Expression) -> Result<Binding<'ctx>, String> {
        match unspanned_expression(expression) {
            Expression::Context => {
                let ptr = self
                    .current_context_ptr
                    .ok_or_else(|| "missing @ctx".to_string())?;
                Ok(Binding::Pointer {
                    ty: Type::Pointer {
                        element: Box::new(Checker::context_type()),
                        is_mut: true,
                    },
                    value: ptr,
                })
            }
            Expression::Dereference(pointer_expression) => {
                let pointer = self.codegen_expression(pointer_expression)?;
                if matches!(self.binding_type(&pointer)?, Type::Pointer { .. }) {
                    Ok(pointer)
                } else {
                    Err("address-of dereference requires a pointer".to_string())
                }
            }
            Expression::Identifier(name) => {
                if let Some(local) = self.lookup_local(name) {
                    return Ok(Binding::Pointer {
                        ty: Type::Pointer {
                            element: Box::new(local.ty),
                            is_mut: false,
                        },
                        value: local.alloca,
                    });
                }

                if let Some(global_var) = self.resolve_global(name).cloned() {
                    return Ok(Binding::Pointer {
                        ty: Type::Pointer {
                            element: Box::new(global_var.ty.clone()),
                            is_mut: false,
                        },
                        value: global_var.pointer,
                    });
                }

                if let Some((func, sig)) = self.resolve_function(name) {
                    let fn_ty = if let Some(sig) = &sig {
                        Type::Function {
                            parameters: sig.parameters.iter().map(|p| p.ty.clone()).collect(),
                            return_type: sig.return_type.clone(),
                            is_variadic: sig.is_variadic,
                            uses_ctx: sig.uses_ctx,
                        }
                    } else {
                        Type::Function {
                            parameters: Vec::new(),
                            return_type: Box::new(Type::Never),
                            is_variadic: false,
                            uses_ctx: false,
                        }
                    };
                    return Ok(Binding::Pointer {
                        ty: fn_ty,
                        value: func.as_global_value().as_pointer_value(),
                    });
                }

                Err(format!("unknown variable or function '{}'", name))
            }
            Expression::Index { expression, index } => {
                let binding = self.codegen_expression(expression)?;
                let index_binding = self.codegen_expression(index)?;
                let index_value = self.binding_int_value(&index_binding)?;
                let index_i64 = self
                    .builder
                    .build_int_z_extend_or_bit_cast(
                        index_value,
                        self.ptr_sized_int_type(),
                        "idxptr",
                    )
                    .map_err(|e| e.to_string())?;

                let ty = self.binding_type(&binding)?;
                if self.is_slice_type(&ty)? {
                    let element = self.slice_element_type(&ty)?;
                    let slice_struct = self.binding_basic_value(&binding)?.into_struct_value();
                    let ptr_val = self
                        .builder
                        .build_extract_value(slice_struct, 0, "sliceptr")
                        .map_err(|e| e.to_string())?
                        .into_pointer_value();

                    let elem_llvm_type = self.llvm_type(&element)?;

                    let pointer = unsafe {
                        self.builder
                            .build_gep(elem_llvm_type, ptr_val, &[index_i64], "sliceaddr")
                            .map_err(|e| e.to_string())?
                    };

                    return Ok(Binding::Pointer {
                        ty: Type::Pointer {
                            element: Box::new(element),
                            is_mut: false,
                        },
                        value: pointer,
                    });
                }

                match ty {
                    Type::Array { element, size } => {
                        if size == 0 {
                            return Err("cannot index empty array".to_string());
                        }

                        let storage = self.array_storage(binding, &element, size)?;
                        let llvm_array_type = self
                            .llvm_type(&Type::Array {
                                element: Box::new((*element).clone()),
                                size,
                            })?
                            .into_array_type();

                        let pointer = unsafe {
                            self.builder
                                .build_gep(
                                    llvm_array_type,
                                    storage,
                                    &[self.ptr_sized_int_type().const_zero(), index_i64],
                                    "addressptr",
                                )
                                .map_err(|error| error.to_string())?
                        };

                        Ok(Binding::Pointer {
                            ty: Type::Pointer {
                                element,
                                is_mut: false,
                            },
                            value: pointer,
                        })
                    }
                    Type::Pointer { element, is_mut } => {
                        let pointer = match binding {
                            Binding::Pointer { value, .. } => value,
                            _ => return Err("expected pointer binding".to_string()),
                        };
                        let element_llvm_type = self.llvm_type(&element)?;
                        let element_pointer = unsafe {
                            self.builder
                                .build_gep(
                                    element_llvm_type,
                                    pointer,
                                    &[index_i64],
                                    "ptr_index_addr",
                                )
                                .map_err(|error| error.to_string())?
                        };
                        Ok(Binding::Pointer {
                            ty: Type::Pointer { element, is_mut },
                            value: element_pointer,
                        })
                    }
                    other => Err(format!("cannot take address of value of type {}", other)),
                }
            }
            Expression::Member { expression, field } => {
                let binding = self.codegen_expression(expression)?;
                match binding {
                    Binding::Struct { ref ty, storage, .. } => {
                        let resolved_ty = self.resolve_alias_root(ty)?;
                        let fields = match resolved_ty {
                            Type::Struct(flds) => flds,
                            _ => return Err("expected struct type".to_string()),
                        };
                        let (idx, field_type) = fields
                            .iter()
                            .enumerate()
                            .find(|(_, f)| f.name == *field)
                            .map(|(i, f)| (i, f.ty.clone()))
                            .ok_or_else(|| format!("unknown struct field '{}'", field))?;
                        if let Some(storage_ptr) = storage {
                            let llvm_struct_ty = self.llvm_type(resolved_ty)?.into_struct_type();
                            let field_gep = self
                                .builder
                                .build_struct_gep(llvm_struct_ty, storage_ptr, idx as u32, field)
                                .map_err(|e| e.to_string())?;
                            Ok(Binding::Pointer {
                                ty: Type::Pointer {
                                    element: Box::new(field_type),
                                    is_mut: false,
                                },
                                value: field_gep,
                            })
                        } else {
                            Err("cannot take address of field of a temporary struct without storage".to_string())
                        }
                    }

                    _ => Err("cannot take address of member of non-struct".to_string()),
                }
            }
            _ => Err("address-of requires an lvalue (variable, struct member, array index, or dereference)".to_string()),
        }
    }

    pub(super) fn array_storage(
        &mut self,
        binding: Binding<'ctx>,
        element_type: &Type,
        size: usize,
    ) -> Result<PointerValue<'ctx>, String> {
        match binding {
            Binding::Array {
                storage: Some(storage),
                ..
            } => Ok(storage),
            Binding::Array {
                value,
                storage: None,
                ..
            } => {
                let llvm_array_type = self
                    .llvm_type(&Type::Array {
                        element: Box::new(element_type.clone()),
                        size,
                    })?
                    .into_array_type();

                let temporary = self
                    .builder
                    .build_alloca(llvm_array_type, "arraytmp")
                    .map_err(|error| error.to_string())?;

                self.builder
                    .build_store(temporary, value)
                    .map_err(|error| error.to_string())?;

                Ok(temporary)
            }
            _ => Err("array does not have addressable storage".to_string()),
        }
    }

    pub(super) fn slice_type(&self) -> StructType<'ctx> {
        let ptr_type = self.context.ptr_type(AddressSpace::default());
        let len_type = self.ptr_sized_int_type();
        self.context.struct_type(&[ptr_type.into(), len_type.into(), ptr_type.into()], false)
    }

    pub(super) fn codegen_string_literal(&mut self, value: &[u8]) -> Result<Binding<'ctx>, String> {
        let element_type = self.context.i8_type();
        let array_type = element_type.array_type(value.len() as u32);

        let name = format!(".str.{}", self.string_counter);
        self.string_counter += 1;

        let global = self
            .module
            .add_global(array_type, Some(AddressSpace::default()), &name);

        let bytes: Vec<_> = value
            .iter()
            .map(|byte| element_type.const_int(*byte as u64, false))
            .collect();

        let initializer = element_type.const_array(&bytes);
        global.set_initializer(&initializer);
        global.set_constant(true);

        let string_type = self.llvm_type(&Checker::string_type())?.into_struct_type();
        let ptr = global.as_pointer_value();
        let len = self
            .ptr_sized_int_type()
            .const_int(value.len() as u64, false);

        let slice_val = string_type.const_named_struct(&[ptr.into(), len.into()]);

        Ok(Binding::Struct {
            ty: Checker::string_type(),
            value: slice_val,
            storage: None,
        })
    }

}
