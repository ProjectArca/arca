//! Cranelift native machine-code / object generator (`--backend=cranelift`).

use crate::cranelift_lower::lower_air_function;
use crate::CodeGenerator;
use arca_air::{AirFunction, AirModule, AirValue, RegisterId};
use arca_ast::TypeAnnotation;
use arca_typechecker::{PrimitiveType, Type};
use cranelift_codegen::ir::{types, AbiParam, InstBuilder, Signature, StackSlot, Value};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, DataId, FuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};
use std::collections::{HashMap, HashSet};

pub(crate) fn cl_type(ty: &Type, ptr_ty: types::Type) -> Option<types::Type> {
    match ty {
        Type::Primitive(PrimitiveType::Void) => None,
        Type::Primitive(PrimitiveType::Bool | PrimitiveType::I8 | PrimitiveType::U8 | PrimitiveType::Char) => Some(types::I8),
        Type::Primitive(PrimitiveType::I16 | PrimitiveType::U16) => Some(types::I16),
        Type::Primitive(PrimitiveType::I32 | PrimitiveType::U32) => Some(types::I32),
        Type::Primitive(PrimitiveType::F32) => Some(types::F32),
        Type::Primitive(PrimitiveType::F64) => Some(types::F64),
        Type::Primitive(PrimitiveType::I64 | PrimitiveType::U64 | PrimitiveType::String)
        | Type::Fn(_)
        | Type::Reference { .. }
        | Type::Struct { .. }
        | Type::ErrorUnion(_) => Some(ptr_ty),
        _ => Some(types::I64),
    }
}

pub(crate) fn ann_to_cl(ann: &TypeAnnotation, ptr_ty: types::Type) -> Option<types::Type> {
    match ann {
        TypeAnnotation::Named(n) => match n.as_str() {
            "void" => None,
            "bool" | "i8" | "u8" => Some(types::I8),
            "i32" | "u32" => Some(types::I32),
            "f32" => Some(types::F32),
            "f64" => Some(types::F64),
            "i64" | "u64" | "string" | "str" => Some(ptr_ty),
            _ => Some(ptr_ty),
        },
        TypeAnnotation::Fn { .. } => Some(ptr_ty),
        _ => Some(ptr_ty),
    }
}

pub(crate) fn c_sym_for_builtin(fn_name: &str) -> Option<&'static str> {
    match fn_name {
        "__arca_to_string" | "__arca_int_to_str" => Some("arca_int_to_str"),
        "__arca_f64_to_str" => Some("arca_f64_to_str"),
        "__arca_bool_to_str" => Some("arca_bool_to_str"),
        "__arca_parse_int" => Some("arca_parse_int"),
        "__arca_parse_i64" => Some("arca_parse_i64"),
        "__arca_starts_with" | "starts_with" => Some("arca_starts_with"),
        "__arca_str_trim" => Some("arca_str_trim"),
        "__arca_str_contains" => Some("arca_str_contains"),
        "__arca_len" | "len" => Some("arca_str_len"),
        "Instant.now" | "Instant_now" | "now" => Some("arca_time_ns"),
        "unix_ms" | "arca_unix_ms" => Some("arca_unix_ms"),
        "sleep" => Some("arca_sleep_ms"),
        "info" | "warn" | "error" | "debug" => Some("arca_print_string"),
        _ => None,
    }
}

pub(crate) struct FnLowerCtx<'a> {
    pub(crate) module: &'a mut ObjectModule,
    pub(crate) ptr_ty: types::Type,
    pub(crate) func_ids: &'a HashMap<String, FuncId>,
    pub(crate) ext_funcs: &'a mut HashMap<String, FuncId>,
    pub(crate) str_lits: &'a mut HashMap<String, DataId>,
    pub(crate) extern_sigs: &'a HashMap<String, (Vec<TypeAnnotation>, Option<TypeAnnotation>)>,
    pub(crate) fn_sigs: &'a HashMap<String, Signature>,
    pub(crate) fn_ret_types: &'a HashMap<String, Type>,
    pub(crate) vars: HashMap<RegisterId, (Variable, types::Type)>,
    pub(crate) slots: HashMap<RegisterId, (StackSlot, types::Type)>,
    pub(crate) str_regs: HashSet<RegisterId>,
    pub(crate) float_regs: HashSet<RegisterId>,
    pub(crate) i32_regs: HashSet<RegisterId>,
    pub(crate) struct_fields_map: HashMap<RegisterId, Vec<(String, usize, types::Type)>>,
    pub(crate) struct_defs: &'a HashMap<String, Vec<(String, TypeAnnotation)>>,
}

