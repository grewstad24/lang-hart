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

pub struct Codegen<'ctx> {
    pub(super) context: &'ctx Context,
    pub(super) module: Module<'ctx>,
    pub(super) builder: Builder<'ctx>,
    pub(super) target_data: TargetData,

    pub(super) local_scopes: Vec<HashMap<String, LocalVar<'ctx>>>,
    pub(super) scope_stack_ptrs: Vec<PointerValue<'ctx>>,
    pub(super) global_vars: HashMap<String, GlobalVar<'ctx>>,
    pub(super) pending_global_records: Vec<(String, Expression)>,
    pub(super) pending_global_record_ptrs: Vec<(
        PointerValue<'ctx>,
        Expression,
        HashMap<String, FunctionValue<'ctx>>,
        HashMap<String, Signature>,
        HashMap<String, Type>,
        HashMap<String, (Option<String>, String)>,
    )>,
    pub(super) extern_functions: HashMap<String, (String, Signature)>,
    pub(super) functions: HashMap<String, FunctionValue<'ctx>>,
    pub(super) function_signatures: HashMap<String, Signature>,
    pub(super) exported_functions: HashMap<String, HashMap<String, (FunctionValue<'ctx>, Signature)>>,
    pub(super) exported_globals: HashMap<String, HashMap<String, GlobalVar<'ctx>>>,
    pub(super) current_symbol_origins: HashMap<String, (Option<String>, String)>,
    pub(super) type_aliases: HashMap<String, Type>,
    pub(super) type_info_globals: HashMap<String, PointerValue<'ctx>>,
    pub(super) current_function_return_type: Option<Type>,
    pub(super) loop_stack: Vec<LoopContext<'ctx>>,
    pub(super) block_stack: Vec<BlockContext<'ctx>>,
    pub(super) defer_stack: Vec<Vec<Expression>>,

    pub(super) current_context_ptr: Option<PointerValue<'ctx>>,
    pub(super) context_is_local: bool,
    pub(super) current_caller_source_location: Option<BasicValueEnum<'ctx>>,
    pub(super) current_span: Option<Span>,

    pub(super) string_counter: usize,
    pub(super) branch_counter: usize,
    pub(super) cast_self_source: Option<Type>,
    pub(super) cast_self_target: Option<Type>,
}

impl<'ctx> Codegen<'ctx> {
    pub fn new(context: &'ctx Context, module_name: &str, target_machine: &TargetMachine) -> Self {
        let module = context.create_module(module_name);
        let target_data = target_machine.get_target_data();
        module.set_triple(&target_machine.get_triple());
        module.set_data_layout(&target_data.get_data_layout());

        Self {
            context,
            module,
            builder: context.create_builder(),
            target_data,
            local_scopes: Vec::new(),
            scope_stack_ptrs: Vec::new(),
            global_vars: HashMap::new(),
            pending_global_records: Vec::new(),
            pending_global_record_ptrs: Vec::new(),
            extern_functions: HashMap::new(),
            functions: HashMap::new(),
            function_signatures: HashMap::new(),
            exported_functions: HashMap::new(),
            exported_globals: HashMap::new(),
            current_symbol_origins: HashMap::new(),
            type_aliases: HashMap::new(),
            type_info_globals: HashMap::new(),
            current_function_return_type: None,
            loop_stack: Vec::new(),
            block_stack: Vec::new(),
            defer_stack: Vec::new(),
            current_context_ptr: None,
            context_is_local: false,
            current_caller_source_location: None,
            current_span: None,
            string_counter: 0,
            branch_counter: 0,
            cast_self_source: None,
            cast_self_target: None,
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

    pub(super) fn ensure_context_is_local(&mut self) -> Result<PointerValue<'ctx>, String> {
        let current_ptr = self
            .current_context_ptr
            .ok_or_else(|| "missing @ctx".to_string())?;
        if self.context_is_local {
            return Ok(current_ptr);
        }

        let ctx_ty = Checker::context_type();
        let llvm_ctx_ty = self.llvm_type(&ctx_ty)?;
        let current_fn = self
            .builder
            .get_insert_block()
            .and_then(|bb| bb.get_parent())
            .ok_or_else(|| "cannot locate current function for COW context".to_string())?;
        let local_alloca =
            self.create_entry_block_alloca(current_fn, llvm_ctx_ty, "__cow_ctx_storage")?;

        let loaded = self
            .builder
            .build_load(llvm_ctx_ty, current_ptr, "cow_ctx_load")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_store(local_alloca, loaded)
            .map_err(|e| e.to_string())?;

        self.current_context_ptr = Some(local_alloca);
        self.context_is_local = true;
        Ok(local_alloca)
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
            if fields.len() == 3 && fields[0].name == "ptr" && fields[2].name == "info" {
                let f0 = self.resolve_alias_root(&fields[0].ty)?;
                if matches!(f0, Type::Pointer { element, .. } if **element == Type::Opaque) {
                    return Ok(Checker::generic_type());
                }
            }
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
            StructFieldType {
                name: "info".to_string(),
                ty: Type::Pointer {
                    element: Box::new(Type::Alias("TypeInfo".to_string())),
                    is_mut: false,
                },
            },
        ]);
        let slice_llvm_ty = self.slice_type();
        let len_val = self.ptr_sized_int_type().const_int(size as u64, false);
        let opaque_ptr_ty = self.context.ptr_type(AddressSpace::default());
        let data_ptr = self.builder.build_pointer_cast(first_elem_ptr, opaque_ptr_ty, "slice_erased_ptr")
            .map_err(|error| error.to_string())?;
        let info_ptr = self.type_info_pointer(&elem_ty)?;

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
        slice_val = self.builder
            .build_insert_value(slice_val, info_ptr, 2, "slice_info")
            .map_err(|error| error.to_string())?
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
                    if *external.signature.return_type == Type::Never {
                        let attr_id =
                            inkwell::attributes::Attribute::get_named_enum_kind_id("noreturn");
                        let attr = self.context.create_enum_attribute(attr_id, 0);
                        func.add_attribute(inkwell::attributes::AttributeLoc::Function, attr);
                    }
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
                    if *sig.return_type == Type::Never {
                        let attr_id =
                            inkwell::attributes::Attribute::get_named_enum_kind_id("noreturn");
                        let attr = self.context.create_enum_attribute(attr_id, 0);
                        f.add_attribute(inkwell::attributes::AttributeLoc::Function, attr);
                    }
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

