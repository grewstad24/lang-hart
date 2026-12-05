use std::collections::HashSet;
use inkwell::types::{BasicType, BasicTypeEnum};
use inkwell::values::{BasicValueEnum, IntValue};
use inkwell::{AddressSpace, IntPredicate};
use crate::sema::Checker;
use crate::syntax::Type;
use super::{Binding, Codegen};

impl<'ctx> Codegen<'ctx> {
    pub(super) fn coerce_to_type(
        &mut self,
        binding: Binding<'ctx>,
        target_type: &Type,
    ) -> Result<Binding<'ctx>, String> {
        let source_type = self.binding_type(&binding)?;
        if source_type == *target_type {
            return Ok(binding);
        }

        if let Type::Union(target_vars) = target_type {
            if let Type::Union(source_vars) = &source_type {
                if source_vars.iter().all(|sv| target_vars.contains(sv)) {
                    return self.codegen_cast(binding, target_type.clone());
                }
            } else if target_vars.contains(&source_type) {
                return self.codegen_cast(binding, target_type.clone());
            }
        }

        Ok(binding)
    }

    pub(super) fn codegen_cast(
        &mut self,
        binding: Binding<'ctx>,
        target_type: Type,
    ) -> Result<Binding<'ctx>, String> {
        self.codegen_cast_inner(binding, target_type, &mut HashSet::new())
    }

    pub(super) fn codegen_cast_inner(
        &mut self,
        binding: Binding<'ctx>,
        target_type: Type,
        visited: &mut HashSet<(String, String)>,
    ) -> Result<Binding<'ctx>, String> {
        let source_type = self.binding_type(&binding)?;

        if source_type == target_type {
            return Ok(binding);
        }

        let resolved_source = self.resolve_alias_root(&source_type)?.clone();
        let resolved_target = self.resolve_alias_root(&target_type)?.clone();

        if resolved_source == resolved_target {
            let val = self.binding_basic_value(&binding)?;
            return self.binding_from_basic_value(&target_type, val);
        }

        let pair = (
            Checker::canonical_type_key(&resolved_source),
            Checker::canonical_type_key(&resolved_target),
        );
        if visited.contains(&pair) {
            if self.is_slice_type(&resolved_target)? {
                let storage = match binding {
                    Binding::Struct { storage, .. } => storage,
                    _ => None,
                };
                let val = self.binding_basic_value(&binding)?;
                return Ok(Binding::Struct {
                    ty: target_type,
                    value: val.into_struct_value(),
                    storage,
                });
            }
            if matches!(resolved_target, Type::Pointer { .. }) {
                let val = self.binding_basic_value(&binding)?;
                return Ok(Binding::Pointer {
                    ty: target_type,
                    value: val.into_pointer_value(),
                });
            }
        }

        visited.insert(pair.clone());
        let result = self.do_codegen_cast(
            binding,
            target_type,
            source_type,
            resolved_source,
            resolved_target,
            visited,
        );
        visited.remove(&pair);
        result
    }

    pub(super) fn do_codegen_cast(
        &mut self,
        binding: Binding<'ctx>,
        target_type: Type,
        source_type: Type,
        resolved_source: Type,
        resolved_target: Type,
        visited: &mut HashSet<(String, String)>,
    ) -> Result<Binding<'ctx>, String> {
        if !Checker::is_supported_cast_with_self(
            &source_type,
            &target_type,
            &self.type_aliases,
            self.cast_self_source.as_ref(),
            self.cast_self_target.as_ref(),
        ) {
            return Err(format!(
                "unsupported cast from {} to {}",
                source_type, target_type
            ));
        }



        if (matches!(resolved_source, Type::Array { .. }) || matches!(resolved_source, Type::Tuple(_)))
            && self.is_slice_type(&resolved_target)?
        {
            let slice_binding = self.slice_binding(binding)?;
            return self.codegen_cast_inner(slice_binding, target_type, visited);
        }

        if matches!(resolved_source, Type::Symbol(_)) && self.is_string_type(&resolved_target)? {
            let sym_name = match &binding {
                Binding::Symbol { name, .. } => name.clone(),
                _ => return Err("expected symbol binding for symbol to string cast".to_string()),
            };
            let str_binding = self.codegen_string_literal(sym_name.as_bytes())?;
            return self.codegen_cast_inner(str_binding, target_type, visited);
        }

        if let Type::Struct(fields) = &resolved_source {
            if self.is_record_type(&resolved_target)? {
                let record_binding = self.record_from_struct_binding(fields, binding, &resolved_target)?;
                return self.codegen_cast_inner(record_binding, target_type, visited);
            }
        }

        if self.is_slice_type(&resolved_source)? && self.is_slice_type(&resolved_target)? {
            let source_element = self.slice_element_type(&resolved_source)?;
            let target_element = self.slice_element_type(&resolved_target)?;
            let storage = match binding {
                Binding::Struct { storage, .. } => storage,
                _ => None,
            };
            let source_value = self.binding_basic_value(&binding)?.into_struct_value();
            if source_element == Type::Opaque
                || target_element == Type::Opaque
                || Checker::types_equivalent_with_self(
                    &source_element,
                    &target_element,
                    &self.type_aliases,
                    self.cast_self_source.as_ref(),
                    self.cast_self_target.as_ref(),
                )
            {
                return Ok(Binding::Struct {
                    ty: target_type,
                    value: source_value,
                    storage,
                });
            }
            let source_ptr = self
                .builder
                .build_extract_value(source_value, 0, "cast_slice_ptr")
                .map_err(|error| error.to_string())?
                .into_pointer_value();
            let length = self
                .builder
                .build_extract_value(source_value, 1, "cast_slice_len")
                .map_err(|error| error.to_string())?
                .into_int_value();
            let target_element_type = self.llvm_type(&target_element)?;
            let target_ptr = self
                .builder
                .build_array_alloca(target_element_type, length, "cast_slice_data")
                .map_err(|error| error.to_string())?;

            let current_block = self
                .builder
                .get_insert_block()
                .ok_or_else(|| "cannot cast slice outside basic block".to_string())?;
            let function = current_block
                .get_parent()
                .ok_or_else(|| "slice cast has no parent function".to_string())?;
            let condition_block = self.context.append_basic_block(function, "slice.cast.cond");
            let body_block = self.context.append_basic_block(function, "slice.cast.body");
            let end_block = self.context.append_basic_block(function, "slice.cast.end");
            self.builder
                .build_unconditional_branch(condition_block)
                .map_err(|error| error.to_string())?;

            self.builder.position_at_end(condition_block);
            let index = self
                .builder
                .build_phi(self.ptr_sized_int_type(), "slice.cast.index")
                .map_err(|error| error.to_string())?;
            index.add_incoming(&[(&self.ptr_sized_int_type().const_zero(), current_block)]);
            let index_value = index.as_basic_value().into_int_value();
            let has_next = self
                .builder
                .build_int_compare(IntPredicate::ULT, index_value, length, "slice.cast.more")
                .map_err(|error| error.to_string())?;
            self.builder
                .build_conditional_branch(has_next, body_block, end_block)
                .map_err(|error| error.to_string())?;

            self.builder.position_at_end(body_block);
            let source_element_type = self.llvm_type(&source_element)?;
            let source_element_ptr = unsafe {
                self.builder
                    .build_gep(
                        source_element_type,
                        source_ptr,
                        &[index_value],
                        "slice.cast.src",
                    )
                    .map_err(|error| error.to_string())?
            };
            let source_element_value = self
                .builder
                .build_load(source_element_type, source_element_ptr, "slice.cast.value")
                .map_err(|error| error.to_string())?;
            let source_element_binding =
                self.binding_from_basic_value(&source_element, source_element_value)?;
            let converted = self.codegen_cast_inner(
                source_element_binding,
                target_element,
                visited,
            )?;
            let target_element_ptr = unsafe {
                self.builder
                    .build_gep(
                        target_element_type,
                        target_ptr,
                        &[index_value],
                        "slice.cast.dst",
                    )
                    .map_err(|error| error.to_string())?
            };
            self.builder
                .build_store(target_element_ptr, self.binding_basic_value(&converted)?)
                .map_err(|error| error.to_string())?;
            let body_end = self.builder.get_insert_block().unwrap();
            let next_index = self
                .builder
                .build_int_add(
                    index_value,
                    self.ptr_sized_int_type().const_int(1, false),
                    "slice.cast.next",
                )
                .map_err(|error| error.to_string())?;
            self.builder
                .build_unconditional_branch(condition_block)
                .map_err(|error| error.to_string())?;
            index.add_incoming(&[(&next_index, body_end)]);

            self.builder.position_at_end(end_block);
            let target_slice_type = self.llvm_type(&target_type)?.into_struct_type();
            let slice_value = target_slice_type.get_undef();
            let slice_value = self
                .builder
                .build_insert_value(slice_value, target_ptr, 0, "cast_slice_ptr")
                .map_err(|error| error.to_string())?
                .into_struct_value();
            let slice_value = self
                .builder
                .build_insert_value(slice_value, length, 1, "cast_slice_len")
                .map_err(|error| error.to_string())?
                .into_struct_value();

            return Ok(Binding::Struct {
                ty: target_type,
                value: slice_value,
                storage,
            });
        }

        if let (Type::Struct(source_fields), Type::Struct(target_fields)) =
            (&resolved_source, &resolved_target)
        {
            let source_value = self.binding_basic_value(&binding)?.into_struct_value();
            let target_llvm_type = self.llvm_type(&target_type)?.into_struct_type();
            let mut target_value = target_llvm_type.get_undef();

            for (index, (source_field, target_field)) in
                source_fields.iter().zip(target_fields).enumerate()
            {
                let field_value = self
                    .builder
                    .build_extract_value(source_value, index as u32, &source_field.name)
                    .map_err(|error| error.to_string())?;
                let field_binding = self.binding_from_basic_value(&source_field.ty, field_value)?;
                let converted =
                    self.codegen_cast_inner(field_binding, target_field.ty.clone(), visited)?;
                target_value = self
                    .builder
                    .build_insert_value(
                        target_value,
                        self.binding_basic_value(&converted)?,
                        index as u32,
                        &target_field.name,
                    )
                    .map_err(|error| error.to_string())?
                    .into_struct_value();
            }

            return Ok(Binding::Struct {
                ty: target_type,
                value: target_value,
                storage: None,
            });
        }

        if let (Type::Tuple(source_elements), Type::Tuple(target_elements)) =
            (&resolved_source, &resolved_target)
        {
            let source_value = self.binding_basic_value(&binding)?.into_struct_value();
            let target_llvm_type = self.llvm_type(&target_type)?.into_struct_type();
            let mut target_value = target_llvm_type.get_undef();

            for (index, (source_elem, target_elem)) in
                source_elements.iter().zip(target_elements).enumerate()
            {
                let elem_value = self
                    .builder
                    .build_extract_value(source_value, index as u32, &format!("cast_tuple_elem_{}", index))
                    .map_err(|error| error.to_string())?;
                let elem_binding = self.binding_from_basic_value(source_elem, elem_value)?;
                let converted =
                    self.codegen_cast_inner(elem_binding, target_elem.clone(), visited)?;
                target_value = self
                    .builder
                    .build_insert_value(
                        target_value,
                        self.binding_basic_value(&converted)?,
                        index as u32,
                        &format!("cast_tuple_elem_{}", index),
                    )
                    .map_err(|error| error.to_string())?
                    .into_struct_value();
            }

            return Ok(Binding::Struct {
                ty: target_type,
                value: target_value,
                storage: None,
            });
        }

        if let (
            Type::Array {
                element: source_element,
                size,
            },
            Type::Array {
                element: target_element,
                ..
            },
        ) = (&resolved_source, &resolved_target)
        {
            let source_value = self.binding_basic_value(&binding)?.into_array_value();
            let target_llvm_type = self.llvm_type(&target_type)?.into_array_type();
            let mut target_value = target_llvm_type.get_undef();

            for index in 0..*size {
                let element_value = self
                    .builder
                    .build_extract_value(source_value, index as u32, "cast_array_element")
                    .map_err(|error| error.to_string())?;
                let element_binding =
                    self.binding_from_basic_value(source_element, element_value)?;
                let converted =
                    self.codegen_cast_inner(element_binding, (**target_element).clone(), visited)?;
                target_value = self
                    .builder
                    .build_insert_value(
                        target_value,
                        self.binding_basic_value(&converted)?,
                        index as u32,
                        "cast_array_element",
                    )
                    .map_err(|error| error.to_string())?
                    .into_array_value();
            }

            return Ok(Binding::Array {
                ty: target_type,
                value: target_value,
                storage: None,
            });
        }



        if matches!(
            (&resolved_source, &resolved_target),
            (
                Type::Pointer { .. } | Type::Function { .. },
                Type::Pointer { .. } | Type::Function { .. }
            )
        ) {
            let ptr_val = match binding {
                Binding::Pointer { value, .. } => value,
                Binding::Function { value, .. } => value.as_global_value().as_pointer_value(),
                _ => return Err("expected pointer or function binding".to_string()),
            };
            return Ok(Binding::Pointer {
                ty: target_type,
                value: ptr_val,
            });
        }

        if let Type::Union(target_vars) = &resolved_target {
            let union_llvm_ty = self.llvm_type(&target_type)?.into_struct_type();
            let alloca = self
                .builder
                .build_alloca(union_llvm_ty, "union_box")
                .map_err(|e| e.to_string())?;

            self.builder
                .build_store(alloca, union_llvm_ty.const_zero())
                .map_err(|e| e.to_string())?;

            let tag_ptr = self
                .builder
                .build_struct_gep(union_llvm_ty, alloca, 0, "tag_ptr")
                .map_err(|e| e.to_string())?;

            let payload_ptr = self
                .builder
                .build_struct_gep(union_llvm_ty, alloca, 1, "payload_ptr")
                .map_err(|e| e.to_string())?;

            if let Type::Union(source_vars) = &resolved_source {
                let sub_union_llvm_ty = self.llvm_type(&source_type)?.into_struct_type();
                let sub_storage = if let Binding::Union {
                    storage: Some(storage),
                    ..
                } = &binding
                {
                    *storage
                } else {
                    let val = self.binding_basic_value(&binding)?;
                    let tmp = self
                        .builder
                        .build_alloca(sub_union_llvm_ty, "sub_tmp")
                        .map_err(|e| e.to_string())?;
                    self.builder
                        .build_store(tmp, val)
                        .map_err(|e| e.to_string())?;
                    tmp
                };

                let src_tag_ptr = self
                    .builder
                    .build_struct_gep(sub_union_llvm_ty, sub_storage, 0, "src_tag_ptr")
                    .map_err(|e| e.to_string())?;
                let src_tag_val = self
                    .builder
                    .build_load(self.context.i8_type(), src_tag_ptr, "src_tag")
                    .map_err(|e| e.to_string())?
                    .into_int_value();

                let current_bb = self.builder.get_insert_block().unwrap();
                let current_fn = current_bb.get_parent().unwrap();
                let src_payload_ptr = self
                    .builder
                    .build_struct_gep(sub_union_llvm_ty, sub_storage, 1, "src_payload_ptr")
                    .map_err(|e| e.to_string())?;
                let invalid_tag = self
                    .context
                    .append_basic_block(current_fn, "union.cast.invalid");
                let merge_block = self
                    .context
                    .append_basic_block(current_fn, "union.cast.merge");
                let mut cases = Vec::with_capacity(source_vars.len());
                for source_index in 0..source_vars.len() {
                    let case_block = self
                        .context
                        .append_basic_block(current_fn, "union.cast.case");
                    cases.push((
                        self.context.i8_type().const_int(source_index as u64, false),
                        case_block,
                    ));
                }
                self.builder
                    .build_switch(src_tag_val, invalid_tag, &cases)
                    .map_err(|e| e.to_string())?;

                for (source_index, source_variant) in source_vars.iter().enumerate() {
                    let case_block = cases[source_index].1;
                    self.builder.position_at_end(case_block);
                    let target_index = Checker::castable_union_variant_with_self(
                        source_variant,
                        target_vars,
                        &self.type_aliases,
                        self.cast_self_source.as_ref(),
                        self.cast_self_target.as_ref(),
                    )
                    .ok_or_else(|| {
                        format!(
                            "cannot uniquely promote union variant {} into {}",
                            source_variant, target_type
                        )
                    })?;
                    let source_variant_type = self.llvm_type(source_variant)?;
                    let source_payload = self
                        .builder
                        .build_load(source_variant_type, src_payload_ptr, "source_variant")
                        .map_err(|e| e.to_string())?;
                    let source_binding =
                        self.binding_from_basic_value(source_variant, source_payload)?;
                    let prev_ss = self.cast_self_source.clone();
                    let prev_st = self.cast_self_target.clone();
                    if self.cast_self_source.is_none() {
                        self.cast_self_source = Some(source_type.clone());
                    }
                    if self.cast_self_target.is_none() {
                        self.cast_self_target = Some(target_type.clone());
                    }
                    let converted = self.codegen_cast_inner(
                        source_binding,
                        target_vars[target_index].clone(),
                        visited,
                    );
                    self.cast_self_source = prev_ss;
                    self.cast_self_target = prev_st;
                    let converted = converted?;
                    let target_tag = self.context.i8_type().const_int(target_index as u64, false);
                    self.builder
                        .build_store(tag_ptr, target_tag)
                        .map_err(|e| e.to_string())?;
                    if self.llvm_type_size(&target_vars[target_index])? > 0 {
                        self.builder.build_store(payload_ptr, self.binding_basic_value(&converted)?).map_err(|e| e.to_string())?;
                    }
                    self.builder
                        .build_unconditional_branch(merge_block)
                        .map_err(|e| e.to_string())?;
                }

                self.builder.position_at_end(invalid_tag);
                self.builder
                    .build_unreachable()
                    .map_err(|e| e.to_string())?;
                self.builder.position_at_end(merge_block);
            } else {
                let target_index = Checker::castable_union_variant_with_self(
                    &source_type,
                    target_vars,
                    &self.type_aliases,
                    self.cast_self_source.as_ref(),
                    self.cast_self_target.as_ref(),
                )
                .ok_or_else(|| {
                    format!(
                        "cannot uniquely promote {} into union {}",
                        source_type, target_type
                    )
                })?;
                let prev_st = self.cast_self_target.clone();
                if self.cast_self_target.is_none() {
                    self.cast_self_target = Some(target_type.clone());
                }
                let converted =
                    self.codegen_cast_inner(binding, target_vars[target_index].clone(), visited);
                self.cast_self_target = prev_st;
                let converted = converted?;
                let tag_val = self.context.i8_type().const_int(target_index as u64, false);
                self.builder
                    .build_store(tag_ptr, tag_val)
                    .map_err(|e| e.to_string())?;

                let val = self.binding_basic_value(&converted)?;
                if self.llvm_type_size(&target_vars[target_index])? > 0 {
                    self.builder
                        .build_store(payload_ptr, val)
                        .map_err(|e| e.to_string())?;
                }
            }

            let loaded = self
                .builder
                .build_load(union_llvm_ty, alloca, "boxed_union")
                .map_err(|e| e.to_string())?
                .into_struct_value();

            return Ok(Binding::Union {
                ty: target_type,
                value: loaded,
                storage: Some(alloca),
            });
        }

        // 2. Union -> Variant
        if let Type::Union(variants) = &resolved_source {
            let candidates: Vec<usize> = variants
                .iter()
                .enumerate()
                .filter(|(_, variant)| {
                    Checker::is_supported_cast_with_aliases(
                        variant,
                        &target_type,
                        &self.type_aliases,
                    )
                })
                .map(|(index, _)| index)
                .collect();
            if candidates.is_empty() {
                return Err(format!(
                    "no variant of {} can be cast to {}",
                    source_type, target_type
                ));
            }

            let union_llvm_ty = self.llvm_type(&resolved_source)?.into_struct_type();
            let storage = if let Binding::Union {
                storage: Some(storage),
                ..
            } = &binding
            {
                *storage
            } else {
                let val = self.binding_basic_value(&binding)?;
                let tmp = self
                    .builder
                    .build_alloca(union_llvm_ty, "unbox_tmp")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_store(tmp, val)
                    .map_err(|e| e.to_string())?;
                tmp
            };

            let tag_ptr = self
                .builder
                .build_struct_gep(union_llvm_ty, storage, 0, "tag_ptr")
                .map_err(|e| e.to_string())?;
            let tag_val = self
                .builder
                .build_load(self.context.i8_type(), tag_ptr, "tag")
                .map_err(|e| e.to_string())?
                .into_int_value();
            let payload_ptr = self
                .builder
                .build_struct_gep(union_llvm_ty, storage, 1, "payload_ptr")
                .map_err(|e| e.to_string())?;

            let current_bb = self.builder.get_insert_block().unwrap();
            let current_fn = current_bb.get_parent().unwrap();
            let merge_bb = self.context.append_basic_block(current_fn, "unbox.merge");
            let fail_bb = self.context.append_basic_block(current_fn, "unbox.fail");
            let mut cases = Vec::with_capacity(candidates.len());
            for index in &candidates {
                cases.push((
                    self.context.i8_type().const_int(*index as u64, false),
                    self.context.append_basic_block(current_fn, "unbox.case"),
                ));
            }
            self.builder
                .build_switch(tag_val, fail_bb, &cases)
                .map_err(|e| e.to_string())?;

            self.builder.position_at_end(fail_bb);
            self.builder
                .build_unreachable()
                .map_err(|e| e.to_string())?;

            let mut incoming =
                Vec::<(BasicValueEnum<'ctx>, inkwell::basic_block::BasicBlock<'ctx>)>::new();
            for (index, (_, case_bb)) in candidates.iter().zip(cases.iter()) {
                let source_variant = &variants[*index];
                self.builder.position_at_end(*case_bb);
                let source_value = if self.llvm_type_size(source_variant)? == 0 {
                    self.zero_value(source_variant)?
                } else {
                    self.builder
                        .build_load(
                            self.llvm_type(source_variant)?,
                            payload_ptr,
                            "unboxed_value",
                        )
                        .map_err(|e| e.to_string())?
                };
                let source_binding = self.binding_from_basic_value(source_variant, source_value)?;
                let converted =
                    self.codegen_cast_inner(source_binding, target_type.clone(), visited)?;
                let converted_value = self.binding_basic_value(&converted)?;
                let converted_end = self.builder.get_insert_block().unwrap();
                self.builder
                    .build_unconditional_branch(merge_bb)
                    .map_err(|e| e.to_string())?;
                incoming.push((converted_value, converted_end));
            }

            self.builder.position_at_end(merge_bb);
            let result_phi = self
                .builder
                .build_phi(self.llvm_type(&target_type)?, "unboxed_result")
                .map_err(|e| e.to_string())?;
            for (value, block) in &incoming {
                result_phi.add_incoming(&[(value, *block)]);
            }
            return self.binding_from_basic_value(&target_type, result_phi.as_basic_value());
        }

        if Checker::is_integer_type(&resolved_source)
            && matches!(
                resolved_target,
                Type::Pointer { .. } | Type::Function { .. }
            )
        {
            let int_val = self.binding_int_value(&binding)?;
            let ptr_type = self.llvm_type(&target_type)?.into_pointer_type();
            let ptr_val = self
                .builder
                .build_int_to_ptr(int_val, ptr_type, "inttoptr")
                .map_err(|e| e.to_string())?;

            return Ok(Binding::Pointer {
                ty: target_type,
                value: ptr_val,
            });
        }

        if matches!(
            resolved_source,
            Type::Pointer { .. } | Type::Function { .. }
        ) && Checker::is_integer_type(&resolved_target)
        {
            let ptr_val = match binding {
                Binding::Pointer { value, .. } => value,
                Binding::Function { value, .. } => value.as_global_value().as_pointer_value(),
                _ => return Err("expected pointer or function binding".to_string()),
            };
            let int_type = self.llvm_type(&target_type)?.into_int_type();
            let int_val = self
                .builder
                .build_ptr_to_int(ptr_val, int_type, "ptrtoint")
                .map_err(|e| e.to_string())?;

            return Ok(Binding::Integer {
                ty: target_type,
                value: int_val,
            });
        }

        let value = self.binding_int_value(&binding)?;

        let target_llvm_type = self.llvm_type(&target_type)?.into_int_type();
        let source_bits = value.get_type().get_bit_width();
        let target_bits = target_llvm_type.get_bit_width();

        let casted = if target_bits == source_bits {
            value
        } else if self.builder.get_insert_block().is_none() {
            let val_u64 = value.get_zero_extended_constant().unwrap_or(0);
            target_llvm_type.const_int(val_u64, self.is_signed(&resolved_source))
        } else if target_bits > source_bits {
            if self.is_signed(&resolved_source) {
                self.builder
                    .build_int_s_extend(value, target_llvm_type, "sexttmp")
                    .map_err(|e| e.to_string())?
            } else {
                self.builder
                    .build_int_z_extend(value, target_llvm_type, "zexttmp")
                    .map_err(|e| e.to_string())?
            }
        } else {
            self.builder
                .build_int_truncate(value, target_llvm_type, "trunctmp")
                .map_err(|e| e.to_string())?
        };

        Ok(Binding::Integer {
            ty: target_type,
            value: casted,
        })
    }

    pub(super) fn binding_from_basic_value(
        &self,
        ty: &Type,
        value: BasicValueEnum<'ctx>,
    ) -> Result<Binding<'ctx>, String> {
        match ty {
            Type::Never | Type::Inferred | Type::SelfType => Err("never type has no basic value".to_string()),
            Type::GenericInstance { name, .. } => {
                Err(format!("unconcretized generic type '{}' reached codegen", name))
            }
            Type::Alias(_) => self.binding_from_basic_value(self.resolve_alias_root(ty)?, value),
            Type::Symbol(name) => Ok(Binding::Symbol {
                name: name.clone(),
                value: value.into_struct_value(),
            }),
            Type::S8
            | Type::S16
            | Type::S32
            | Type::S64
            | Type::SSize
            | Type::U8
            | Type::U16
            | Type::U32
            | Type::U64
            | Type::USize => Ok(Binding::Integer {
                ty: ty.clone(),
                value: value.into_int_value(),
            }),
            Type::Struct { .. } | Type::Tuple { .. } => Ok(Binding::Struct {
                ty: ty.clone(),
                value: value.into_struct_value(),
                storage: None,
            }),
            Type::Union { .. } => Ok(Binding::Union {
                ty: ty.clone(),
                value: value.into_struct_value(),
                storage: None,
            }),
            Type::Array { .. } => Ok(Binding::Array {
                ty: ty.clone(),
                value: value.into_array_value(),
                storage: None,
            }),
            Type::Pointer { .. } => Ok(Binding::Pointer {
                ty: ty.clone(),
                value: value.into_pointer_value(),
            }),

            Type::Function { .. } => Ok(Binding::Pointer {
                ty: ty.clone(),
                value: value.into_pointer_value(),
            }),
            Type::Opaque => {
                Err("opaque type has no runtime representation".to_string())
            }
        }
    }

    pub(super) fn binding_type(&self, binding: &Binding<'ctx>) -> Result<Type, String> {
        match binding {
            Binding::Symbol { name, .. } => Ok(Type::Symbol(name.clone())),
            Binding::Integer { ty, .. } => Ok(ty.clone()),
            Binding::Array { ty, .. } => Ok(ty.clone()),
            Binding::Struct { ty, .. } => Ok(ty.clone()),
            Binding::Union { ty, .. } => Ok(ty.clone()),
            Binding::Pointer { ty, .. } => Ok(ty.clone()),
            Binding::Function { signature, .. } => {
                let parameters = signature.parameters.iter().map(|p| p.ty.clone()).collect();
                Ok(Type::Function {
                    parameters,
                    return_type: signature.return_type.clone(),
                    is_variadic: signature.is_variadic,
                    uses_ctx: signature.uses_ctx,
                })
            }
        }
    }

    pub(super) fn binding_basic_value(&self, binding: &Binding<'ctx>) -> Result<BasicValueEnum<'ctx>, String> {
        match binding {
            Binding::Symbol { value, .. } => Ok((*value).into()),
            Binding::Integer { value, .. } => Ok((*value).into()),
            Binding::Array { value, .. } => Ok((*value).into()),
            Binding::Struct { value, .. } => Ok((*value).into()),
            Binding::Union { value, .. } => Ok((*value).into()),
            Binding::Pointer { value, .. } => Ok((*value).into()),
            Binding::Function { value, .. } => {
                Ok(value.as_global_value().as_pointer_value().into())
            }
        }
    }

    pub(super) fn binding_int_value(&self, binding: &Binding<'ctx>) -> Result<IntValue<'ctx>, String> {
        match binding {
            Binding::Integer { value, .. } => Ok(*value),
            _ => Err("expected integer or boolean value".to_string()),
        }
    }

    pub(super) fn build_return(&self, binding: &Binding<'ctx>) -> Result<(), String> {
        if let Some(bb) = self.builder.get_insert_block() {
            if let Some(f) = bb.get_parent() {
                if f.get_name().to_str() == Ok("main") {
                    let return_val: BasicValueEnum<'ctx> = match binding {
                        Binding::Integer { value, .. } => (*value).into(),
                        _ => self.context.i32_type().const_zero().into(),
                    };
                    self.builder
                        .build_return(Some(&return_val))
                        .map_err(|error| error.to_string())?;
                    return Ok(());
                }
            }
        }
        let value = self.binding_basic_value(binding)?;
        self.builder
            .build_return(Some(&value))
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub(super) fn union_payload_size(&self, variants: &[Type]) -> Result<u64, String> {
        let mut max_size = 0;
        let mut max_alignment = 1;
        for v in variants {
            let size = self.llvm_type_size(v)?;
            if size > max_size {
                max_size = size;
            }
            max_alignment = max_alignment.max(self.llvm_type_align(v)?);
        }
        if max_size == 0 {
            return Ok(0);
        }
        let padding = (max_alignment - max_size % max_alignment) % max_alignment;
        Ok(max_size + padding)
    }

    pub(super) fn union_payload_storage_type(&self, variants: &[Type]) -> Result<BasicTypeEnum<'ctx>, String> {
        let payload_size = self.union_payload_size(variants)?;
        if payload_size == 0 {
            return Ok(self.context.i8_type().array_type(0).into());
        }

        let mut max_alignment = 1;
        for variant in variants {
            let alignment = self.llvm_type_align(variant)?;
            max_alignment = max_alignment.max(alignment);
        }

        let (storage_ty, elem_size) = match max_alignment {
            align if align >= 16 => (
                self.context
                    .custom_width_int_type(std::num::NonZeroU32::new(128).unwrap())
                    .unwrap(),
                16,
            ),
            8 => (self.context.i64_type(), 8),
            4 => (self.context.i32_type(), 4),
            2 => (self.context.i16_type(), 2),
            _ => (self.context.i8_type(), 1),
        };

        let element_count = payload_size.div_ceil(elem_size);
        Ok(storage_ty.array_type(element_count as u32).into())
    }

    pub(super) fn llvm_type_align(&self, ty: &Type) -> Result<u64, String> {
        match ty {
            Type::Symbol(_) => Ok(1),
            _ => {
                let llvm_type = self.llvm_type(ty)?;
                Ok(self.target_data.get_abi_alignment(&llvm_type) as u64)
            }
        }
    }

    pub(super) fn llvm_type_size(&self, ty: &Type) -> Result<u64, String> {
        match ty {
            Type::Symbol(_) => Ok(0),
            Type::USize | Type::SSize | Type::Pointer { .. } | Type::Function { .. } => {
                Ok(self.ptr_byte_size())
            }
            _ => {
                let llvm_type = self.llvm_type(ty)?;
                Ok(self.target_data.get_abi_size(&llvm_type))
            }
        }
    }

    pub(super) fn llvm_type(&self, ty: &Type) -> Result<BasicTypeEnum<'ctx>, String> {
        match ty {
            Type::Never => Err("never type is not a basic type in LLVM".to_string()),
            Type::Inferred | Type::SelfType => Err("inferred type reached codegen".to_string()),
            Type::GenericInstance { name, .. } => {
                Err(format!("unconcretized generic type '{}' reached codegen", name))
            }
            Type::Alias(_) => self.llvm_type(self.resolve_alias_root(ty)?),
            Type::Symbol(_) => Ok(self.context.struct_type(&[], false).into()),
            Type::S16 | Type::U16 => Ok(self.context.i16_type().into()),
            Type::S32 | Type::U32 => Ok(self.context.i32_type().into()),
            Type::S64 | Type::U64 => Ok(self.context.i64_type().into()),
            Type::USize | Type::SSize => Ok(self.ptr_sized_int_type().into()),
            Type::S8 | Type::U8 => Ok(self.context.i8_type().into()),
            Type::Struct(fields) => {
                let field_llvm_types: Vec<BasicTypeEnum<'ctx>> = fields
                    .iter()
                    .map(|f| self.llvm_type(&f.ty))
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(self.context.struct_type(&field_llvm_types, false).into())
            }
            Type::Tuple(elements) => {
                let elem_llvm_types: Vec<BasicTypeEnum<'ctx>> = elements
                    .iter()
                    .map(|elem| self.llvm_type(elem))
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(self.context.struct_type(&elem_llvm_types, false).into())
            }
            Type::Union(variants) => {
                let tag_ty = self.context.i8_type();
                let payload_ty = self.union_payload_storage_type(variants)?;
                Ok(self
                    .context
                    .struct_type(&[tag_ty.into(), payload_ty.into()], false)
                    .into())
            }
            Type::Array { element, size } => {
                Ok(self.llvm_type(element)?.array_type(*size as u32).into())
            }
            Type::Pointer { .. } | Type::Function { .. } => {
                Ok(self.context.ptr_type(AddressSpace::default()).into())
            }
            Type::Opaque => {
                Err("opaque type has no runtime representation".to_string())
            }
        }
    }

    pub(super) fn zero_value(&self, ty: &Type) -> Result<BasicValueEnum<'ctx>, String> {
        match ty {
            Type::Never | Type::Inferred | Type::SelfType => Err("never has no zero value".to_string()),
            Type::GenericInstance { name, .. } => {
                Err(format!("unconcretized generic type '{}' reached codegen", name))
            }
            Type::Alias(_) => self.zero_value(self.resolve_alias_root(ty)?),
            Type::Symbol(_) => Ok(self.context.struct_type(&[], false).const_zero().into()),
            Type::S16 | Type::U16 => Ok(self.context.i16_type().const_zero().into()),
            Type::S32 | Type::U32 => Ok(self.context.i32_type().const_zero().into()),
            Type::S64 | Type::U64 => Ok(self.context.i64_type().const_zero().into()),
            Type::USize | Type::SSize => Ok(self.ptr_sized_int_type().const_zero().into()),
            Type::S8 | Type::U8 => Ok(self.context.i8_type().const_zero().into()),
            Type::Struct(fields) => {
                let struct_llvm_type = self.llvm_type(ty)?.into_struct_type();
                let field_zeroes = fields
                    .iter()
                    .map(|f| self.zero_value(&f.ty))
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(struct_llvm_type.const_named_struct(&field_zeroes).into())
            }
            Type::Tuple(elements) => {
                let struct_llvm_type = self.llvm_type(ty)?.into_struct_type();
                let elem_zeroes = elements
                    .iter()
                    .map(|elem| self.zero_value(elem))
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(struct_llvm_type.const_named_struct(&elem_zeroes).into())
            }
            Type::Union(_) => {
                let union_llvm_type = self.llvm_type(ty)?.into_struct_type();
                Ok(union_llvm_type.const_zero().into())
            }
            Type::Array { element, size } => {
                let array_type = self
                    .llvm_type(&Type::Array {
                        element: element.clone(),
                        size: *size,
                    })?
                    .into_array_type();

                Ok(array_type.const_zero().into())
            }
            Type::Pointer { .. } | Type::Function { .. } => Ok(self
                .context
                .ptr_type(AddressSpace::default())
                .const_null()
                .into()),
            Type::Opaque => {
                Err("opaque type has no zero value".to_string())
            }
        }
    }

    pub(super) fn is_signed(&self, ty: &Type) -> bool {
        matches!(ty, Type::S8 | Type::S16 | Type::S32 | Type::S64 | Type::SSize)
    }
}
