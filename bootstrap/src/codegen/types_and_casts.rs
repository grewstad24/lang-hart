use std::collections::HashSet;
use inkwell::types::{BasicType, BasicTypeEnum};
use inkwell::values::{BasicValueEnum, IntValue, PointerValue};
use inkwell::{AddressSpace, IntPredicate};
use crate::sema::Checker;
use crate::syntax::Type;
use super::{Binding, Codegen};

impl<'ctx> Codegen<'ctx> {
    fn normalize_type_for_info(&self, ty: &Type, visited: &mut HashSet<String>, indirect: bool) -> Result<Type, String> {
        match ty {
            Type::Alias(name) => {
                if indirect {
                    return Ok(Type::Alias(name.clone()));
                }
                if !visited.insert(name.clone()) {
                    return Err(format!("recursive type alias '{}' reached TypeInfo generation", name));
                }
                let target = self.type_aliases.get(name)
                    .ok_or_else(|| format!("unknown type alias '{}' in TypeInfo generation", name))?;
                let normalized = self.normalize_type_for_info(target, visited, indirect)?;
                visited.remove(name);
                Ok(normalized)
            }
            Type::Pointer { element, is_mut } => Ok(Type::Pointer {
                element: Box::new(self.normalize_type_for_info(element, visited, true)?),
                is_mut: *is_mut,
            }),
            Type::Array { element, size } => Ok(Type::Array {
                element: Box::new(self.normalize_type_for_info(element, visited, indirect)?),
                size: *size,
            }),
            Type::Struct(fields) => Ok(Type::Struct(fields.iter().map(|field| {
                Ok(crate::syntax::StructFieldType {
                    name: field.name.clone(),
                    ty: self.normalize_type_for_info(&field.ty, visited, indirect)?,
                })
            }).collect::<Result<Vec<_>, String>>()?)),
            Type::Tuple(elements) => Ok(Type::Tuple(elements.iter().map(|element| self.normalize_type_for_info(element, visited, indirect)).collect::<Result<Vec<_>, _>>()?)),
            Type::Union(variants) => Ok(Type::Union(variants.iter().map(|variant| self.normalize_type_for_info(variant, visited, indirect)).collect::<Result<Vec<_>, _>>()?)),
            Type::Function { captured, parameters, return_type, is_variadic } => Ok(Type::Function {
                captured: captured.iter().map(|cap| {
                    Ok(crate::syntax::Parameter {
                        name: cap.name.clone(),
                        ty: self.normalize_type_for_info(&cap.ty, visited, indirect)?,
                    })
                }).collect::<Result<Vec<_>, String>>()?,
                parameters: parameters.iter().map(|parameter| self.normalize_type_for_info(parameter, visited, indirect)).collect::<Result<Vec<_>, _>>()?,
                return_type: Box::new(self.normalize_type_for_info(return_type, visited, indirect)?),
                is_variadic: *is_variadic,
            }),
            other => Ok(other.clone()),
        }
    }

    fn type_info_name(&self, ty: &Type) -> String {
        Checker::canonical_type_key(ty)
            .chars()
            .map(|character| if character.is_ascii_alphanumeric() { character } else { '_' })
            .collect()
    }

    fn constant_string(&mut self, bytes: &[u8]) -> Result<BasicValueEnum<'ctx>, String> {
        let i8_type = self.context.i8_type();
        let array_type = i8_type.array_type(bytes.len() as u32);
        let global_name = format!(".hart.typeinfo.str.{}", self.string_counter);
        self.string_counter += 1;
        let global = self.module.add_global(array_type, Some(AddressSpace::default()), &global_name);
        let byte_values = bytes.iter().map(|byte| i8_type.const_int(*byte as u64, false)).collect::<Vec<_>>();
        global.set_linkage(inkwell::module::Linkage::Internal);
        global.set_initializer(&i8_type.const_array(&byte_values));
        global.set_constant(true);