impl<'a> FnLowerCtx<'a> {
    pub(crate) fn get_or_declare_var(&mut self, builder: &mut FunctionBuilder, reg: RegisterId, ty: types::Type) -> Variable {
        if let Some((v, _)) = self.vars.get(&reg) {
            return *v;
        }
        let v = builder.declare_var(ty);
        self.vars.insert(reg, (v, ty));
        v
    }

    pub(crate) fn set_reg(&mut self, builder: &mut FunctionBuilder, reg: RegisterId, val: Value, val_ty: types::Type) {
        let var = self.get_or_declare_var(builder, reg, val_ty);
        let target_ty = self.vars[&reg].1;
        let coerced = self.coerce(builder, val, val_ty, target_ty);
        builder.def_var(var, coerced);
    }

    pub(crate) fn coerce(&self, builder: &mut FunctionBuilder, val: Value, from: types::Type, to: types::Type) -> Value {
        if from == to {
            return val;
        }
        if from.is_int() && to.is_int() {
            if from.bits() < to.bits() {
                return if from == types::I8 {
                    builder.ins().uextend(to, val)
                } else {
                    builder.ins().sextend(to, val)
                };
            }
            return builder.ins().ireduce(to, val);
        }
        if from == types::F64 && to.is_int() {
            return builder.ins().fcvt_to_sint(to, val);
        }
        if from.is_int() && to == types::F64 {
            return builder.ins().fcvt_from_sint(to, val);
        }
        val
    }

    pub(crate) fn val_type(&self, val: &AirValue) -> types::Type {
        match val {
            AirValue::ConstInt(_) => types::I64,
            AirValue::ConstFloat(_) => types::F64,
            AirValue::ConstBool(_) => types::I8,
            AirValue::ConstString(_) | AirValue::FnRef(_) => self.ptr_ty,
            AirValue::Register(r) => {
                if let Some((_, t)) = self.vars.get(r) {
                    *t
                } else if self.float_regs.contains(r) {
                    types::F64
                } else if self.i32_regs.contains(r) {
                    types::I32
                } else {
                    types::I64
                }
            }
        }
    }

    pub(crate) fn is_str_val(&self, val: &AirValue) -> bool {
        match val {
            AirValue::ConstString(_) => true,
            AirValue::Register(r) => self.str_regs.contains(r),
            _ => false,
        }
    }

    fn intern_string(&mut self, builder: &mut FunctionBuilder, s: &str) -> Result<Value, String> {
        let data_id = if let Some(id) = self.str_lits.get(s) {
            *id
        } else {
            let sym = format!("__cl_str_{}", self.str_lits.len());
            let mut bytes = s.as_bytes().to_vec();
            bytes.push(0);
            let mut desc = DataDescription::new();
            desc.define(bytes.into_boxed_slice());
            let id = self.module.declare_data(&sym, Linkage::Local, false, false).map_err(|e| e.to_string())?;
            self.module.define_data(id, &desc).map_err(|e| e.to_string())?;
            self.str_lits.insert(s.to_string(), id);
            id
        };
        let gv = self.module.declare_data_in_func(data_id, builder.func);
        Ok(builder.ins().symbol_value(self.ptr_ty, gv))
    }