            let mut mod_pending_records = HashSet::new();
            for def in &m.definitions {
                if def.name == "Main" || def.signature.is_some() {
                    continue;
                }
                let record_cast_ty = match unspanned_expression(&def.value) {
                    Expression::Cast { ty, .. } if self.is_record_type(ty).unwrap_or(false) => {
                        Some(ty.clone())
                    }
                    _ => None,
                };
                let is_record = record_cast_ty.is_some();
                let is_typed_struct_const = !is_record
                    && def.const_type.is_some()
                    && matches!(
                        unspanned_expression(&def.value),
                        Expression::Cast { .. } | Expression::Struct(_)
                    );
                if is_record || is_typed_struct_const {
                    let raw_ty = if let Some(rec_ty) = record_cast_ty {
                        rec_ty
                    } else {
                        def.const_type.clone().unwrap()
                    };
                    let ty = self.resolve_alias_root(&raw_ty)?.clone();
                    let llvm_type = self.llvm_type(&ty)?;
                    let global_name = if is_record {
                        format!("hart.record.{}", def.name)
                    } else {
                        format!("hart.const.{}", def.name)
                    };
                    let global =
                        self.module
                            .add_global(llvm_type, Some(AddressSpace::default()), &global_name);
                    global.set_linkage(inkwell::module::Linkage::Internal);
                    global.set_initializer(&self.zero_value(&ty)?);
                    let gv = GlobalVar {
                        ty,
                        pointer: global.as_pointer_value(),
                    };
                    self.global_vars.insert(def.name.clone(), gv.clone());
                    if def.is_pub {
                        if let Some(mod_name) = &m.name {
                            self.exported_globals
                                .entry(mod_name.clone())
                                .or_default()
                                .insert(def.name.clone(), gv);
                        }
                    }
                    self.pending_global_record_ptrs.push((
                        global.as_pointer_value(),
                        def.value.clone(),
                        state.functions.clone(),
                        state.function_signatures.clone(),
                        state.type_aliases.clone(),
                        m.symbol_origins.clone(),
                    ));
                    mod_pending_records.insert(def.name.clone());
                }
            }

