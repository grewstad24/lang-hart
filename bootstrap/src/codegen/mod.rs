mod expressions;
mod types_and_casts;

use std::collections::{HashMap, HashSet};

use inkwell::builder::Builder;
use inkwell::context::Context;
use inkwell::module::Module;
use inkwell::targets::{TargetData, TargetMachine};
use inkwell::types::{BasicMetadataTypeEnum, BasicType, BasicTypeEnum, FunctionType, IntType};
use inkwell::values::{
    ArrayValue, BasicValueEnum, FunctionValue, IntValue, PointerValue, StructValue,
};
use inkwell::AddressSpace;

use crate::sema::Checker;
use crate::syntax::{
    CompiledModule, Definition, Expression, ExternalFunction, Program, Signature, Span,
    StructFieldType, Type, unspanned_expression,
};

#[derive(Debug, Clone)]
pub(super) enum Binding<'ctx> {
    Integer {
        ty: Type,
        value: IntValue<'ctx>,
    },
    Symbol {
        name: String,
        value: StructValue<'ctx>,
    },
    Array {
        ty: Type,
        value: ArrayValue<'ctx>,
        storage: Option<PointerValue<'ctx>>,
    },
    Struct {
        ty: Type,
        value: StructValue<'ctx>,
        storage: Option<PointerValue<'ctx>>,
    },
    Union {
        ty: Type,
        value: StructValue<'ctx>,
        storage: Option<PointerValue<'ctx>>,
    },
    Pointer {
        ty: Type,
        value: PointerValue<'ctx>,
    },
    Function {
        signature: Signature,
        value: FunctionValue<'ctx>,
    },
}

#[derive(Debug, Clone)]
pub(super) struct LocalVar<'ctx> {
    pub(super) ty: Type,
    pub(super) alloca: PointerValue<'ctx>,
}

#[derive(Debug, Clone)]
pub(super) struct GlobalVar<'ctx> {
    pub(super) ty: Type,
    pub(super) pointer: PointerValue<'ctx>,
}

#[derive(Clone, Copy)]
pub(super) struct LoopContext<'ctx> {
    pub(super) continue_bb: inkwell::basic_block::BasicBlock<'ctx>,
    pub(super) break_bb: inkwell::basic_block::BasicBlock<'ctx>,
    pub(super) defer_depth: usize,
}

#[derive(Clone)]
pub(super) struct BlockContext<'ctx> {
    pub(super) merge_bb: inkwell::basic_block::BasicBlock<'ctx>,
    pub(super) result_slot: Option<PointerValue<'ctx>>,
    pub(super) result_ty: Option<Type>,
    pub(super) defer_scope_idx: usize,
}

pub(super) fn block_contains_yield(expr: &Expression) -> bool {
    match crate::syntax::unspanned_expression(expr) {
        Expression::Yield(_) => true,
        Expression::Block(_) => false,
        Expression::If { arms } => arms.iter().any(|arm| {
            if let crate::syntax::IfCondition::Expression(e) = &arm.condition {
                block_contains_yield(e) || block_contains_yield(&arm.body)
            } else {
                block_contains_yield(&arm.body)
            }
        }),
        Expression::Match { arms, .. } => arms.iter().any(|arm| block_contains_yield(&arm.body)),
        Expression::Repeat { body, .. }
        | Expression::RepeatWhile { body, .. }
        | Expression::RepeatUntil { body, .. }
        | Expression::For { body, .. } => block_contains_yield(body),
        Expression::Discard(e) | Expression::Defer(e) => block_contains_yield(e),
        _ => false,
    }
}

pub(super) struct DebugInfoState<'ctx> {
    pub(super) builder: inkwell::debug_info::DebugInfoBuilder<'ctx>,
    #[allow(dead_code)]
    pub(super) compile_unit: inkwell::debug_info::DICompileUnit<'ctx>,
    pub(super) default_file: inkwell::debug_info::DIFile<'ctx>,
    pub(super) files: HashMap<String, inkwell::debug_info::DIFile<'ctx>>,
    pub(super) subroutine_ty: inkwell::debug_info::DISubroutineType<'ctx>,
    pub(super) current_scope: Option<inkwell::debug_info::DIScope<'ctx>>,
}

pub enum CodegenUnit<'a> {
    All,
    ModuleConsts,
    Function(&'a str),
}

pub struct Codegen<'ctx> {
    pub(super) context: &'ctx Context,
    pub(super) module: Module<'ctx>,
    pub(super) builder: Builder<'ctx>,
    pub(super) target_data: TargetData,

    pub(super) local_scopes: Vec<HashMap<String, LocalVar<'ctx>>>,
    pub(super) scope_stack_ptrs: Vec<PointerValue<'ctx>>,
    pub(super) global_vars: HashMap<String, GlobalVar<'ctx>>,
    pub(super) extern_functions: HashMap<String, (String, Signature)>,
    pub(super) functions: HashMap<String, FunctionValue<'ctx>>,
    pub(super) function_signatures: HashMap<String, Signature>,
    pub(super) exported_functions: HashMap<String, HashMap<String, (FunctionValue<'ctx>, Signature)>>,
    pub(super) exported_globals: HashMap<String, HashMap<String, GlobalVar<'ctx>>>,
    pub(super) const_values: HashMap<String, Binding<'ctx>>,
    pub(super) exported_const_values: HashMap<String, HashMap<String, Binding<'ctx>>>,
    pub(super) external_headers: HashMap<String, crate::header::ModuleHeader>,
    pub(super) current_symbol_origins: HashMap<String, (Option<String>, String)>,
    pub(super) type_aliases: HashMap<String, Type>,
    pub(super) type_info_globals: HashMap<String, PointerValue<'ctx>>,
    pub(super) current_function_return_type: Option<Type>,
    pub(super) loop_stack: Vec<LoopContext<'ctx>>,
    pub(super) block_stack: Vec<BlockContext<'ctx>>,
    pub(super) defer_stack: Vec<Vec<Expression>>,

    pub(super) current_span: Option<Span>,

    pub(super) string_counter: usize,
    pub(super) branch_counter: usize,
    pub(super) cast_self_source: Option<Type>,
    pub(super) cast_self_target: Option<Type>,
    pub(super) debug_info: Option<DebugInfoState<'ctx>>,
}

impl<'ctx> Codegen<'ctx> {
    pub fn new(context: &'ctx Context, module_name: &str, target_machine: &TargetMachine) -> Self {
        Self::with_debug_info(context, module_name, target_machine, false)
    }

    pub fn with_debug_info(
        context: &'ctx Context,
        module_name: &str,
        target_machine: &TargetMachine,
        emit_debug_info: bool,
    ) -> Self {
        let module = context.create_module(module_name);
        let target_data = target_machine.get_target_data();
        module.set_triple(&target_machine.get_triple());
        module.set_data_layout(&target_data.get_data_layout());

        let debug_info = if emit_debug_info {
            let i32_ty = context.i32_type();
            module.add_basic_value_flag(
                "Dwarf Version",
                inkwell::module::FlagBehavior::Warning,
                i32_ty.const_int(4, false),
            );
            module.add_basic_value_flag(
                "Debug Info Version",
                inkwell::module::FlagBehavior::Warning,
                i32_ty.const_int(inkwell::debug_info::debug_metadata_version() as u64, false),
            );
            let (di_builder, compile_unit) = module.create_debug_info_builder(
                true,
                inkwell::debug_info::DWARFSourceLanguage::C,
                module_name,
                ".",
                "hart",
                false,
                "",
                0,
                "",
                inkwell::debug_info::DWARFEmissionKind::Full,
                0,
                false,
                false,
                "",
                "",
            );
            use inkwell::debug_info::DIFlagsConstants;
            let default_file = compile_unit.get_file();
            let subroutine_ty = di_builder.create_subroutine_type(
                default_file,
                None,
                &[],
                inkwell::debug_info::DIFlags::ZERO,
            );
            Some(DebugInfoState {
                builder: di_builder,
                compile_unit,
                default_file,
                files: HashMap::new(),
                subroutine_ty,
                current_scope: None,
            })
        } else {
            None
        };

        Self {
            context,
            module,
            builder: context.create_builder(),
            target_data,
            local_scopes: Vec::new(),
            scope_stack_ptrs: Vec::new(),
            global_vars: HashMap::new(),
            extern_functions: HashMap::new(),
            functions: HashMap::new(),
            function_signatures: HashMap::new(),
            exported_functions: HashMap::new(),
            exported_globals: HashMap::new(),
            const_values: HashMap::new(),
            exported_const_values: HashMap::new(),
            external_headers: HashMap::new(),
            current_symbol_origins: HashMap::new(),
            type_aliases: HashMap::new(),
            type_info_globals: HashMap::new(),
            current_function_return_type: None,
            loop_stack: Vec::new(),
            block_stack: Vec::new(),
            defer_stack: Vec::new(),
            current_span: None,
            string_counter: 0,
            branch_counter: 0,
            cast_self_source: None,
            cast_self_target: None,
            debug_info,
        }
    }