    pub(crate) fn lower_val(&mut self, builder: &mut FunctionBuilder, val: &AirValue) -> Result<(Value, types::Type), String> {
        match val {
            AirValue::ConstInt(i) => Ok((builder.ins().iconst(types::I64, *i), types::I64)),
            AirValue::ConstFloat(f) => Ok((builder.ins().f64const(*f), types::F64)),
            AirValue::ConstBool(b) => Ok((builder.ins().iconst(types::I8, if *b { 1 } else { 0 }), types::I8)),
            AirValue::ConstString(s) => Ok((self.intern_string(builder, s)?, self.ptr_ty)),
            AirValue::FnRef(name) => {
                let fid = if let Some(id) = self.func_ids.get(name) {
                    *id
                } else {
                    let sym = name.replace('.', "_");
                    let sig = self.fn_sigs.get(name).cloned().unwrap_or_else(|| self.module.make_signature());
                    let id = self.module.declare_function(&sym, Linkage::Import, &sig).map_err(|e| e.to_string())?;
                    self.ext_funcs.insert(name.clone(), id);
                    id
                };
                let fref = self.module.declare_func_in_func(fid, builder.func);
                Ok((builder.ins().func_addr(self.ptr_ty, fref), self.ptr_ty))
            }
            AirValue::Register(r) => {
                if let Some((var, ty)) = self.vars.get(r).copied() {
                    Ok((builder.use_var(var), ty))
                } else if let Some((slot, _)) = self.slots.get(r).copied() {
                    Ok((builder.ins().stack_addr(self.ptr_ty, slot, 0), self.ptr_ty))
                } else {
                    let var = self.get_or_declare_var(builder, *r, types::I64);
                    Ok((builder.use_var(var), types::I64))
                }
            }
        }
    }

    pub(crate) fn call_c_import(&mut self, builder: &mut FunctionBuilder, c_name: &str, params: &[types::Type], ret: Option<types::Type>, args: &[Value]) -> Result<Option<Value>, String> {
        let fid = if let Some(id) = self.ext_funcs.get(c_name) {
            *id
        } else {
            let mut sig = self.module.make_signature();
            for p in params {
                sig.params.push(AbiParam::new(*p));
            }
            if let Some(r) = ret {
                sig.returns.push(AbiParam::new(r));
            }
            let id = self.module.declare_function(c_name, Linkage::Import, &sig).map_err(|e| e.to_string())?;
            self.ext_funcs.insert(c_name.to_string(), id);
            id
        };
        let fref = self.module.declare_func_in_func(fid, builder.func);
        let call = builder.ins().call(fref, args);
        Ok(builder.inst_results(call).first().copied())
    }
}

impl CodeGenerator {
    /// Lower an `AirModule` directly to a host native object (`.o`) via Cranelift.
    pub fn generate_cranelift_object(&mut self, module: &AirModule) -> Result<Vec<u8>, String> {
        let mut flag_builder = settings::builder();
        flag_builder.set("opt_level", "speed").map_err(|e| e.to_string())?;
        flag_builder.set("is_pic", "true").map_err(|e| e.to_string())?;
        let isa_builder = cranelift_native::builder().map_err(|e| e.to_string())?;
        let isa = isa_builder.finish(settings::Flags::new(flag_builder)).map_err(|e| e.to_string())?;
        let ptr_ty = isa.pointer_type();

        let obj_name = if module.name.is_empty() { "arca_mod" } else { module.name.as_str() };
        let obj_builder = ObjectBuilder::new(isa, obj_name, cranelift_module::default_libcall_names())
            .map_err(|e| e.to_string())?;
        let mut obj_mod = ObjectModule::new(obj_builder);

        let mut fn_names: Vec<String> = module.functions.keys().cloned().collect();
        fn_names.sort();

        let mut func_ids: HashMap<String, FuncId> = HashMap::new();
        let mut fn_sigs: HashMap<String, Signature> = HashMap::new();
        let mut fn_ret_types: HashMap<String, Type> = HashMap::new();
        for name in &fn_names {
            let f = &module.functions[name];
            fn_ret_types.insert(name.clone(), f.return_type.clone());
            let mut sig = obj_mod.make_signature();
            for (_, pty) in &f.params {
                sig.params.push(AbiParam::new(cl_type(pty, ptr_ty).unwrap_or(types::I64)));
            }
            if let Some(rt) = cl_type(&f.return_type, ptr_ty) {
                sig.returns.push(AbiParam::new(rt));
            }
            let sym = if name == "main" { "arca_main".to_string() } else { name.replace('.', "_") };
            let linkage = if name == "main" { Linkage::Local } else { Linkage::Export };
            let fid = obj_mod.declare_function(&sym, linkage, &sig).map_err(|e| e.to_string())?;
            func_ids.insert(name.clone(), fid);
            fn_sigs.insert(name.clone(), sig);
        }

        let frontend_cfg = obj_mod.isa().frontend_config();
        let mut ext_funcs: HashMap<String, FuncId> = HashMap::new();
        let mut str_lits: HashMap<String, DataId> = HashMap::new();
        let mut fb_ctx = FunctionBuilderContext::new();

        for name in &fn_names {
            let air_fn = &module.functions[name];
            let fid = func_ids[name];
            let mut ctx = obj_mod.make_context();
            ctx.func.signature = fn_sigs[name].clone();

            {
                let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fb_ctx);
                let mut lctx = FnLowerCtx {
                    module: &mut obj_mod,
                    ptr_ty,
                    func_ids: &func_ids,
                    ext_funcs: &mut ext_funcs,
                    str_lits: &mut str_lits,
                    extern_sigs: &self.extern_sigs,
                    fn_sigs: &fn_sigs,
                    fn_ret_types: &fn_ret_types,
                    vars: HashMap::new(),
                    slots: HashMap::new(),
                    str_regs: HashSet::new(),
                    float_regs: HashSet::new(),
                    i32_regs: HashSet::new(),
                    struct_fields_map: HashMap::new(),
                    struct_defs: &self.struct_defs,
                };
                lower_air_function(&mut builder, air_fn, &mut lctx)?;
                builder.seal_all_blocks();
                builder.finalize(frontend_cfg);
            }
            obj_mod.define_function(fid, &mut ctx).map_err(|e| e.to_string())?;
            obj_mod.clear_context(&mut ctx);
        }