            for def in &m.definitions {
                if def.name == "Main"
                    || def.signature.is_some()
                    || mod_pending_records.contains(&def.name)
                {
                    continue;
                }
                let binding = self.codegen_expression(&def.value)?;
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

                let init_val = match self.binding_basic_value(&binding) {
                    Ok(val) => val,
                    Err(_) => self.zero_value(&ty)?,
                };
                global.set_initializer(&init_val);

                let gv = GlobalVar {
                    ty,
                    pointer: global.as_pointer_value(),
                };
                self.global_vars.insert(def.name.clone(), gv.clone());
                if def.is_pub {
                    if let Some(mod_name) = &m.name {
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
            let sig = self.function_signatures.get(name).cloned();
            return Some((f, sig));
        }
        None
    }

    pub(super) fn resolve_global(&self, name: &str) -> Option<&GlobalVar<'ctx>> {
        if let Some(gv) = self.global_vars.get(name) {
            return Some(gv);
        }
        if let Some((target_mod, orig_name)) = self.current_symbol_origins.get(name) {
            if let Some(mod_name) = target_mod {
                if let Some(exports) = self.exported_globals.get(mod_name) {
                    if let Some(gv) = exports.get(orig_name) {
                        return Some(gv);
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
            if *external.signature.return_type == Type::Never {
                let attr_id = inkwell::attributes::Attribute::get_named_enum_kind_id("noreturn");
                let attr = self.context.create_enum_attribute(attr_id, 0);
                func.add_attribute(inkwell::attributes::AttributeLoc::Function, attr);
            }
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
                if *sig.return_type == Type::Never {
                    let attr_id =
                        inkwell::attributes::Attribute::get_named_enum_kind_id("noreturn");
                    let attr = self.context.create_enum_attribute(attr_id, 0);
                    f.add_attribute(inkwell::attributes::AttributeLoc::Function, attr);
                }
            }
        }

        for def in definitions {
            if def.name == "Main" {
                continue;
            }
            if def.signature.is_none() {
                let record_cast_ty = match unspanned_expression(&def.value) {
                    Expression::Cast { ty, .. } if self.is_record_type(ty).unwrap_or(false) => {
                        Some(ty.clone())
                    }
                    _ => None,
                };
                let is_record = record_cast_ty.is_some();
                let is_typed_struct_const = !is_record
                    && def.const_type.is_some()
                    && matches!(
                        unspanned_expression(&def.value),
                        Expression::Cast { .. } | Expression::Struct(_)
                    );
                if is_record || is_typed_struct_const {
                    let raw_ty = if let Some(rec_ty) = record_cast_ty {
                        rec_ty
                    } else {
                        def.const_type.clone().unwrap()
                    };
                    let ty = self.resolve_alias_root(&raw_ty)?.clone();
                    let llvm_type = self.llvm_type(&ty)?;
                    let global_name = if is_record {
                        format!("hart.record.{}", def.name)
                    } else {
                        format!("hart.const.{}", def.name)
                    };
                    let global =
                        self.module
                            .add_global(llvm_type, Some(AddressSpace::default()), &global_name);
                    global.set_linkage(inkwell::module::Linkage::Internal);
                    global.set_initializer(&self.zero_value(&ty)?);
                    self.global_vars.insert(
                        def.name.clone(),
                        GlobalVar {
                            ty,
                            pointer: global.as_pointer_value(),
                        },
                    );
                    self.pending_global_records
                        .push((def.name.clone(), def.value.clone()));
                }
            }
        }

        for def in definitions {
            if def.name == "Main" {
                continue;
            }
            if self.pending_global_records.iter().any(|(name, _)| name == &def.name) {
                continue;
            }

            if def.signature.is_none() {
                let binding = self.codegen_expression(&def.value)?;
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

                let init_val = match self.binding_basic_value(&binding) {
                    Ok(val) => val,
                    Err(_) => self.zero_value(&ty)?,
                };
                global.set_initializer(&init_val);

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
            if self.pending_global_records.iter().any(|(name, _)| name == &def.name) {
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
            if sig.uses_ctx {
                param_types.push(BasicMetadataTypeEnum::from(
                    self.context.ptr_type(AddressSpace::default()),
                ));
            }
            if sig.uses_caller_location {
                let loc_ty = Checker::source_location_type();
                param_types.push(BasicMetadataTypeEnum::from(self.llvm_type(&loc_ty)?));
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

        let previous_scopes = std::mem::take(&mut self.local_scopes);
        let previous_stack_ptrs = std::mem::take(&mut self.scope_stack_ptrs);
        let previous_defers = std::mem::take(&mut self.defer_stack);
        self.defer_stack.push(Vec::new());
        let previous_context_ptr = self.current_context_ptr;
        let previous_context_is_local = self.context_is_local;
        let previous_caller_source_location = self.current_caller_source_location;
        let previous_return_type = self.current_function_return_type.take();
        if let Some(sig) = signature {
            self.current_function_return_type = Some((*sig.return_type).clone());
        }
        let stack_ptr = self.enter_scope()?;

        let uses_ctx = signature.map(|s| s.uses_ctx).unwrap_or(false);
        let uses_caller_location = signature.map(|s| s.uses_caller_location).unwrap_or(false);
        let mut param_idx = 0u32;

        if uses_ctx {
            let ctx_param = llvm_function
                .get_nth_param(param_idx)
                .ok_or_else(|| format!("missing '@ctx' parameter in '{}'", name))?
                .into_pointer_value();
            self.current_context_ptr = Some(ctx_param);
            self.context_is_local = false;
            param_idx += 1;
        } else {
            let ctx_ty = Checker::context_type();
            let llvm_ctx_ty = self.llvm_type(&ctx_ty)?;
            let ctx_alloca = self
                .builder
                .build_alloca(llvm_ctx_ty, "__ctx_storage")
                .map_err(|e| e.to_string())?;
            self.current_context_ptr = Some(ctx_alloca);
            self.context_is_local = true;
        }

        if uses_caller_location {
            let loc_param = llvm_function
                .get_nth_param(param_idx)
                .ok_or_else(|| format!("missing '@caller_source_location' parameter in '{}'", name))?;
            self.current_caller_source_location = Some(loc_param);
            param_idx += 1;
        } else {
            self.current_caller_source_location = None;
        }

        if let Some(sig) = signature {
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

            self.run_all_defers()?;
            self.exit_scope(stack_ptr)?;

            if ret_ty == Type::Never {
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

        self.defer_stack = previous_defers;
        self.local_scopes = previous_scopes;
        self.scope_stack_ptrs = previous_stack_ptrs;
        self.current_function_return_type = previous_return_type;
        self.current_context_ptr = previous_context_ptr;
        self.context_is_local = previous_context_is_local;
        self.current_caller_source_location = previous_caller_source_location;
        Ok(())
    }

    pub(super) fn codegen_main(&mut self, main_def: &Definition) -> Result<(), String> {
        let i32_type = self.context.i32_type();
        let ptr_type = self.context.ptr_type(AddressSpace::default());
        let function_type = i32_type.fn_type(&[i32_type.into(), ptr_type.into()], false);

        let function = self.module.add_function("main", function_type, None);
        let entry = self.context.append_basic_block(function, "entry");

        self.builder.position_at_end(entry);
        let previous_scopes = std::mem::take(&mut self.local_scopes);
        let previous_stack_ptrs = std::mem::take(&mut self.scope_stack_ptrs);
        let previous_defers = std::mem::take(&mut self.defer_stack);
        self.defer_stack.push(Vec::new());
        let previous_context_ptr = self.current_context_ptr;
        let previous_context_is_local = self.context_is_local;
        let previous_caller_source_location = self.current_caller_source_location;
        self.current_caller_source_location = None;
        let ctx_ty = Checker::context_type();
        let llvm_ctx_ty = self.llvm_type(&ctx_ty)?;
        let ctx_alloca = self
            .builder
            .build_alloca(llvm_ctx_ty, "__ctx_storage")
            .map_err(|e| e.to_string())?;
        self.current_context_ptr = Some(ctx_alloca);
        self.context_is_local = true;
        let previous_return_type = self.current_function_return_type.take();
        if let Some(sig) = &main_def.signature {
            self.current_function_return_type = Some((*sig.return_type).clone());
        } else {
            self.current_function_return_type = Some(Type::S32);
        }
        let stack_ptr = self.enter_scope()?;

        for (ptr, expr, mod_funcs, mod_sigs, mod_aliases, mod_origins) in
            std::mem::take(&mut self.pending_global_record_ptrs)
        {
            let saved_funcs = std::mem::replace(&mut self.functions, mod_funcs);
            let saved_sigs = std::mem::replace(&mut self.function_signatures, mod_sigs);
            let saved_aliases = std::mem::replace(&mut self.type_aliases, mod_aliases);
            let saved_origins = std::mem::replace(&mut self.current_symbol_origins, mod_origins);
            let record = self.codegen_expression(&expr);
            self.functions = saved_funcs;
            self.function_signatures = saved_sigs;
            self.type_aliases = saved_aliases;
            self.current_symbol_origins = saved_origins;
            let record = record?;
            let value = self.binding_basic_value(&record)?;
            self.builder
                .build_store(ptr, value)
                .map_err(|error| error.to_string())?;
        }

        for (name, expr) in std::mem::take(&mut self.pending_global_records) {
            let record = self.codegen_expression(&expr)?;
            let value = self.binding_basic_value(&record)?;
            let global = self
                .global_vars
                .get(&name)
                .ok_or_else(|| format!("missing global record storage for '{}'", name))?;
            self.builder
                .build_store(global.pointer, value)
                .map_err(|error| error.to_string())?;
        }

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

        self.defer_stack = previous_defers;
        self.local_scopes = previous_scopes;
        self.scope_stack_ptrs = previous_stack_ptrs;
        self.current_function_return_type = previous_return_type;
        self.current_context_ptr = previous_context_ptr;
        self.context_is_local = previous_context_is_local;
        self.current_caller_source_location = previous_caller_source_location;
        Ok(())
    }

}