    pub(super) fn create_entry_block_alloca(
        &self,
        function: FunctionValue<'ctx>,
        llvm_ty: BasicTypeEnum<'ctx>,
        name: &str,
    ) -> Result<PointerValue<'ctx>, String> {
        let builder = self.context.create_builder();
        let entry = function
            .get_first_basic_block()
            .ok_or_else(|| "function has no entry block".to_string())?;
        match entry.get_first_instruction() {
            Some(first_instr) => builder.position_before(&first_instr),
            None => builder.position_at_end(entry),
        }
        builder.build_alloca(llvm_ty, name).map_err(|e| e.to_string())
    }

    pub(super) fn ptr_sized_int_type(&self) -> IntType<'ctx> {
        self.context
            .ptr_sized_int_type(&self.target_data, Some(AddressSpace::default()))
    }

    pub(super) fn ptr_byte_size(&self) -> u64 {
        self.target_data
            .get_pointer_byte_size(Some(AddressSpace::default())) as u64
    }

    pub(super) fn symbol_binding(&self, name: &str) -> Binding<'ctx> {
        Binding::Symbol {
            name: name.to_string(),
            value: self.context.struct_type(&[], false).const_zero(),
        }
    }

    pub(super) fn bool_type(&self) -> Type {
        Type::Union(vec![
            Type::Symbol("false".to_string()),
            Type::Symbol("true".to_string()),
        ])
    }

    pub(super) fn bool_binding(&mut self, cond: IntValue<'ctx>) -> Result<Binding<'ctx>, String> {
        let bool_ty = self.bool_type();
        let llvm_bool_ty = self.llvm_type(&bool_ty)?.into_struct_type();
        if self.builder.get_insert_block().is_none() {
            let tag_val = cond.get_zero_extended_constant().unwrap_or(0);
            let tag_i8 = self.context.i8_type().const_int(tag_val, false);
            let payload_zero = llvm_bool_ty.get_field_type_at_index(1).unwrap().const_zero();
            return Ok(Binding::Union {
                ty: bool_ty,
                value: llvm_bool_ty.const_named_struct(&[tag_i8.into(), payload_zero]),
                storage: None,
            });
        }
        let tag_i8 = self
            .builder
            .build_int_z_extend(cond, self.context.i8_type(), "bool_tag")
            .map_err(|e| e.to_string())?;
        let alloca = self
            .builder
            .build_alloca(llvm_bool_ty, "bool_union")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_store(alloca, llvm_bool_ty.const_zero())
            .map_err(|e| e.to_string())?;
        let tag_ptr = self
            .builder
            .build_struct_gep(llvm_bool_ty, alloca, 0, "tag_ptr")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_store(tag_ptr, tag_i8)
            .map_err(|e| e.to_string())?;
        let loaded = self
            .builder
            .build_load(llvm_bool_ty, alloca, "boxed_bool")
            .map_err(|e| e.to_string())?
            .into_struct_value();
        Ok(Binding::Union {
            ty: bool_ty,
            value: loaded,
            storage: Some(alloca),
        })
    }

    pub(super) fn is_slice_type(&self, ty: &Type) -> Result<bool, String> {
        let resolved = self.resolve_alias_root(ty)?;
        if let Type::Struct(fields) = resolved {
            if fields.len() == 2 && fields[0].name == "ptr" && fields[1].name == "len" {
                let f0 = self.resolve_alias_root(&fields[0].ty)?;
                let f1 = self.resolve_alias_root(&fields[1].ty)?;
                if matches!(f0, Type::Pointer { .. }) && matches!(f1, Type::USize) {
                    return Ok(true);
                }
            }
            if fields.len() == 3 && fields[0].name == "ptr" && fields[1].name == "len" && fields[2].name == "info" {
                let f0 = self.resolve_alias_root(&fields[0].ty)?;
                let f1 = self.resolve_alias_root(&fields[1].ty)?;
                let f2 = self.resolve_alias_root(&fields[2].ty)?;
                if matches!(f0, Type::Pointer { element, .. } if **element == Type::Opaque)
                    && matches!(f1, Type::USize) && matches!(f2, Type::Pointer { .. }) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub(super) fn slice_element_type(&self, ty: &Type) -> Result<Type, String> {
        let resolved = self.resolve_alias_root(ty)?;
        if let Type::Struct(fields) = resolved {
            if fields.len() == 2 && fields[0].name == "ptr" {
                let f0 = self.resolve_alias_root(&fields[0].ty)?;
                if let Type::Pointer { element, .. } = f0 {
                    return Ok((**element).clone());
                }
            }
        }
        Err(format!("expected slice type, found {}", ty))
    }

    pub(super) fn is_string_type(&self, ty: &Type) -> Result<bool, String> {
        let resolved = self.resolve_alias_root(ty)?;
        if self.is_slice_type(resolved)? {
            let elem = self.slice_element_type(resolved)?;
            return Ok(*self.resolve_alias_root(&elem)? == Type::U8);
        }
        Ok(false)
    }

    pub(super) fn is_record_type(&self, ty: &Type) -> Result<bool, String> {
        Ok(Checker::is_record_type_with_aliases(ty, &self.type_aliases))
    }

    pub(super) fn record_from_struct_binding(
        &mut self,
        fields: &[StructFieldType],
        struct_binding: Binding<'ctx>,
        target_record_type: &Type,
    ) -> Result<Binding<'ctx>, String> {
        let raw_val_type = Checker::record_value_type_with_aliases(target_record_type, &self.type_aliases)
            .ok_or_else(|| format!("expected record type, found {}", target_record_type))?
            .clone();
        let val_type = if matches!(raw_val_type, Type::SelfType) {
            self.cast_self_target
                .clone()
                .ok_or_else(|| "missing enclosing union for Self record value type".to_string())?
        } else {
            raw_val_type
        };
        let resolved_val_type = self.resolve_alias_root(&val_type)?.clone();
        let key_type = Checker::string_type();
        let key_llvm_type = self.llvm_type(&key_type)?;
        let val_llvm_type = self.llvm_type(&resolved_val_type)?;
        let count = fields.len();
        let count_value = self.ptr_sized_int_type().const_int(count as u64, false);

        let keys_array_type = key_llvm_type.array_type(count as u32);
        let keys_storage = self
            .builder
            .build_alloca(keys_array_type, "record.keys")
            .map_err(|error| error.to_string())?;
        let values_array_type = val_llvm_type.array_type(count as u32);
        let values_storage = self
            .builder
            .build_alloca(values_array_type, "record.values")
            .map_err(|error| error.to_string())?;
        let zero = self.ptr_sized_int_type().const_zero();

        let source_value = self.binding_basic_value(&struct_binding)?.into_struct_value();

        for (index, field) in fields.iter().enumerate() {
            let key_binding = self.codegen_string_literal(field.name.as_bytes())?;
            let key_value = self.binding_basic_value(&key_binding)?;
            let index_value = self.ptr_sized_int_type().const_int(index as u64, false);
            let key_slot = unsafe {
                self.builder
                    .build_gep(
                        keys_array_type,
                        keys_storage,
                        &[zero, index_value],
                        "record.key.slot",
                    )
                    .map_err(|error| error.to_string())?
            };
            self.builder
                .build_store(key_slot, key_value)
                .map_err(|error| error.to_string())?;

            let field_value = self
                .builder
                .build_extract_value(
                    source_value,
                    index as u32,
                    &format!("rec_fld_{}", field.name),
                )
                .map_err(|error| error.to_string())?;
            let field_binding = self.binding_from_basic_value(&field.ty, field_value)?;
            let boxed_value = self.codegen_cast(field_binding, val_type.clone())?;
            let value = self.binding_basic_value(&boxed_value)?;
            let value_slot = unsafe {
                self.builder
                    .build_gep(
                        values_array_type,
                        values_storage,
                        &[zero, index_value],
                        "record.value.slot",
                    )
                    .map_err(|error| error.to_string())?
            };
            self.builder
                .build_store(value_slot, value)
                .map_err(|error| error.to_string())?;
        }

        let (keys_pointer, values_pointer) = if count == 0 {
            (
                self.context.ptr_type(AddressSpace::default()).const_null(),
                self.context.ptr_type(AddressSpace::default()).const_null(),
            )
        } else {
            let kp = unsafe {
                self.builder
                    .build_gep(
                        keys_array_type,
                        keys_storage,
                        &[zero, zero],
                        "record.keys.ptr",
                    )
                    .map_err(|error| error.to_string())?
            };
            let vp = unsafe {
                self.builder
                    .build_gep(
                        values_array_type,
                        values_storage,
                        &[zero, zero],
                        "record.values.ptr",
                    )
                    .map_err(|error| error.to_string())?
            };
            (kp, vp)
        };

        let record_type = self.resolve_alias_root(target_record_type)?.clone();
        let Type::Pointer {
            element: record_struct,
            ..
        } = &record_type
        else {
            return Err("expected Record to be a pointer type".to_string());
        };
        let record_llvm_type = self.llvm_type(record_struct)?.into_struct_type();
        let record_storage = self
            .builder
            .build_alloca(record_llvm_type, "record.header")
            .map_err(|error| error.to_string())?;
        let len_pointer = self
            .builder
            .build_struct_gep(record_llvm_type, record_storage, 0, "record.len")
            .map_err(|error| error.to_string())?;
        self.builder
            .build_store(len_pointer, count_value)
            .map_err(|error| error.to_string())?;
        let keys_field = self
            .builder
            .build_struct_gep(record_llvm_type, record_storage, 1, "record.keys.field")
            .map_err(|error| error.to_string())?;
        self.builder
            .build_store(keys_field, keys_pointer)
            .map_err(|error| error.to_string())?;
        let values_field = self
            .builder
            .build_struct_gep(record_llvm_type, record_storage, 2, "record.values.field")
            .map_err(|error| error.to_string())?;
        self.builder
            .build_store(values_field, values_pointer)
            .map_err(|error| error.to_string())?;

        Ok(Binding::Pointer {
            ty: record_type,
            value: record_storage,
        })
    }

    pub(super) fn slice_binding(&mut self, binding: Binding<'ctx>) -> Result<Binding<'ctx>, String> {
        if self.builder.get_insert_block().is_none() {
            if let Binding::Array { ty, value, .. } = &binding {
                let (elem_ty, size) = match ty {
                    Type::Array { element, size } => ((**element).clone(), *size),
                    _ => return Err("expected array type".to_string()),
                };
                let llvm_arr_ty = value.get_type();
                let global_name = format!(".hart.const.slice.{}", self.string_counter);
                self.string_counter += 1;
                let global = self.module.add_global(llvm_arr_ty, Some(AddressSpace::default()), &global_name);
                global.set_linkage(inkwell::module::Linkage::Internal);
                global.set_constant(true);
                global.set_initializer(value);
                let zero = self.ptr_sized_int_type().const_zero();
                let first_elem_ptr = unsafe {
                    global.as_pointer_value().const_gep(llvm_arr_ty, &[zero, zero])
                };
                let slice_ty = Type::Struct(vec![
                    StructFieldType {
                        name: "ptr".to_string(),
                        ty: Type::Pointer {
                            element: Box::new(elem_ty),
                            is_mut: false,
                        },
                    },
                    StructFieldType {
                        name: "len".to_string(),
                        ty: Type::USize,
                    },
                ]);
                let slice_llvm_ty = self.slice_type();
                let len_val = self.ptr_sized_int_type().const_int(size as u64, false);
                return Ok(Binding::Struct {
                    ty: slice_ty,
                    value: slice_llvm_ty.const_named_struct(&[first_elem_ptr.into(), len_val.into()]),
                    storage: None,
                });
            }
        }

        let (elem_ty, size, storage_ptr) = match &binding {
            Binding::Array { ty, value, storage } => {
                let (elem, sz) = match ty {
                    Type::Array { element, size } => ((**element).clone(), *size),
                    _ => return Err("expected array type".to_string()),
                };
                let ptr = if let Some(s) = storage {
                    *s
                } else {
                    let llvm_arr_ty = value.get_type();
                    let tmp = self.builder.build_alloca(llvm_arr_ty, "slice_tmp").map_err(|e| e.to_string())?;
                    self.builder.build_store(tmp, *value).map_err(|e| e.to_string())?;
                    tmp
                };
                (elem, sz, ptr)
            }
            Binding::Struct { ty, value, storage } if matches!(self.resolve_alias_root(ty)?, Type::Tuple(_)) => {
                let elements = match self.resolve_alias_root(ty)? {
                    Type::Tuple(elems) => elems.clone(),
                    _ => unreachable!(),
                };
                if elements.is_empty() {
                    return Err("slicing on empty tuple unsupported".to_string());
                }
                let elem_ty = elements[0].clone();
                let size = elements.len();
                let llvm_elem_ty = self.llvm_type(&elem_ty)?;
                let llvm_arr_ty = llvm_elem_ty.array_type(size as u32);
                let arr_tmp = self.builder.build_alloca(llvm_arr_ty, "tuple_slice_arr").map_err(|e| e.to_string())?;
                let zero = self.ptr_sized_int_type().const_zero();
                for (i, elem_t) in elements.iter().enumerate() {
                    let idx = self.ptr_sized_int_type().const_int(i as u64, false);
                    let elem_dest_ptr = unsafe {
                        self.builder.build_gep(llvm_arr_ty, arr_tmp, &[zero, idx], "elem_dest").map_err(|e| e.to_string())?
                    };
                    let elem_val = if let Some(s) = storage {
                        let struct_ty = self.llvm_type(ty)?.into_struct_type();
                        let elem_src_ptr = self.builder.build_struct_gep(struct_ty, *s, i as u32, "tuple_elem_ptr").map_err(|e| e.to_string())?;
                        self.builder.build_load(self.llvm_type(elem_t)?, elem_src_ptr, "tuple_elem_val").map_err(|e| e.to_string())?
                    } else {
                        self.builder.build_extract_value(*value, i as u32, "tuple_elem_val").map_err(|e| e.to_string())?
                    };
                    let converted_val = if elem_t != &elem_ty {
                        let elem_binding = self.binding_from_basic_value(elem_t, elem_val)?;
                        let converted = self.codegen_cast(elem_binding, elem_ty.clone())?;
                        self.binding_basic_value(&converted)?
                    } else {
                        elem_val
                    };
                    self.builder.build_store(elem_dest_ptr, converted_val).map_err(|e| e.to_string())?;
                }
                (elem_ty, size, arr_tmp)
            }
            _ => return Err("slicing requires an array or tuple".to_string()),
        };

        let llvm_elem_ty = self.llvm_type(&elem_ty)?;
        let llvm_arr_ty = llvm_elem_ty.array_type(size as u32);
        let zero = self.ptr_sized_int_type().const_zero();
        let first_elem_ptr = unsafe {
            self.builder
                .build_gep(llvm_arr_ty, storage_ptr, &[zero, zero], "slice_first_elem")
                .map_err(|e| e.to_string())?
        };

        let slice_ty = Type::Struct(vec![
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
        ]);
        let slice_llvm_ty = self.slice_type();
        let len_val = self.ptr_sized_int_type().const_int(size as u64, false);
        let opaque_ptr_ty = self.context.ptr_type(AddressSpace::default());
        let data_ptr = self.builder.build_pointer_cast(first_elem_ptr, opaque_ptr_ty, "slice_erased_ptr")
            .map_err(|error| error.to_string())?;

        let mut slice_val = slice_llvm_ty.get_undef();
        slice_val = self
            .builder
            .build_insert_value(slice_val, data_ptr, 0, "slice_ptr")
            .map_err(|e| e.to_string())?
            .into_struct_value();
        slice_val = self
            .builder
            .build_insert_value(slice_val, len_val, 1, "slice_len")
            .map_err(|e| e.to_string())?
            .into_struct_value();

        Ok(Binding::Struct {
            ty: slice_ty,
            value: slice_val,
            storage: None,
        })
    }

    pub(super) fn resolve_alias_root<'a>(&'a self, mut ty: &'a Type) -> Result<&'a Type, String> {
        let mut visited = HashSet::new();
        while let Type::Alias(name) = ty {
            if !visited.insert(name.clone()) {
                return Err(format!("recursive type alias '{}' reached codegen", name));
            }
            ty = self
                .type_aliases
                .get(name)
                .ok_or_else(|| format!("unknown type alias '{}' in codegen", name))?;
        }
        Ok(ty)
    }

    pub fn generate(mut self, program: &Program) -> Result<Module<'ctx>, String> {
        self.type_aliases = program
            .type_aliases
            .iter()
            .map(|alias| (alias.name.clone(), alias.target.clone()))
            .collect();
        self.collect_declarations(program)?;
        self.codegen_externals(&program.extern_functions)?;
        self.codegen_definitions(&program.definitions)?;
        Ok(self.module)
    }

    pub fn generate_single_module(
        self,
        compiled_module: &CompiledModule,
        own_header: &crate::header::ModuleHeader,
        external_headers: &HashMap<String, crate::header::ModuleHeader>,
    ) -> Result<Module<'ctx>, String> {
        self.generate_single_module_unit(
            compiled_module,
            own_header,
            external_headers,
            CodegenUnit::All,
        )
    }

    pub fn generate_single_module_unit(
        mut self,
        compiled_module: &CompiledModule,
        own_header: &crate::header::ModuleHeader,
        external_headers: &HashMap<String, crate::header::ModuleHeader>,
        unit: CodegenUnit<'_>,
    ) -> Result<Module<'ctx>, String> {
        let is_split_unit = !matches!(unit, CodegenUnit::All);
        let emit_consts = matches!(unit, CodegenUnit::All | CodegenUnit::ModuleConsts);
        self.external_headers = external_headers.clone();
        self.type_aliases = compiled_module
            .type_aliases
            .iter()
            .map(|a| (a.name.clone(), a.target.clone()))
            .collect();
        self.current_symbol_origins = compiled_module.symbol_origins.clone();

        // Pass 1: Declare own externs and functions
        for external in &compiled_module.extern_functions {
            self.extern_functions.insert(
                external.name.clone(),
                (external.link_name.clone(), external.signature.clone()),
            );
            if self.module.get_function(&external.link_name).is_none() {
                let fn_type = self.signature_to_function_type(Some(&external.signature))?;
                let func = self.module.add_function(&external.link_name, fn_type, None);
                self.apply_hart_fn_attributes(
                    func,
                    *external.signature.return_type == Type::Never,
                    false,
                );
            }
        }

        for def in &compiled_module.definitions {
            if def.name == "Main" {
                continue;
            }
            if let Some(sig) = &def.signature {
                self.function_signatures
                    .insert(def.name.clone(), sig.clone());
                let fn_type = match self.signature_to_function_type(Some(sig)) {
                    Ok(ty) => ty,
                    Err(e) => return Err(format!("in definition '{}': {}", def.name, e)),
                };
                let (link_name, linkage) = if def.is_pub {
                    (
                        crate::header::mangle_mod_symbol(
                            compiled_module.name.as_deref(),
                            &def.name,
                        ),
                        None,
                    )
                } else if is_split_unit {
                    (
                        format!("__hart_priv_fn__{}__{}", own_header.stem, def.name),
                        None,
                    )
                } else {
                    (def.name.clone(), Some(inkwell::module::Linkage::Internal))
                };
                let f = self.module.add_function(&link_name, fn_type, linkage);
                self.apply_hart_fn_attributes(f, *sig.return_type == Type::Never, true);
                self.functions.insert(def.name.clone(), f);
            }
        }

        // Pass 2: Materialize own module constants as immutable LLVM globals
        for def in &compiled_module.definitions {
            if def.name == "Main" || def.signature.is_some() {
                continue;
            }
            let (global_name, linkage) = if def.is_pub {
                (
                    crate::header::mangle_global_symbol(
                        compiled_module.name.as_deref(),
                        &def.name,
                    ),
                    None,
                )
            } else if is_split_unit {
                (
                    format!("__hart_priv_global__{}__{}", own_header.stem, def.name),
                    None,
                )
            } else {
                (
                    format!("hart_global__local__{}", def.name),
                    Some(inkwell::module::Linkage::Internal),
                )
            };

            let binding = self.codegen_const_binding(&def.value)?;
            let ty = if let Some(const_ty) = &def.const_type {
                let resolved = self.resolve_alias_root(const_ty)?.clone();
                if resolved != Type::Inferred {
                    const_ty.clone()
                } else {
                    self.binding_type(&binding)?
                }
            } else {
                self.binding_type(&binding)?
            };
            let llvm_ty = self.llvm_type(&ty)?;
            let global =
                self.module
                    .add_global(llvm_ty, Some(AddressSpace::default()), &global_name);
            if let Some(l) = linkage {
                global.set_linkage(l);
            }
            let init_val = self.binding_basic_value(&binding)?;
            if emit_consts {
                global.set_constant(true);
                global.set_unnamed_addr(true);
                global.set_initializer(&init_val);
            }
            self.const_values.insert(def.name.clone(), binding);
            let gv = GlobalVar {
                ty,
                pointer: global.as_pointer_value(),
            };
            self.global_vars.insert(def.name.clone(), gv);
        }

        // Pass 3: Codegen own function bodies
        let mut main_def: Option<&Definition> = None;
        for def in &compiled_module.definitions {
            if def.name == "Main" {
                main_def = Some(def);
                continue;
            }
            if let Some(sig) = &def.signature {
                let should_emit = match unit {
                    CodegenUnit::All => true,
                    CodegenUnit::ModuleConsts => false,
                    CodegenUnit::Function(target) => def.name == target,
                };
                if should_emit {
                    self.codegen_named_function(&def.name, Some(sig), &def.value)?;
                }
            }
        }

        // Pass 4: Codegen Main if present in this module
        if let Some(main_def) = main_def {
            let should_emit_main = match unit {
                CodegenUnit::All => true,
                CodegenUnit::ModuleConsts => false,
                CodegenUnit::Function(target) => target == "Main",
            };
            if should_emit_main {
                self.codegen_main(main_def)?;
            }
        }

        self.finalize_debug_info();
        Ok(self.module)
    }

    pub fn generate_modules(
        mut self,
        compiled_modules: &[CompiledModule],
    ) -> Result<Module<'ctx>, String> {
        struct ModuleState<'ctx> {
            functions: HashMap<String, FunctionValue<'ctx>>,
            function_signatures: HashMap<String, Signature>,
            global_vars: HashMap<String, GlobalVar<'ctx>>,
            extern_functions: HashMap<String, (String, Signature)>,
            type_aliases: HashMap<String, Type>,
        }

        let mut mod_states: Vec<ModuleState<'ctx>> = Vec::with_capacity(compiled_modules.len());

        // Pass 1: Declare all externs and functions per module in isolation
        for m in compiled_modules {
            let type_aliases: HashMap<String, Type> = m
                .type_aliases
                .iter()
                .map(|a| (a.name.clone(), a.target.clone()))
                .collect();
            self.type_aliases = type_aliases.clone();

            let mut extern_sigs = HashMap::new();
            for external in &m.extern_functions {
                extern_sigs.insert(
                    external.name.clone(),
                    (external.link_name.clone(), external.signature.clone()),
                );
                let func = if let Some(existing) = self.module.get_function(&external.link_name) {
                    existing
                } else {
                    let fn_type = self.signature_to_function_type(Some(&external.signature))?;
                    let func = self.module.add_function(&external.link_name, fn_type, None);
                    self.apply_hart_fn_attributes(
                        func,
                        *external.signature.return_type == Type::Never,
                        false,
                    );
                    func
                };
                if external.is_pub {
                    if let Some(mod_name) = &m.name {
                        self.exported_functions
                            .entry(mod_name.clone())
                            .or_default()
                            .insert(
                                external.name.clone(),
                                (func, external.signature.clone()),
                            );
                    }
                }
            }

            let mut mod_funcs = HashMap::new();
            let mut mod_sigs = HashMap::new();

            for def in &m.definitions {
                if def.name == "Main" {
                    continue;
                }
                if let Some(sig) = &def.signature {
                    mod_sigs.insert(def.name.clone(), sig.clone());
                    let fn_type = match self.signature_to_function_type(Some(sig)) {
                        Ok(ty) => ty,
                        Err(e) => return Err(format!("in definition '{}': {}", def.name, e)),
                    };
                    let f = self.module.add_function(
                        &def.name,
                        fn_type,
                        Some(inkwell::module::Linkage::Internal),
                    );
                    self.apply_hart_fn_attributes(f, *sig.return_type == Type::Never, true);
                    mod_funcs.insert(def.name.clone(), f);
                    if def.is_pub {
                        if let Some(mod_name) = &m.name {
                            self.exported_functions
                                .entry(mod_name.clone())
                                .or_default()
                                .insert(
                                    def.name.clone(),
                                    (f, sig.clone()),
                                );
                        }
                    }
                }
            }

            mod_states.push(ModuleState {
                functions: mod_funcs,
                function_signatures: mod_sigs,
                global_vars: HashMap::new(),
                extern_functions: extern_sigs,
                type_aliases,
            });
        }

        // Pass 2: Materialize module constants (isolated per module, exporting `pub` constants)
        for (idx, m) in compiled_modules.iter().enumerate() {
            let state = &mut mod_states[idx];
            self.type_aliases = state.type_aliases.clone();
            self.functions = state.functions.clone();
            self.function_signatures = state.function_signatures.clone();
            self.extern_functions = state.extern_functions.clone();
            self.current_symbol_origins = m.symbol_origins.clone();
            self.global_vars.clear();

            for def in &m.definitions {
                if def.name == "Main" || def.signature.is_some() {
                    continue;
                }
                let binding = self.codegen_const_binding(&def.value)?;
                let ty = if let Some(const_ty) = &def.const_type {
                    let resolved = self.resolve_alias_root(const_ty)?.clone();
                    if resolved != Type::Inferred {
                        const_ty.clone()
                    } else {
                        self.binding_type(&binding)?
                    }
                } else {
                    self.binding_type(&binding)?
                };
                let llvm_ty = self.llvm_type(&ty)?;
                let global_name = format!("hart.const.{}", def.name);
                let global =
                    self.module
                        .add_global(llvm_ty, Some(AddressSpace::default()), &global_name);
                global.set_linkage(inkwell::module::Linkage::Internal);
                global.set_constant(true);
                global.set_unnamed_addr(true);
                let init_val = self.binding_basic_value(&binding)?;
                global.set_initializer(&init_val);
                let gv = GlobalVar {
                    ty,
                    pointer: global.as_pointer_value(),
                };
                self.const_values.insert(def.name.clone(), binding.clone());
                self.global_vars.insert(def.name.clone(), gv.clone());
                if def.is_pub {
                    if let Some(mod_name) = &m.name {
                        self.exported_const_values
                            .entry(mod_name.clone())
                            .or_default()
                            .insert(def.name.clone(), binding);
                        self.exported_globals
                            .entry(mod_name.clone())
                            .or_default()
                            .insert(def.name.clone(), gv);
                    }
                }
            }

            state.global_vars = self.global_vars.clone();
        }

        // Pass 3: Codegen function bodies per module in isolation
        let mut main_idx_and_def: Option<(usize, &Definition)> = None;
        for (idx, m) in compiled_modules.iter().enumerate() {
            let state = &mod_states[idx];
            self.type_aliases = state.type_aliases.clone();
            self.functions = state.functions.clone();
            self.function_signatures = state.function_signatures.clone();
            self.extern_functions = state.extern_functions.clone();
            self.global_vars = state.global_vars.clone();
            self.current_symbol_origins = m.symbol_origins.clone();

            for def in &m.definitions {
                if def.name == "Main" {
                    main_idx_and_def = Some((idx, def));
                    continue;
                }
                if let Some(sig) = &def.signature {
                    self.codegen_named_function(&def.name, Some(sig), &def.value)?;
                }
            }
        }

        // Pass 4: Codegen main in its module's scope
        if let Some((idx, main_def)) = main_idx_and_def {
            let state = &mod_states[idx];
            self.type_aliases = state.type_aliases.clone();
            self.functions = state.functions.clone();
            self.function_signatures = state.function_signatures.clone();
            self.extern_functions = state.extern_functions.clone();
            self.global_vars = state.global_vars.clone();
            self.current_symbol_origins = compiled_modules[idx].symbol_origins.clone();
            self.codegen_main(main_def)?;
        }

        self.emit_type_info_table();
        Ok(self.module)
    }

    pub(super) fn resolve_function(
        &self,
        name: &str,
    ) -> Option<(FunctionValue<'ctx>, Option<Signature>)> {
        if let Some(&f) = self.functions.get(name) {
            let sig = self.function_signatures.get(name).cloned();
            return Some((f, sig));
        }
        if let Some((target_mod, orig_name)) = self.current_symbol_origins.get(name) {
            if let Some(mod_name) = target_mod {
                if let Some(exports) = self.exported_functions.get(mod_name) {
                    if let Some((f, sig)) = exports.get(orig_name) {
                        return Some((*f, Some(sig.clone())));
                    }
                }
                if let Some(header) = self.external_headers.get(mod_name) {
                    if let Some(hf) = header.functions.iter().find(|f| f.name == *orig_name) {
                        let func = if let Some(existing) = self.module.get_function(&hf.link_name) {
                            existing
                        } else if let Ok(fn_type) = self.signature_to_function_type(Some(&hf.signature)) {
                            let f = self.module.add_function(&hf.link_name, fn_type, None);
                            self.apply_hart_fn_attributes(
                                f,
                                *hf.signature.return_type == Type::Never,
                                true,
                            );
                            f
                        } else {
                            return None;
                        };
                        return Some((func, Some(hf.signature.clone())));
                    }
                }
            }
            if let Some((link_name, sig)) = self.extern_functions.get(orig_name) {
                if let Some(f) = self.module.get_function(link_name) {
                    return Some((f, Some(sig.clone())));
                }
            }
        }
        if let Some((link_name, sig)) = self.extern_functions.get(name) {
            if let Some(f) = self.module.get_function(link_name) {
                return Some((f, Some(sig.clone())));
            }
        }
        if let Some(f) = self.module.get_function(name) {
            let sig = self.function_signatures.get(name).cloned().or_else(|| {
                self.exported_functions
                    .values()
                    .find_map(|m| m.get(name).map(|(_, s)| s.clone()))
            });
            return Some((f, sig));
        }
        if let Some((f, sig)) = self
            .exported_functions
            .values()
            .find_map(|m| m.get(name))
        {
            return Some((*f, Some(sig.clone())));
        }
        None
    }

    pub(super) fn resolve_const_value(&self, name: &str) -> Option<&Binding<'ctx>> {
        if let Some(val) = self.const_values.get(name) {
            return Some(val);
        }
        if let Some((target_mod, orig_name)) = self.current_symbol_origins.get(name) {
            if let Some(mod_name) = target_mod {
                if let Some(exports) = self.exported_const_values.get(mod_name) {
                    if let Some(val) = exports.get(orig_name) {
                        return Some(val);
                    }
                }
            }
        }
        None
    }

    pub(super) fn resolve_global(&self, name: &str) -> Option<GlobalVar<'ctx>> {
        if let Some(gv) = self.global_vars.get(name) {
            return Some(gv.clone());
        }
        if let Some((target_mod, orig_name)) = self.current_symbol_origins.get(name) {
            if let Some(mod_name) = target_mod {
                if let Some(exports) = self.exported_globals.get(mod_name) {
                    if let Some(gv) = exports.get(orig_name) {
                        return Some(gv.clone());
                    }
                }
                if let Some(header) = self.external_headers.get(mod_name) {
                    if let Some(hg) = header.globals.iter().find(|g| g.name == *orig_name) {
                        let pointer = if let Some(existing) = self.module.get_global(&hg.link_name) {
                            existing.as_pointer_value()
                        } else if let Ok(llvm_ty) = self.llvm_type(&hg.ty) {
                            self.module
                                .add_global(llvm_ty, Some(AddressSpace::default()), &hg.link_name)
                                .as_pointer_value()
                        } else {
                            return None;
                        };
                        return Some(GlobalVar {
                            ty: hg.ty.clone(),
                            pointer,
                        });
                    }
                }
            }
        }
        None
    }

    pub(super) fn collect_declarations(&mut self, program: &Program) -> Result<(), String> {
        for external in &program.extern_functions {
            self.extern_functions.insert(
                external.name.clone(),
                (external.link_name.clone(), external.signature.clone()),
            );
        }
        Ok(())
    }

    pub(super) fn get_stacksave_intrinsic(&self) -> FunctionValue<'ctx> {
        if let Some(func) = self.module.get_function("llvm.stacksave.p0") {
            func
        } else {
            let ptr_type = self.context.ptr_type(AddressSpace::default());
            let fn_type = ptr_type.fn_type(&[], false);
            self.module.add_function("llvm.stacksave.p0", fn_type, None)
        }
    }

    pub(super) fn get_stackrestore_intrinsic(&self) -> FunctionValue<'ctx> {
        if let Some(func) = self.module.get_function("llvm.stackrestore.p0") {
            func
        } else {
            let ptr_type = self.context.ptr_type(AddressSpace::default());
            let fn_type = self.context.void_type().fn_type(&[ptr_type.into()], false);
            self.module
                .add_function("llvm.stackrestore.p0", fn_type, None)
        }
    }

    pub(super) fn enter_scope(&mut self) -> Result<PointerValue<'ctx>, String> {
        let stacksave = self.get_stacksave_intrinsic();
        let stack_ptr = self
            .builder
            .build_call(stacksave, &[], "saved_stack")
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .basic()
            .ok_or_else(|| "llvm.stacksave.p0 must yield a basic value".to_string())?
            .into_pointer_value();

        self.local_scopes.push(HashMap::new());
        self.scope_stack_ptrs.push(stack_ptr);
        Ok(stack_ptr)
    }

    pub(super) fn exit_scope(&mut self, stack_ptr: PointerValue<'ctx>) -> Result<(), String> {
        self.local_scopes.pop();
        self.scope_stack_ptrs.pop();

        if let Some(bb) = self.builder.get_insert_block() {
            if bb.get_terminator().is_none() {
                let stackrestore = self.get_stackrestore_intrinsic();
                self.builder
                    .build_call(stackrestore, &[stack_ptr.into()], "")
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    pub(super) fn exit_current_scope(&mut self) -> Result<(), String> {
        if let Some(&stack_ptr) = self.scope_stack_ptrs.last() {
            if let Some(bb) = self.builder.get_insert_block() {
                if bb.get_terminator().is_none() {
                    let stackrestore = self.get_stackrestore_intrinsic();
                    self.builder
                        .build_call(stackrestore, &[stack_ptr.into()], "")
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn run_all_defers(&mut self) -> Result<(), String> {
        let mut defers_to_run = Vec::new();
        for scope in self.defer_stack.iter().rev() {
            for expr in scope.iter().rev() {
                defers_to_run.push(expr.clone());
            }
        }
        for expr in defers_to_run {
            self.codegen_expression(&expr)?;
        }
        Ok(())
    }

    pub(super) fn run_defers_down_to(&mut self, min_depth: usize) -> Result<(), String> {
        let mut defers_to_run = Vec::new();
        let total = self.defer_stack.len();
        if total > min_depth {
            for scope_idx in (min_depth..total).rev() {
                for expr in self.defer_stack[scope_idx].iter().rev() {
                    defers_to_run.push(expr.clone());
                }
            }
        }
        for expr in defers_to_run {
            self.codegen_expression(&expr)?;
        }
        Ok(())
    }

    pub(super) fn codegen_externals(&mut self, extern_functions: &[ExternalFunction]) -> Result<(), String> {
        for external in extern_functions {
            let fn_type = self.signature_to_function_type(Some(&external.signature))?;
            let func = self.module.add_function(&external.link_name, fn_type, None);
            self.apply_hart_fn_attributes(
                func,
                *external.signature.return_type == Type::Never,
                false,
            );
        }

        Ok(())
    }

    pub(super) fn codegen_definitions(&mut self, definitions: &[Definition]) -> Result<(), String> {
        for def in definitions {
            if def.name == "Main" {
                continue;
            }
            if let Some(sig) = &def.signature {
                self.function_signatures
                    .insert(def.name.clone(), sig.clone());
                let fn_type = match self.signature_to_function_type(Some(sig)) {
                    Ok(ty) => ty,
                    Err(e) => return Err(format!("in definition '{}': {}", def.name, e)),
                };
                let f = self.module.add_function(&def.name, fn_type, None);
                self.apply_hart_fn_attributes(f, *sig.return_type == Type::Never, true);
            }
        }

        for def in definitions {
            if def.name == "Main" {
                continue;
            }
            if def.signature.is_none() {
                let binding = self.codegen_const_binding(&def.value)?;
                let ty = if let Some(const_ty) = &def.const_type {
                    let resolved = self.resolve_alias_root(const_ty)?.clone();
                    if resolved != Type::Inferred {
                        const_ty.clone()
                    } else {
                        self.binding_type(&binding)?
                    }
                } else {
                    self.binding_type(&binding)?
                };
                let llvm_ty = self.llvm_type(&ty)?;
                let global_name = format!("hart.const.{}", def.name);
                let global =
                    self.module
                        .add_global(llvm_ty, Some(AddressSpace::default()), &global_name);
                global.set_linkage(inkwell::module::Linkage::Internal);
                global.set_constant(true);
                global.set_unnamed_addr(true);
                let init_val = self.binding_basic_value(&binding)?;
                global.set_initializer(&init_val);
                self.const_values.insert(def.name.clone(), binding);
                self.global_vars.insert(
                    def.name.clone(),
                    GlobalVar {
                        ty,
                        pointer: global.as_pointer_value(),
                    },
                );
            }
        }

        for def in definitions {
            if def.name == "Main" {
                continue;
            }
            if let Some(sig) = &def.signature {
                self.codegen_named_function(&def.name, Some(sig), &def.value)?;
            }
        }

        if let Some(main_def) = definitions.iter().find(|def| def.name == "Main") {
            self.codegen_main(main_def)?;
        }

        Ok(())
    }

    pub(super) fn signature_to_function_type(
        &self,
        signature: Option<&Signature>,
    ) -> Result<FunctionType<'ctx>, String> {
        if let Some(sig) = signature {
            let mut param_types = Vec::new();
            for capture in &sig.captured {
                param_types.push(BasicMetadataTypeEnum::from(self.llvm_type(&capture.ty)?));
            }
            for p in &sig.parameters {
                let llvm_ty = match self.llvm_type(&p.ty) {
                    Ok(ty) => ty,
                    Err(e) => {
                        return Err(format!("parameter '{}' (type {:?}): {}", p.name, p.ty, e));
                    }
                };
                param_types.push(BasicMetadataTypeEnum::from(llvm_ty));
            }

            let ret_type = &sig.return_type;
            if **ret_type == Type::Never {
                Ok(self
                    .context
                    .void_type()
                    .fn_type(&param_types, sig.is_variadic))
            } else {
                Ok(self
                    .llvm_type(ret_type)?
                    .fn_type(&param_types, sig.is_variadic))
            }
        } else {
            Ok(self.context.void_type().fn_type(&[], false))
        }
    }

    pub(super) fn lookup_local(&self, name: &str) -> Option<LocalVar<'ctx>> {
        self.local_scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).cloned())
    }

    pub(super) fn codegen_named_function(
        &mut self,
        name: &str,
        signature: Option<&Signature>,
        body: &Expression,
    ) -> Result<(), String> {
        let llvm_function = self
            .functions
            .get(name)
            .copied()
            .or_else(|| self.module.get_function(name))
            .ok_or_else(|| format!("missing declared function '{}'", name))?;

        let entry = self.context.append_basic_block(llvm_function, "entry");
        self.builder.position_at_end(entry);
        let prev_di_scope = self.enter_debug_function(llvm_function, name, body);

        let previous_scopes = std::mem::take(&mut self.local_scopes);
        let previous_stack_ptrs = std::mem::take(&mut self.scope_stack_ptrs);
        let previous_defers = std::mem::take(&mut self.defer_stack);
        self.defer_stack.push(Vec::new());
        let previous_return_type = self.current_function_return_type.take();
        if let Some(sig) = signature {
            self.current_function_return_type = Some((*sig.return_type).clone());
        }
        let stack_ptr = self.enter_scope()?;

        let mut param_idx = 0u32;

        if let Some(sig) = signature {
            for (index, capture) in sig.captured.iter().enumerate() {
                let llvm_ty = self.llvm_type(&capture.ty)?;
                let param_val = llvm_function
                    .get_nth_param(param_idx)
                    .ok_or_else(|| format!("missing captured parameter {}", index))?;
                param_idx += 1;

                let alloca = self
                    .builder
                    .build_alloca(llvm_ty, &capture.name)
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_store(alloca, param_val)
                    .map_err(|e| e.to_string())?;
                self.local_scopes.last_mut().unwrap().insert(
                    capture.name.clone(),
                    LocalVar {
                        ty: capture.ty.clone(),
                        alloca,
                    },
                );
            }

            for (index, parameter) in sig.parameters.iter().enumerate() {
                let ty = &parameter.ty;
                let llvm_ty = self.llvm_type(ty)?;
                let param_val = llvm_function
                    .get_nth_param(param_idx)
                    .ok_or_else(|| format!("missing parameter {}", index))?;
                param_idx += 1;

                let alloca = self
                    .builder
                    .build_alloca(llvm_ty, &parameter.name)
                    .map_err(|e| e.to_string())?;

                self.builder
                    .build_store(alloca, param_val)
                    .map_err(|e| e.to_string())?;

                self.local_scopes.last_mut().unwrap().insert(
                    parameter.name.clone(),
                    LocalVar {
                        ty: ty.clone(),
                        alloca,
                    },
                );
            }
        }

        let body_binding = self.codegen_expression(body)?;

        let needs_terminator = self
            .builder
            .get_insert_block()
            .map_or(false, |bb| bb.get_terminator().is_none());

        if needs_terminator {
            let ret_ty = if let Some(sig) = signature {
                (*sig.return_type).clone()
            } else {
                Type::Symbol("none".to_string())
            };

            let needs_terminator = self
                .builder
                .get_insert_block()
                .map_or(false, |bb| bb.get_terminator().is_none());
            if needs_terminator {
                self.run_all_defers()?;
                self.exit_scope(stack_ptr)?;

                if ret_ty == Type::Never {
                    self.builder
                        .build_unreachable()
                        .map_err(|e| e.to_string())?;
                } else if self.binding_type(&body_binding)? == Type::Symbol("none".to_string())
                    && ret_ty != Type::Symbol("none".to_string())
                {
                    self.builder
                        .build_unreachable()
                        .map_err(|e| e.to_string())?;
                } else {
                    let return_val = self.binding_basic_value(&body_binding)?;
                    self.builder
                        .build_return(Some(&return_val))
                        .map_err(|e| e.to_string())?;
                }
            } else {
                self.local_scopes.pop();
                self.scope_stack_ptrs.pop();
            }
        } else {
            self.local_scopes.pop();
            self.scope_stack_ptrs.pop();
        }

        self.exit_debug_function(prev_di_scope);
        self.defer_stack = previous_defers;
        self.local_scopes = previous_scopes;
        self.scope_stack_ptrs = previous_stack_ptrs;
        self.current_function_return_type = previous_return_type;
        Ok(())
    }

    pub(super) fn codegen_main(&mut self, main_def: &Definition) -> Result<(), String> {
        let i32_type = self.context.i32_type();
        let ptr_type = self.context.ptr_type(AddressSpace::default());
        let function_type = i32_type.fn_type(&[i32_type.into(), ptr_type.into()], false);

        let function = self.module.add_function("main", function_type, None);
        self.apply_hart_fn_attributes(function, false, true);
        let entry = self.context.append_basic_block(function, "entry");

        self.builder.position_at_end(entry);
        let prev_di_scope = self.enter_debug_function(function, "main", &main_def.value);
        let previous_scopes = std::mem::take(&mut self.local_scopes);
        let previous_stack_ptrs = std::mem::take(&mut self.scope_stack_ptrs);
        let previous_defers = std::mem::take(&mut self.defer_stack);
        self.defer_stack.push(Vec::new());
        let previous_return_type = self.current_function_return_type.take();
        if let Some(sig) = &main_def.signature {
            self.current_function_return_type = Some((*sig.return_type).clone());
        } else {
            self.current_function_return_type = Some(Type::S32);
        }
        let stack_ptr = self.enter_scope()?;

        if let Some(sig) = &main_def.signature {
            if let Some(param) = sig.parameters.first() {
                let usize_type = self.ptr_sized_int_type();
                let string_struct_ty = self
                    .context
                    .struct_type(&[ptr_type.into(), usize_type.into()], false);
                let slice_struct_ty = self
                    .context
                    .struct_type(&[ptr_type.into(), usize_type.into()], false);

                let argc_val = function.get_nth_param(0).unwrap().into_int_value();
                let argv_val = function.get_nth_param(1).unwrap().into_pointer_value();

                let argc_usize = self
                    .builder
                    .build_int_z_extend(argc_val, usize_type, "argc_usize")
                    .map_err(|e| e.to_string())?;

                let malloc_fn = self.module.get_function("malloc").unwrap_or_else(|| {
                    let fn_type = ptr_type.fn_type(&[usize_type.into()], false);
                    self.module.add_function("malloc", fn_type, None)
                });
                let strlen_fn = self.module.get_function("strlen").unwrap_or_else(|| {
                    let fn_type = usize_type.fn_type(&[ptr_type.into()], false);
                    self.module.add_function("strlen", fn_type, None)
                });

                let sixteen = usize_type.const_int(16, false);
                let alloc_size = self
                    .builder
                    .build_int_mul(argc_usize, sixteen, "alloc_size")
                    .map_err(|e| e.to_string())?;
                let malloc_call = self
                    .builder
                    .build_call(malloc_fn, &[alloc_size.into()], "args_mem")
                    .map_err(|e| e.to_string())?;
                let args_buffer = malloc_call
                    .try_as_basic_value()
                    .basic()
                    .ok_or_else(|| "malloc must return a pointer".to_string())?
                    .into_pointer_value();

                let loop_cond = self.context.append_basic_block(function, "args.loop.cond");
                let loop_body = self.context.append_basic_block(function, "args.loop.body");
                let loop_end = self.context.append_basic_block(function, "args.loop.end");

                let i_alloca = self
                    .builder
                    .build_alloca(usize_type, "args.i")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_store(i_alloca, usize_type.const_zero())
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_unconditional_branch(loop_cond)
                    .map_err(|e| e.to_string())?;

                self.builder.position_at_end(loop_cond);
                let cur_i = self
                    .builder
                    .build_load(usize_type, i_alloca, "cur_i")
                    .map_err(|e| e.to_string())?
                    .into_int_value();
                let has_more = self
                    .builder
                    .build_int_compare(inkwell::IntPredicate::ULT, cur_i, argc_usize, "has_more")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_conditional_branch(has_more, loop_body, loop_end)
                    .map_err(|e| e.to_string())?;

                self.builder.position_at_end(loop_body);
                let arg_ptr_gep = unsafe {
                    self.builder
                        .build_gep(ptr_type, argv_val, &[cur_i], "arg_ptr_gep")
                }
                .map_err(|e| e.to_string())?;
                let arg_cstr = self
                    .builder
                    .build_load(ptr_type, arg_ptr_gep, "arg_cstr")
                    .map_err(|e| e.to_string())?
                    .into_pointer_value();

                let strlen_call = self
                    .builder
                    .build_call(strlen_fn, &[arg_cstr.into()], "arg_len")
                    .map_err(|e| e.to_string())?;
                let arg_len = strlen_call
                    .try_as_basic_value()
                    .basic()
                    .ok_or_else(|| "strlen must return a value".to_string())?
                    .into_int_value();

                let elem_gep = unsafe {
                    self.builder
                        .build_gep(string_struct_ty, args_buffer, &[cur_i], "elem_gep")
                }
                .map_err(|e| e.to_string())?;

                let field0_gep = self
                    .builder
                    .build_struct_gep(string_struct_ty, elem_gep, 0, "elem_ptr_gep")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_store(field0_gep, arg_cstr)
                    .map_err(|e| e.to_string())?;

                let field1_gep = self
                    .builder
                    .build_struct_gep(string_struct_ty, elem_gep, 1, "elem_len_gep")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_store(field1_gep, arg_len)
                    .map_err(|e| e.to_string())?;

                let next_i = self
                    .builder
                    .build_int_add(cur_i, usize_type.const_int(1, false), "next_i")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_store(i_alloca, next_i)
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_unconditional_branch(loop_cond)
                    .map_err(|e| e.to_string())?;

                self.builder.position_at_end(loop_end);

                let slice_alloca = self
                    .builder
                    .build_alloca(slice_struct_ty, &param.name)
                    .map_err(|e| e.to_string())?;
                let slice_ptr_gep = self
                    .builder
                    .build_struct_gep(slice_struct_ty, slice_alloca, 0, "slice_ptr_gep")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_store(slice_ptr_gep, args_buffer)
                    .map_err(|e| e.to_string())?;
                let slice_len_gep = self
                    .builder
                    .build_struct_gep(slice_struct_ty, slice_alloca, 1, "slice_len_gep")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_store(slice_len_gep, argc_usize)
                    .map_err(|e| e.to_string())?;

                self.local_scopes.last_mut().unwrap().insert(
                    param.name.clone(),
                    LocalVar {
                        ty: param.ty.clone(),
                        alloca: slice_alloca,
                    },
                );
            }
        }

        let body_binding = self.codegen_expression(&main_def.value)?;

        let needs_terminator = self
            .builder
            .get_insert_block()
            .map_or(false, |bb| bb.get_terminator().is_none());

        if needs_terminator {
            self.run_all_defers()?;
            self.exit_scope(stack_ptr)?;
            let return_val: BasicValueEnum<'ctx> = match &body_binding {
                Binding::Integer { value, .. } => (*value).into(),
                _ => self.context.i32_type().const_zero().into(),
            };
            self.builder
                .build_return(Some(&return_val))
                .map_err(|e| e.to_string())?;
        } else {
            self.local_scopes.pop();
            self.scope_stack_ptrs.pop();
        }

        self.exit_debug_function(prev_di_scope);
        self.defer_stack = previous_defers;
        self.local_scopes = previous_scopes;
        self.scope_stack_ptrs = previous_stack_ptrs;
        self.current_function_return_type = previous_return_type;
        Ok(())
    }

    pub(super) fn apply_hart_fn_attributes(
        &self,
        func: FunctionValue<'ctx>,
        is_never: bool,
        is_hart_fn: bool,
    ) {
        if is_hart_fn {
            let nounwind_id =
                inkwell::attributes::Attribute::get_named_enum_kind_id("nounwind");
            func.add_attribute(
                inkwell::attributes::AttributeLoc::Function,
                self.context.create_enum_attribute(nounwind_id, 0),
            );
        }
        if is_never {
            let noreturn_id =
                inkwell::attributes::Attribute::get_named_enum_kind_id("noreturn");
            func.add_attribute(
                inkwell::attributes::AttributeLoc::Function,
                self.context.create_enum_attribute(noreturn_id, 0),
            );
            let cold_id = inkwell::attributes::Attribute::get_named_enum_kind_id("cold");
            func.add_attribute(
                inkwell::attributes::AttributeLoc::Function,
                self.context.create_enum_attribute(cold_id, 0),
            );
        }
    }

    pub(super) fn load_union_tag(
        &self,
        tag_ptr: inkwell::values::PointerValue<'ctx>,
        variant_count: usize,
        name: &str,
    ) -> Result<inkwell::values::IntValue<'ctx>, String> {
        let loaded = self
            .builder
            .build_load(self.context.i8_type(), tag_ptr, name)
            .map_err(|e| e.to_string())?;
        if variant_count > 0 && variant_count < 256 {
            use inkwell::values::BasicValue;
            if let Some(inst) = loaded.as_instruction_value() {
                let i8_ty = self.context.i8_type();
                let range_md = self.context.metadata_node(&[
                    i8_ty.const_int(0, false).into(),
                    i8_ty.const_int(variant_count as u64, false).into(),
                ]);
                let range_kind = self.context.get_kind_id("range");
                let _ = inst.set_metadata(range_md, range_kind);
            }
        }
        Ok(loaded.into_int_value())
    }

    pub(super) fn enter_debug_function(
        &mut self,
        llvm_fn: FunctionValue<'ctx>,
        name: &str,
        body: &Expression,
    ) -> Option<inkwell::debug_info::DIScope<'ctx>> {
        use inkwell::debug_info::{AsDIScope, DIFlagsConstants};
        let di = self.debug_info.as_mut()?;
        let (file_path, line, col) = match body {
            Expression::Spanned { span, .. } => (span.file.as_str(), span.line as u32, span.col as u32),
            _ => ("", 1, 1),
        };
        let di_file = if file_path.is_empty() {
            di.default_file
        } else if let Some(&f) = di.files.get(file_path) {
            f
        } else {
            let p = std::path::Path::new(file_path);
            let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or(file_path);
            let dname = p.parent().and_then(|s| s.to_str()).unwrap_or(".");
            let f = di.builder.create_file(fname, if dname.is_empty() { "." } else { dname });
            di.files.insert(file_path.to_string(), f);
            f
        };
        let sp = di.builder.create_function(
            di_file.as_debug_info_scope(),
            name,
            None,
            di_file,
            line.max(1),
            di.subroutine_ty,
            false,
            true,
            line.max(1),
            inkwell::debug_info::DIFlags::ZERO,
            false,
        );
        llvm_fn.set_subprogram(sp);
        let scope = sp.as_debug_info_scope();
        let prev = di.current_scope.replace(scope);
        let loc = di.builder.create_debug_location(self.context, line.max(1), col.max(1), scope, None);
        self.builder.set_current_debug_location(loc);
        prev
    }

    pub(super) fn exit_debug_function(
        &mut self,
        prev_scope: Option<inkwell::debug_info::DIScope<'ctx>>,
    ) {
        if let Some(di) = self.debug_info.as_mut() {
            di.current_scope = prev_scope;
            self.builder.unset_current_debug_location();
        }
    }

    pub(super) fn set_debug_location(&mut self, span: &Span) -> Option<inkwell::debug_info::DILocation<'ctx>> {
        let di = self.debug_info.as_ref()?;
        let scope = di.current_scope?;
        let prev = self.builder.get_current_debug_location();
        let loc = di.builder.create_debug_location(
            self.context,
            (span.line as u32).max(1),
            (span.col as u32).max(1),
            scope,
            None,
        );
        self.builder.set_current_debug_location(loc);
        prev
    }

    pub(super) fn restore_debug_location(&self, prev: Option<inkwell::debug_info::DILocation<'ctx>>) {
        if self.debug_info.is_some() {
            if let Some(loc) = prev {
                self.builder.set_current_debug_location(loc);
            } else {
                self.builder.unset_current_debug_location();
            }
        }
    }

    pub(super) fn finalize_debug_info(&mut self) {
        if let Some(di) = self.debug_info.as_mut() {
            di.builder.finalize();
        }
    }

    pub(super) fn codegen_const_binding(&mut self, expr: &Expression) -> Result<Binding<'ctx>, String> {
        match expr {
            Expression::Spanned { expression, .. } => self.codegen_const_binding(expression),
            Expression::Integer(_)
            | Expression::String(_)
            | Expression::Symbol(_) => self.codegen_expression(expr),
            Expression::Identifier(name) => {
                if let Some(b) = self.const_values.get(name) {
                    return Ok(b.clone());
                }
                if let Some(func) = self.functions.get(name).copied() {
                    let sig = self
                        .function_signatures
                        .get(name)
                        .cloned()
                        .ok_or_else(|| format!("missing signature for '{}'", name))?;
                    return Ok(Binding::Function {
                        value: func,
                        signature: sig,
                    });
                }
                self.codegen_expression(expr)
            }
            Expression::AddressOf { expression, is_mut } => {
                if !is_mut {
                    if let Expression::Identifier(name) = unspanned_expression(expression) {
                        if let Some(func) = self.functions.get(name).copied() {
                            let sig = self
                                .function_signatures
                                .get(name)
                                .cloned()
                                .ok_or_else(|| format!("missing signature for '{}'", name))?;
                            let fn_ty = Type::Function {
                                captured: sig.captured,
                                parameters: sig.parameters.into_iter().map(|p| p.ty).collect(),
                                return_type: sig.return_type,
                                is_variadic: sig.is_variadic,
                            };
                            return Ok(Binding::Pointer {
                                ty: Type::Pointer {
                                    element: Box::new(fn_ty),
                                    is_mut: false,
                                },
                                value: func.as_global_value().as_pointer_value(),
                            });
                        }
                        if let Some(gv) = self.global_vars.get(name).cloned() {
                            return Ok(Binding::Pointer {
                                ty: Type::Pointer {
                                    element: Box::new(gv.ty),
                                    is_mut: false,
                                },
                                value: gv.pointer,
                            });
                        }
                    }
                }
                Err("constant address-of requires a function or constant identifier".to_string())
            }
            Expression::Struct(fields) => {
                let mut struct_fields = Vec::with_capacity(fields.len());
                let mut field_vals = Vec::with_capacity(fields.len());
                for (i, f) in fields.iter().enumerate() {
                    let b = self.codegen_const_binding(&f.value)?;
                    let fty = self.binding_type(&b)?;
                    let fval = self.binding_basic_value(&b)?;
                    let fname = f.name.clone().unwrap_or_else(|| format!("_{}", i));
                    struct_fields.push(crate::syntax::StructFieldType { name: fname, ty: fty });
                    field_vals.push(fval);
                }
                let st = Type::Struct(struct_fields);
                let llvm_st = self.llvm_type(&st)?.into_struct_type();
                Ok(Binding::Struct {
                    ty: st,
                    value: llvm_st.const_named_struct(&field_vals),
                    storage: None,
                })
            }
            Expression::Tuple(elems) => {
                let mut elem_tys = Vec::with_capacity(elems.len());
                let mut elem_vals = Vec::with_capacity(elems.len());
                for e in elems {
                    let b = self.codegen_const_binding(e)?;
                    elem_tys.push(self.binding_type(&b)?);
                    elem_vals.push(self.binding_basic_value(&b)?);
                }
                let tt = Type::Tuple(elem_tys);
                let llvm_tt = self.llvm_type(&tt)?.into_struct_type();
                Ok(Binding::Struct {
                    ty: tt,
                    value: llvm_tt.const_named_struct(&elem_vals),
                    storage: None,
                })
            }
            Expression::Array(elems) => {
                if elems.is_empty() {
                    let ty = Type::Array {
                        element: Box::new(Type::S32),
                        size: 0,
                    };
                    let arr = self.context.i32_type().const_array(&[]);
                    return Ok(Binding::Array {
                        ty,
                        value: arr,
                        storage: None,
                    });
                }
                let mut bindings = Vec::with_capacity(elems.len());
                for e in elems {
                    bindings.push(self.codegen_const_binding(e)?);
                }
                let elem_ty = self.binding_type(&bindings[0])?;
                let elem_llvm_ty = self.llvm_type(&elem_ty)?;
                let mut vals = Vec::with_capacity(bindings.len());
                for b in &bindings {
                    vals.push(self.binding_basic_value(b)?);
                }
                let arr_val = self.build_const_array_from_basic(elem_llvm_ty, &vals)?;
                Ok(Binding::Array {
                    ty: Type::Array {
                        element: Box::new(elem_ty),
                        size: vals.len(),
                    },
                    value: arr_val,
                    storage: None,
                })
            }
            Expression::Cast { expression, ty, .. } => {
                let resolved_target = self.resolve_alias_root(ty)?;
                if let Expression::Array(elems) = unspanned_expression(expression) {
                    if self.is_slice_type(&resolved_target)? {
                        let slice_elem_ty = self.slice_element_type(&resolved_target)?;
                        let elem_llvm_ty = self.llvm_type(&slice_elem_ty)?;
                        let mut vals = Vec::with_capacity(elems.len());
                        for e in elems {
                            let b = self.codegen_const_binding(e)?;
                            let b = self.codegen_const_cast(b, &slice_elem_ty)?;
                            vals.push(self.binding_basic_value(&b)?);
                        }
                        let arr_val = self.build_const_array_from_basic(elem_llvm_ty, &vals)?;
                        let inner = Binding::Array {
                            ty: Type::Array {
                                element: Box::new(slice_elem_ty),
                                size: vals.len(),
                            },
                            value: arr_val,
                            storage: None,
                        };
                        return self.codegen_const_cast(inner, ty);
                    }
                }
                if let Expression::Integer(val) = unspanned_expression(expression) {
                    if Checker::is_integer_type(&resolved_target) {
                        let int_ty = self.llvm_type(&resolved_target)?.into_int_type();
                        let is_signed = self.is_signed(&resolved_target);
                        return Ok(Binding::Integer {
                            ty: ty.clone(),
                            value: int_ty.const_int(*val as u64, is_signed),
                        });
                    }
                }
                let inner = self.codegen_const_binding(expression)?;
                self.codegen_const_cast(inner, ty)
            }
            _ => self.codegen_expression(expr),
        }
    }

    pub(super) fn build_const_array_from_basic(
        &self,
        elem_ty: BasicTypeEnum<'ctx>,
        vals: &[BasicValueEnum<'ctx>],
    ) -> Result<inkwell::values::ArrayValue<'ctx>, String> {
        match elem_ty {
            BasicTypeEnum::IntType(t) => {
                let v: Vec<_> = vals.iter().map(|x| x.into_int_value()).collect();
                Ok(t.const_array(&v))
            }
            BasicTypeEnum::PointerType(t) => {
                let v: Vec<_> = vals.iter().map(|x| x.into_pointer_value()).collect();
                Ok(t.const_array(&v))
            }
            BasicTypeEnum::StructType(t) => {
                let v: Vec<_> = vals.iter().map(|x| x.into_struct_value()).collect();
                Ok(t.const_array(&v))
            }
            BasicTypeEnum::ArrayType(t) => {
                let v: Vec<_> = vals.iter().map(|x| x.into_array_value()).collect();
                Ok(t.const_array(&v))
            }
            BasicTypeEnum::FloatType(t) => {
                let v: Vec<_> = vals.iter().map(|x| x.into_float_value()).collect();
                Ok(t.const_array(&v))
            }
            _ => Err("unsupported constant array element type".to_string()),
        }
    }

    pub(super) fn codegen_const_cast(
        &mut self,
        inner: Binding<'ctx>,
        target: &Type,
    ) -> Result<Binding<'ctx>, String> {
        let resolved_target = self.resolve_alias_root(target)?;
        let source_ty = self.binding_type(&inner)?;
        let resolved_source = self.resolve_alias_root(&source_ty)?;

        if resolved_source == resolved_target {
            return Ok(inner);
        }

        if matches!(&resolved_target, Type::Union(_)) {
            return self.coerce_to_type(inner, target);
        }

        // Array -> Slice
        if let Type::Array { size, .. } = &resolved_source {
            if self.is_slice_type(&resolved_target)? {
                let arr_val = match inner {
                    Binding::Array { value, .. } => value,
                    _ => self.binding_basic_value(&inner)?.into_array_value(),
                };
                let arr_ty = arr_val.get_type();
                let slice_llvm_ty = self.llvm_type(&resolved_target)?.into_struct_type();
                let len_val = self.ptr_sized_int_type().const_int(*size as u64, false);
                let name = format!("hart_const_slice_{}", self.string_counter);
                self.string_counter += 1;
                let global = self
                    .module
                    .add_global(arr_ty, Some(AddressSpace::default()), &name);
                global.set_linkage(inkwell::module::Linkage::Internal);
                global.set_constant(true);
                global.set_unnamed_addr(true);
                global.set_initializer(&arr_val);
                let slice_val = slice_llvm_ty
                    .const_named_struct(&[global.as_pointer_value().into(), len_val.into()]);
                return Ok(Binding::Struct {
                    ty: target.clone(),
                    value: slice_val,
                    storage: None,
                });
            }
        }

        // Struct -> Struct (positional / field coercion)
        if let (Type::Struct(src_fields), Type::Struct(target_fields)) =
            (resolved_source.clone(), resolved_target.clone())
        {
            if src_fields.len() == target_fields.len() {
                let src_val = self.binding_basic_value(&inner)?.into_struct_value();
                let target_llvm_ty = self.llvm_type(&resolved_target)?.into_struct_type();
                let mut vals = Vec::with_capacity(target_fields.len());
                for (i, (sf, tf)) in src_fields.iter().zip(target_fields.iter()).enumerate() {
                    let fv = match src_val.get_field_at_index(i as u32) {
                        Some(v) => v,
                        None => self.zero_value(&sf.ty)?,
                    };
                    let field_binding = self.binding_from_basic_value(&sf.ty, fv)?;
                    let casted_binding = self.codegen_const_cast(field_binding, &tf.ty)?;
                    vals.push(self.binding_basic_value(&casted_binding)?);
                }
                return Ok(Binding::Struct {
                    ty: target.clone(),
                    value: target_llvm_ty.const_named_struct(&vals),
                    storage: None,
                });
            }
        }

        // Pointer <-> Pointer or Function -> Function
        if matches!(&resolved_target, Type::Pointer { .. }) {
            let val = self.binding_basic_value(&inner)?;
            let ptr_ty = self.context.ptr_type(AddressSpace::default());
            let ptr_val = match val {
                BasicValueEnum::PointerValue(p) => p,
                BasicValueEnum::IntValue(i) => i.const_to_pointer(ptr_ty),
                _ => return Err("invalid constant pointer cast".to_string()),
            };
            return Ok(Binding::Pointer {
                ty: target.clone(),
                value: ptr_val,
            });
        }

        if matches!(&resolved_target, Type::Function { .. }) {
            if let Binding::Function { value, signature } = inner {
                return Ok(Binding::Function { value, signature });
            }
        }

        // Int -> Int or Pointer -> Int
        if matches!(
            &resolved_target,
            Type::S8
                | Type::S16
                | Type::S32
                | Type::S64
                | Type::U8
                | Type::U16
                | Type::U32
                | Type::U64
                | Type::USize
                | Type::SSize
        ) {
            let dst_ty = self.llvm_type(&resolved_target)?.into_int_type();
            let val = match self.binding_basic_value(&inner)? {
                BasicValueEnum::IntValue(iv) => {
                    if iv.get_type().get_bit_width() == dst_ty.get_bit_width() {
                        iv
                    } else {
                        let is_signed = self.is_signed(&resolved_target);
                        let raw = if is_signed {
                            iv.get_sign_extended_constant().unwrap_or(0) as u64
                        } else {
                            iv.get_zero_extended_constant().unwrap_or(0)
                        };
                        dst_ty.const_int(raw, is_signed)
                    }
                }
                BasicValueEnum::PointerValue(pv) => pv.const_to_int(dst_ty),
                _ => return Err("invalid constant integer cast".to_string()),
            };
            return Ok(Binding::Integer {
                ty: target.clone(),
                value: val,
            });
        }

        Err(format!(
            "unsupported constant cast from {} to {}",
            source_ty, target
        ))
    }
}