        if let Some(arca_main_id) = func_ids.get("main").copied() {
            emit_c_main_wrapper(&mut obj_mod, &mut fb_ctx, ptr_ty, frontend_cfg, arca_main_id, &module.functions["main"], &mut ext_funcs)?;
        }

        let product = obj_mod.finish();
        product.emit().map_err(|e| e.to_string())
    }
}

fn emit_c_main_wrapper(
    obj_mod: &mut ObjectModule,
    fb_ctx: &mut FunctionBuilderContext,
    ptr_ty: types::Type,
    frontend_cfg: cranelift_codegen::isa::TargetFrontendConfig,
    arca_main_id: FuncId,
    main_fn: &AirFunction,
    ext_funcs: &mut HashMap<String, FuncId>,
) -> Result<(), String> {
    let mut main_sig = obj_mod.make_signature();
    main_sig.params.push(AbiParam::new(types::I32));
    main_sig.params.push(AbiParam::new(ptr_ty));
    main_sig.returns.push(AbiParam::new(types::I32));
    let main_id = obj_mod.declare_function("main", Linkage::Export, &main_sig).map_err(|e| e.to_string())?;

    let mut set_args_sig = obj_mod.make_signature();
    set_args_sig.params.push(AbiParam::new(types::I32));
    set_args_sig.params.push(AbiParam::new(ptr_ty));
    let set_args_id = if let Some(id) = ext_funcs.get("arca_set_args") {
        *id
    } else {
        obj_mod.declare_function("arca_set_args", Linkage::Import, &set_args_sig).map_err(|e| e.to_string())?
    };

    let mut ctx = obj_mod.make_context();
    ctx.func.signature = main_sig;
    {
        let mut builder = FunctionBuilder::new(&mut ctx.func, fb_ctx);
        let bb = builder.create_block();
        builder.append_block_params_for_function_params(bb);
        builder.switch_to_block(bb);
        builder.seal_block(bb);
        let argc = builder.block_params(bb)[0];
        let argv = builder.block_params(bb)[1];
        let sa_ref = obj_mod.declare_func_in_func(set_args_id, builder.func);
        builder.ins().call(sa_ref, &[argc, argv]);

        let am_ref = obj_mod.declare_func_in_func(arca_main_id, builder.func);
        let call = builder.ins().call(am_ref, &[]);
        let exit_val = if let Some(r) = builder.inst_results(call).first().copied() {
            match main_fn.return_type {
                Type::Primitive(PrimitiveType::I32 | PrimitiveType::U32) => r,
                Type::Primitive(PrimitiveType::I64 | PrimitiveType::U64) => builder.ins().ireduce(types::I32, r),
                _ => builder.ins().iconst(types::I32, 0),
            }
        } else {
            builder.ins().iconst(types::I32, 0)
        };
        builder.ins().return_(&[exit_val]);
        builder.finalize(frontend_cfg);
    }
    obj_mod.define_function(main_id, &mut ctx).map_err(|e| e.to_string())?;
    obj_mod.clear_context(&mut ctx);
    Ok(())
}