        let string_type = self.type_aliases.get("String")
            .ok_or_else(|| "String type is missing from the standard library".to_string())?;
        let string_llvm_type = self.llvm_type(string_type)?.into_struct_type();
        let string_value = string_llvm_type.const_named_struct(&[
            global.as_pointer_value().into(),
            self.ptr_sized_int_type().const_int(bytes.len() as u64, false).into(),
        ]);
        Ok(string_value.into())
    }

    fn constant_symbol(&self, union_type: &Type, symbol: &str) -> Result<BasicValueEnum<'ctx>, String> {
        let resolved = self.resolve_alias_root(union_type)?;
        let Type::Union(variants) = resolved else {
            return Err(format!("expected a union type for symbol :{}", symbol));
        };
        let tag = variants.iter().position(|variant| matches!(variant, Type::Symbol(name) if name == symbol))
            .ok_or_else(|| format!("union type does not contain symbol :{}", symbol))?;
        let payload = self.union_payload_storage_type(variants)?;
        let payload_zero = match payload {
            BasicTypeEnum::ArrayType(array) => array.const_zero().into(),
            BasicTypeEnum::IntType(integer) => integer.const_zero().into(),
            _ => return Err("unsupported union payload storage type".to_string()),
        };
        let llvm_union_type = self.llvm_type(union_type)?.into_struct_type();
        Ok(llvm_union_type.const_named_struct(&[
            self.context.i8_type().const_int(tag as u64, false).into(),
            payload_zero,
        ]).into())
    }

    fn constant_bool(&self, union_type: &Type, value: bool) -> Result<BasicValueEnum<'ctx>, String> {
        self.constant_symbol(union_type, if value { "true" } else { "false" })
    }

    pub(super) fn emit_type_info_table(&mut self) {
        if self.type_info_globals.is_empty() || self.module.get_global("hart.typeinfo.table").is_some() {
            return;
        }
        let mut entries = self.type_info_globals.iter().collect::<Vec<_>>();
        entries.sort_by(|left, right| left.0.cmp(right.0));
        let pointer_type = self.context.ptr_type(AddressSpace::default());
        let pointers = entries.iter().map(|(_, pointer)| **pointer).collect::<Vec<_>>();
        let table_type = pointer_type.array_type(pointers.len() as u32);
        let table = self.module.add_global(table_type, Some(AddressSpace::default()), "hart.typeinfo.table");
        table.set_linkage(inkwell::module::Linkage::Internal);
        table.set_constant(true);
        table.set_initializer(&pointer_type.const_array(&pointers));

        let count = self.module.add_global(self.ptr_sized_int_type(), Some(AddressSpace::default()), "hart.typeinfo.count");
        count.set_linkage(inkwell::module::Linkage::Internal);
        count.set_constant(true);
        count.set_initializer(&self.ptr_sized_int_type().const_int(pointers.len() as u64, false));
    }

    pub(super) fn type_info_pointer(&mut self, ty: &Type) -> Result<PointerValue<'ctx>, String> {
        let resolved = self.normalize_type_for_info(ty, &mut HashSet::new(), false)?;
        let key = Checker::canonical_type_key(&resolved);
        if let Some(pointer) = self.type_info_globals.get(&key) {
            return Ok(*pointer);
        }

        let info_ty = self.type_aliases.get("TypeInfo")
            .ok_or_else(|| "TypeInfo type is missing from the standard library".to_string())?
            .clone();
        let total_size = self.llvm_type_size(&info_ty)?;
        let info_variants = match self.resolve_alias_root(&info_ty)? {
            Type::Union(vars) => vars.clone(),
            _ => return Err("TypeInfo must resolve to a union".to_string()),
        };

        let (kind, is_signed, is_mut, is_variadic, len, element_type, return_type, named_fields, union_variants, param_types):
            (&str, bool, bool, bool, usize, Option<Type>, Option<Type>, Vec<(String, Type)>, Vec<Type>, Vec<Type>) = match &resolved {
                Type::Opaque => ("opaque", false, false, false, 0, None, None, Vec::new(), Vec::new(), Vec::new()),
                Type::Never => ("never", false, false, false, 0, None, None, Vec::new(), Vec::new(), Vec::new()),
                Type::S8 | Type::S16 | Type::S32 | Type::S64 | Type::SSize => ("int", true, false, false, 0, None, None, Vec::new(), Vec::new(), Vec::new()),
                Type::U8 | Type::U16 | Type::U32 | Type::U64 | Type::USize => ("int", false, false, false, 0, None, None, Vec::new(), Vec::new(), Vec::new()),
                Type::Symbol(_) => ("symbol", false, false, false, 0, None, None, Vec::new(), Vec::new(), Vec::new()),
                Type::Pointer { element, is_mut } => ("pointer", false, *is_mut, false, 0, Some((**element).clone()), None, Vec::new(), Vec::new(), Vec::new()),
                Type::Array { element, size } => ("array", false, false, false, *size, Some((**element).clone()), None, Vec::new(), Vec::new(), Vec::new()),
                Type::Struct(_) if self.is_string_type(&resolved)? => ("string", false, false, false, 0, None, None, Vec::new(), Vec::new(), Vec::new()),
                Type::Struct(fields) => ("struct", false, false, false, fields.len(), None, None, fields.iter().map(|field| (field.name.clone(), field.ty.clone())).collect(), Vec::new(), Vec::new()),
                Type::Tuple(elements) => ("tuple", false, false, false, elements.len(), None, None, elements.iter().enumerate().map(|(index, ty)| (index.to_string(), ty.clone())).collect(), Vec::new(), Vec::new()),
                Type::Union(variants) if variants.len() == 2 && variants.iter().all(|variant| matches!(variant, Type::Symbol(name) if name == "true" || name == "false")) => ("bool", false, false, false, 0, None, None, Vec::new(), Vec::new(), Vec::new()),
                Type::Union(variants) => ("union", false, false, false, variants.len(), None, None, Vec::new(), variants.clone(), Vec::new()),
                Type::Function { captured, parameters, return_type, is_variadic } => (
                    "fun",
                    false,
                    false,
                    *is_variadic,
                    parameters.len(),
                    None,
                    Some((**return_type).clone()),
                    captured.iter().map(|cap| (cap.name.clone(), cap.ty.clone())).collect(),
                    Vec::new(),
                    parameters.clone(),
                ),
                Type::Alias(_) | Type::Generic { .. } | Type::Inferred | Type::SelfType => return Err("unresolved type in TypeInfo generation".to_string()),
            };

        let (tag_idx, variant_tuple_ty, payload_ty) = info_variants
            .iter()
            .enumerate()
            .find_map(|(idx, v)| {
                if let Type::Tuple(elems) = v {
                    if elems.len() == 2 {
                        if let Type::Symbol(tag) = &elems[0] {
                            if tag == kind {
                                return Some((idx, v.clone(), elems[1].clone()));
                            }
                        }
                    }
                }
                if let Type::Struct(fields) = v {
                    if fields.len() == 1 {
                        let f = &fields[0];
                        if f.name == kind || (f.name.ends_with("_val") && &f.name[..f.name.len() - 4] == kind) {
                            return Some((idx, v.clone(), f.ty.clone()));
                        }
                    }
                }
                None
            })
            .ok_or_else(|| format!("TypeInfo union has no variant for ':{}'", kind))?;

        let variant_llvm_ty = self.llvm_type(&variant_tuple_ty)?.into_struct_type();
        let variant_size = self.target_data.get_abi_size(&variant_llvm_ty);
        let pad_end_bytes = total_size.saturating_sub(8 + variant_size) as u32;
        let i8_ty = self.context.i8_type();
        let pad7_ty = i8_ty.array_type(7);
        let pad_end_ty = i8_ty.array_type(pad_end_bytes);
        let global_llvm_ty = self.context.struct_type(
            &[i8_ty.into(), pad7_ty.into(), variant_llvm_ty.into(), pad_end_ty.into()],
            false,
        );

        let global_name = format!("hart.typeinfo.{}", self.type_info_name(&resolved));
        let global = self.module.add_global(global_llvm_ty, Some(AddressSpace::default()), &global_name);
        global.set_linkage(inkwell::module::Linkage::Internal);
        global.set_initializer(&global_llvm_ty.const_zero());
        let pointer = global.as_pointer_value();
        self.type_info_globals.insert(key, pointer);

        let type_name_str = match &resolved {
            Type::Symbol(sym) => sym.clone(),
            _ => format!("{}", resolved),
        };
        let name_value = self.constant_string(type_name_str.as_bytes())?;
        let (size, align) = match &resolved {
            Type::Opaque | Type::Never => (0, 0),
            _ => (self.llvm_type_size(&resolved)?, self.llvm_type_align(&resolved)?),
        };
        let null_ptr = self.context.ptr_type(AddressSpace::default()).const_null();

        let mut field_values = Vec::new();
        for (index, (field_name, field_type)) in named_fields.iter().enumerate() {
            let field_name_value = self.constant_string(field_name.as_bytes())?;
            let field_info_type = self.type_aliases.get("FieldInfo")
                .ok_or_else(|| "FieldInfo type is missing from the standard library".to_string())?.clone();
            let field_info_llvm = self.llvm_type(&field_info_type)?.into_struct_type();
            let field_fields = match self.resolve_alias_root(&field_info_type)? {
                Type::Struct(fields) => fields.clone(),
                _ => return Err("FieldInfo must resolve to a struct".to_string()),
            };
            let offset = match &resolved {
                Type::Struct(_) | Type::Tuple(_) => {
                    let llvm_aggregate = self.llvm_type(&resolved)?.into_struct_type();
                    self.target_data.offset_of_element(&llvm_aggregate, index as u32).unwrap_or(0)
                }
                _ => 0,
            };
            let field_type_info = self.type_info_pointer(field_type)?;
            let mut field_value = Vec::with_capacity(field_fields.len());
            for field in &field_fields {
                field_value.push(match field.name.as_str() {
                    "name" => field_name_value,
                    "offset" => self.ptr_sized_int_type().const_int(offset, false).into(),
                    "info" => field_type_info.into(),
                    _ => return Err(format!("unknown FieldInfo field '{}'", field.name)),
                });
            }
            field_values.push(field_info_llvm.const_named_struct(&field_value));
        }
        let fields_pointer = if field_values.is_empty() {
            null_ptr
        } else {
            let field_info_type = self.type_aliases.get("FieldInfo")
                .ok_or_else(|| "FieldInfo type is missing from the standard library".to_string())?.clone();
            let field_info_llvm = self.llvm_type(&field_info_type)?.into_struct_type();
            let fields_array_type = field_info_llvm.array_type(field_values.len() as u32);
            let fields_global = self.module.add_global(
                fields_array_type,
                Some(AddressSpace::default()),
                &format!("hart.typeinfo.fields.{}", self.type_info_name(&resolved)),
            );
            fields_global.set_linkage(inkwell::module::Linkage::Internal);
            fields_global.set_initializer(&field_info_llvm.const_array(&field_values));
            unsafe {
                fields_global.as_pointer_value().const_gep(
                    fields_array_type,
                    &[self.ptr_sized_int_type().const_zero(), self.ptr_sized_int_type().const_zero()],
                )
            }
        };

        let variants_pointer = self.build_typeinfo_ptr_array(&union_variants, "variants", &resolved)?;
        let params_pointer = self.build_typeinfo_ptr_array(&param_types, "params", &resolved)?;

        let payload_fields = match self.resolve_alias_root(&payload_ty)? {
            Type::Struct(fields) => fields.clone(),
            _ => return Err(format!("TypeInfo payload for ':{}' must resolve to a struct", kind)),
        };
        let payload_llvm_ty = self.llvm_type(&payload_ty)?.into_struct_type();
        let mut payload_values = Vec::with_capacity(payload_fields.len());
        for field in &payload_fields {
            let value: BasicValueEnum<'ctx> = match field.name.as_str() {
                "name" => name_value,
                "layout" => {
                    let layout_llvm_ty = self.llvm_type(&field.ty)?.into_struct_type();
                    let usize_ty = self.ptr_sized_int_type();
                    layout_llvm_ty
                        .const_named_struct(&[
                            usize_ty.const_int(size, false).into(),
                            usize_ty.const_int(align, false).into(),
                        ])
                        .into()
                }
                "size" => self.ptr_sized_int_type().const_int(size, false).into(),
                "align" => self.ptr_sized_int_type().const_int(align, false).into(),
                "is_signed" => self.constant_bool(&field.ty, is_signed)?,
                "is_mut" => self.constant_bool(&field.ty, is_mut)?,
                "is_variadic" => self.constant_bool(&field.ty, is_variadic)?,
                "len" => self.ptr_sized_int_type().const_int(len as u64, false).into(),
                "element" => if let Some(element) = &element_type { self.type_info_pointer(element)?.into() } else { null_ptr.into() },
                "fields" | "captured" => self.constant_slice(&field.ty, fields_pointer, named_fields.len())?,
                "variants" => self.constant_slice(&field.ty, variants_pointer, union_variants.len())?,
                "params" => self.constant_slice(&field.ty, params_pointer, param_types.len())?,
                "return_type" => if let Some(rt) = &return_type { self.type_info_pointer(rt)?.into() } else { null_ptr.into() },
                _ => return Err(format!("unknown TypeInfo payload field '{}'", field.name)),
            };
            payload_values.push(value);
        }
        let payload_struct_val = payload_llvm_ty.const_named_struct(&payload_values);
        let variant_tuple_val = if matches!(&variant_tuple_ty, Type::Struct(fields) if fields.len() == 1) {
            variant_llvm_ty.const_named_struct(&[payload_struct_val.into()])
        } else {
            let empty_tag_val = self.context.struct_type(&[], false).const_zero();
            variant_llvm_ty.const_named_struct(&[empty_tag_val.into(), payload_struct_val.into()])
        };
        global.set_initializer(&global_llvm_ty.const_named_struct(&[
            i8_ty.const_int(tag_idx as u64, false).into(),
            pad7_ty.const_zero().into(),
            variant_tuple_val.into(),
            pad_end_ty.const_zero().into(),
        ]));
        Ok(pointer)
    }

    fn constant_slice(
        &self,
        slice_ty: &Type,
        ptr: PointerValue<'ctx>,
        len: usize,
    ) -> Result<BasicValueEnum<'ctx>, String> {
        let slice_llvm_ty = self.llvm_type(slice_ty)?.into_struct_type();
        Ok(slice_llvm_ty.const_named_struct(&[
            ptr.into(),
            self.ptr_sized_int_type().const_int(len as u64, false).into(),
        ]).into())
    }

    fn build_typeinfo_ptr_array(
        &mut self,
        types: &[Type],
        suffix: &str,
        owner: &Type,
    ) -> Result<PointerValue<'ctx>, String> {
        let ptr_ty = self.context.ptr_type(AddressSpace::default());
        if types.is_empty() {
            return Ok(ptr_ty.const_null());
        }
        let mut ptrs = Vec::with_capacity(types.len());
        for t in types {
            ptrs.push(self.type_info_pointer(t)?);
        }
        let array_type = ptr_ty.array_type(ptrs.len() as u32);
        let global = self.module.add_global(
            array_type,
            Some(AddressSpace::default()),
            &format!("hart.typeinfo.{}.{}", suffix, self.type_info_name(owner)),
        );
        global.set_linkage(inkwell::module::Linkage::Internal);
        global.set_initializer(&ptr_ty.const_array(&ptrs));
        Ok(unsafe {
            global.as_pointer_value().const_gep(
                array_type,
                &[self.ptr_sized_int_type().const_zero(), self.ptr_sized_int_type().const_zero()],
            )
        })
    }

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

        if matches!(
            (&source_type, target_type),
            (
                Type::S8 | Type::S16 | Type::S32 | Type::S64 | Type::U8 | Type::U16 | Type::U32 | Type::U64 | Type::USize | Type::SSize,
                Type::S8 | Type::S16 | Type::S32 | Type::S64 | Type::U8 | Type::U16 | Type::U32 | Type::U64 | Type::USize | Type::SSize,
            )
        ) {
            return self.codegen_cast(binding, target_type.clone());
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
            if self.builder.get_insert_block().is_none() {
                if let Binding::Array { ty: Type::Array { element, size }, value, .. } = &binding {
                    let target_elem = self.slice_element_type(&resolved_target)?;
                    if **element != target_elem {
                        let mut casted_vals = Vec::with_capacity(*size);
                        for idx in 0..*size {
                            let elem_val = if self.llvm_type_size(element)? == 0 {
                                self.zero_value(element)?
                            } else {
                                let raw = unsafe {
                                    inkwell::llvm_sys::core::LLVMGetAggregateElement(
                                        inkwell::values::AsValueRef::as_value_ref(value),
                                        idx as u32,
                                    )
                                };
                                if raw.is_null() {
                                    return Err(format!("missing constant array element {}", idx));
                                }
                                unsafe { BasicValueEnum::new(raw) }
                            };
                            let elem_binding = self.binding_from_basic_value(element, elem_val)?;
                            let converted = self.codegen_cast_inner(elem_binding, target_elem.clone(), visited)?;
                            casted_vals.push(self.binding_basic_value(&converted)?);
                        }
                        let llvm_target_elem = self.llvm_type(&target_elem)?;
                        let const_arr = match llvm_target_elem {
                            inkwell::types::BasicTypeEnum::IntType(t) => {
                                let v: Vec<_> = casted_vals.into_iter().map(|x| x.into_int_value()).collect();
                                t.const_array(&v)
                            }
                            inkwell::types::BasicTypeEnum::PointerType(t) => {
                                let v: Vec<_> = casted_vals.into_iter().map(|x| x.into_pointer_value()).collect();
                                t.const_array(&v)
                            }
                            inkwell::types::BasicTypeEnum::StructType(t) => {
                                let v: Vec<_> = casted_vals.into_iter().map(|x| x.into_struct_value()).collect();
                                t.const_array(&v)
                            }
                            inkwell::types::BasicTypeEnum::ArrayType(t) => {
                                let v: Vec<_> = casted_vals.into_iter().map(|x| x.into_array_value()).collect();
                                t.const_array(&v)
                            }
                            inkwell::types::BasicTypeEnum::FloatType(t) => {
                                let v: Vec<_> = casted_vals.into_iter().map(|x| x.into_float_value()).collect();
                                t.const_array(&v)
                            }
                            _ => return Err("unsupported constant array element type".to_string()),
                        };
                        let casted_arr = Binding::Array {
                            ty: Type::Array {
                                element: Box::new(target_elem),
                                size: *size,
                            },
                            value: const_arr,
                            storage: None,
                        };
                        let slice_binding = self.slice_binding(casted_arr)?;
                        return self.codegen_cast_inner(slice_binding, target_type, visited);
                    }
                }
            }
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
            if self.builder.get_insert_block().is_none() && source_element == target_element {
                let target_llvm_type = self.llvm_type(&target_type)?.into_struct_type();
                let ptr_val = source_value
                    .get_field_at_index(0)
                    .ok_or_else(|| "missing constant slice ptr".to_string())?;
                let len_val = source_value
                    .get_field_at_index(1)
                    .ok_or_else(|| "missing constant slice len".to_string())?;
                return Ok(Binding::Struct {
                    ty: target_type,
                    value: target_llvm_type.const_named_struct(&[ptr_val, len_val]),
                    storage: None,
                });
            }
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
            if self.builder.get_insert_block().is_none() {
                let mut converted_fields = Vec::with_capacity(target_fields.len());
                for (index, (source_field, target_field)) in
                    source_fields.iter().zip(target_fields).enumerate()
                {
                    let field_value = if self.llvm_type_size(&source_field.ty)? == 0 {
                        self.zero_value(&source_field.ty)?
                    } else {
                        source_value
                            .get_field_at_index(index as u32)
                            .ok_or_else(|| format!("missing constant struct field '{}'", source_field.name))?
                    };
                    let field_binding = self.binding_from_basic_value(&source_field.ty, field_value)?;
                    let converted =
                        self.codegen_cast_inner(field_binding, target_field.ty.clone(), visited)?;
                    converted_fields.push(self.binding_basic_value(&converted)?);
                }
                return Ok(Binding::Struct {
                    ty: target_type,
                    value: target_llvm_type.const_named_struct(&converted_fields),
                    storage: None,
                });
            }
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
            if self.builder.get_insert_block().is_none() {
                let mut converted_elems = Vec::with_capacity(target_elements.len());
                for (index, (source_elem, target_elem)) in
                    source_elements.iter().zip(target_elements).enumerate()
                {
                    let elem_value = if self.llvm_type_size(source_elem)? == 0 {
                        self.zero_value(source_elem)?
                    } else {
                        source_value
                            .get_field_at_index(index as u32)
                            .ok_or_else(|| format!("missing constant tuple element {}", index))?
                    };
                    let elem_binding = self.binding_from_basic_value(source_elem, elem_value)?;
                    let converted =
                        self.codegen_cast_inner(elem_binding, target_elem.clone(), visited)?;
                    converted_elems.push(self.binding_basic_value(&converted)?);
                }
                return Ok(Binding::Struct {
                    ty: target_type,
                    value: target_llvm_type.const_named_struct(&converted_elems),
                    storage: None,
                });
            }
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
            if self.builder.get_insert_block().is_none() && !matches!(&resolved_source, Type::Union(_)) {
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
                if self.llvm_type_size(&target_vars[target_index])? == 0 {
                    let tag_val = self.context.i8_type().const_int(target_index as u64, false);
                    let payload_zero = self.union_payload_storage_type(target_vars)?.const_zero();
                    return Ok(Binding::Union {
                        ty: target_type,
                        value: union_llvm_ty.const_named_struct(&[tag_val.into(), payload_zero.into()]),
                        storage: None,
                    });
                }
            }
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
                let src_tag_val = self.load_union_tag(src_tag_ptr, source_vars.len(), "src_tag")?;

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
            let tag_val = self.load_union_tag(tag_ptr, variants.len(), "tag")?;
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
            let ptr_val = if self.builder.get_insert_block().is_none() {
                int_val.const_to_pointer(ptr_type)
            } else {
                self.builder
                    .build_int_to_ptr(int_val, ptr_type, "inttoptr")
                    .map_err(|e| e.to_string())?
            };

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
            let int_val = if self.builder.get_insert_block().is_none() {
                ptr_val.const_to_int(int_type)
            } else {
                self.builder
                    .build_ptr_to_int(ptr_val, int_type, "ptrtoint")
                    .map_err(|e| e.to_string())?
            };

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
            if self.is_signed(&resolved_source) {
                let val_s64 = value.get_sign_extended_constant().unwrap_or(0);
                target_llvm_type.const_int(val_s64 as u64, true)
            } else {
                let val_u64 = value.get_zero_extended_constant().unwrap_or(0);
                target_llvm_type.const_int(val_u64, false)
            }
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
            Type::Generic { name, .. } => {
                Err(format!("unresolved generic type '{}'", name))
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
                    captured: signature.captured.clone(),
                    parameters,
                    return_type: signature.return_type.clone(),
                    is_variadic: signature.is_variadic,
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
            Type::Generic { name, .. } => {
                Err(format!("unresolved generic type '{}'", name))
            }
        }
    }

    pub(super) fn zero_value(&self, ty: &Type) -> Result<BasicValueEnum<'ctx>, String> {
        match ty {
            Type::Never | Type::Inferred | Type::SelfType => Err("never has no zero value".to_string()),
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
            Type::Generic { name, .. } => {
                Err(format!("unresolved generic type '{}'", name))
            }
        }
    }

    pub(super) fn is_signed(&self, ty: &Type) -> bool {
        matches!(ty, Type::S8 | Type::S16 | Type::S32 | Type::S64 | Type::SSize)
    }
}
