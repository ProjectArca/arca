//! Cranelift native machine-code / object generator (`--backend=cranelift`).

use crate::CodeGenerator;
use arca_air::{AirFunction, AirInstruction, AirModule, AirTerminator, AirValue, BlockId, RegisterId};
use arca_ast::{BinaryOp, TypeAnnotation};
use arca_typechecker::{PrimitiveType, Type};
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{types, AbiParam, Block, InstBuilder, MemFlagsData, Signature, StackSlot, StackSlotData, StackSlotKind, TrapCode, Value};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, DataId, FuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};
use std::collections::{HashMap, HashSet};

fn cl_type(ty: &Type, ptr_ty: types::Type) -> Option<types::Type> {
    match ty {
        Type::Primitive(PrimitiveType::Void) => None,
        Type::Primitive(PrimitiveType::Bool | PrimitiveType::I8 | PrimitiveType::U8 | PrimitiveType::Char) => Some(types::I8),
        Type::Primitive(PrimitiveType::I16 | PrimitiveType::U16) => Some(types::I16),
        Type::Primitive(PrimitiveType::I32 | PrimitiveType::U32) => Some(types::I32),
        Type::Primitive(PrimitiveType::F32) => Some(types::F32),
        Type::Primitive(PrimitiveType::F64) => Some(types::F64),
        Type::Primitive(PrimitiveType::I64 | PrimitiveType::U64 | PrimitiveType::String)
        | Type::Fn(_)
        | Type::Struct { .. }
        | Type::ErrorUnion(_) => Some(ptr_ty),
        _ => Some(types::I64),
    }
}

fn ann_to_cl(ann: &TypeAnnotation, ptr_ty: types::Type) -> Option<types::Type> {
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

fn c_sym_for_builtin(fn_name: &str) -> Option<&'static str> {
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

struct FnLowerCtx<'a> {
    module: &'a mut ObjectModule,
    ptr_ty: types::Type,
    func_ids: &'a HashMap<String, FuncId>,
    ext_funcs: &'a mut HashMap<String, FuncId>,
    str_lits: &'a mut HashMap<String, DataId>,
    extern_sigs: &'a HashMap<String, (Vec<TypeAnnotation>, Option<TypeAnnotation>)>,
    fn_sigs: &'a HashMap<String, Signature>,
    fn_ret_types: &'a HashMap<String, Type>,
    vars: HashMap<RegisterId, (Variable, types::Type)>,
    slots: HashMap<RegisterId, (StackSlot, types::Type)>,
    str_regs: HashSet<RegisterId>,
    float_regs: HashSet<RegisterId>,
    i32_regs: HashSet<RegisterId>,
    struct_fields_map: HashMap<RegisterId, Vec<(String, usize, types::Type)>>,
    struct_defs: &'a HashMap<String, Vec<(String, TypeAnnotation)>>,
}

impl<'a> FnLowerCtx<'a> {
    fn get_or_declare_var(&mut self, builder: &mut FunctionBuilder, reg: RegisterId, ty: types::Type) -> Variable {
        if let Some((v, _)) = self.vars.get(&reg) {
            return *v;
        }
        let v = builder.declare_var(ty);
        self.vars.insert(reg, (v, ty));
        v
    }

    fn set_reg(&mut self, builder: &mut FunctionBuilder, reg: RegisterId, val: Value, val_ty: types::Type) {
        let var = self.get_or_declare_var(builder, reg, val_ty);
        let target_ty = self.vars[&reg].1;
        let coerced = self.coerce(builder, val, val_ty, target_ty);
        builder.def_var(var, coerced);
    }

    fn coerce(&self, builder: &mut FunctionBuilder, val: Value, from: types::Type, to: types::Type) -> Value {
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

    fn val_type(&self, val: &AirValue) -> types::Type {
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

    fn is_str_val(&self, val: &AirValue) -> bool {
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

    fn lower_val(&mut self, builder: &mut FunctionBuilder, val: &AirValue) -> Result<(Value, types::Type), String> {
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

    fn call_c_import(&mut self, builder: &mut FunctionBuilder, c_name: &str, params: &[types::Type], ret: Option<types::Type>, args: &[Value]) -> Result<Option<Value>, String> {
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

fn lower_air_function(builder: &mut FunctionBuilder, air_fn: &AirFunction, lctx: &mut FnLowerCtx) -> Result<(), String> {
    let mut blocks: HashMap<BlockId, Block> = HashMap::new();
    for bb in &air_fn.blocks {
        blocks.insert(bb.id, builder.create_block());
    }
    let entry_bb = blocks[&air_fn.entry_block];
    builder.append_block_params_for_function_params(entry_bb);
    builder.switch_to_block(entry_bb);

    for (i, ((_, pty), preg)) in air_fn.params.iter().zip(air_fn.param_registers.iter()).enumerate() {
        let cty = cl_type(pty, lctx.ptr_ty).unwrap_or(types::I64);
        if matches!(pty, Type::Primitive(PrimitiveType::String)) { lctx.str_regs.insert(*preg); }
        if matches!(pty, Type::Primitive(PrimitiveType::F64)) { lctx.float_regs.insert(*preg); }
        if matches!(pty, Type::Primitive(PrimitiveType::I32)) { lctx.i32_regs.insert(*preg); }
        if let Type::Struct { name, .. } = pty {
            if let Some(def) = lctx.struct_defs.get(name) {
                let layout: Vec<(String, usize, types::Type)> = def.iter().enumerate()
                    .map(|(idx, (fnm, ann))| (fnm.clone(), idx * 8, ann_to_cl(ann, lctx.ptr_ty).unwrap_or(types::I64)))
                    .collect();
                lctx.struct_fields_map.insert(*preg, layout);
            }
        }
        let pval = builder.block_params(entry_bb)[i];
        lctx.set_reg(builder, *preg, pval, cty);
    }

    for bb in &air_fn.blocks {
        for instr in &bb.instructions {
            match instr {
                AirInstruction::Load { target, ty, .. } => {
                    if matches!(ty, Type::Primitive(PrimitiveType::String)) { lctx.str_regs.insert(*target); }
                    if matches!(ty, Type::Primitive(PrimitiveType::F64)) { lctx.float_regs.insert(*target); }
                    if matches!(ty, Type::Primitive(PrimitiveType::I32)) { lctx.i32_regs.insert(*target); }
                }
                AirInstruction::Call { target: Some(t), fn_name, .. } => {
                    if matches!(fn_name.as_str(), "__arca_int_to_str" | "__arca_to_string" | "__arca_f64_to_str" | "__arca_bool_to_str" | "__arca_str_trim" | "env")
                        || matches!(lctx.fn_ret_types.get(fn_name), Some(Type::Primitive(PrimitiveType::String)))
                    {
                        lctx.str_regs.insert(*t);
                    }
                    if matches!(lctx.fn_ret_types.get(fn_name), Some(Type::Primitive(PrimitiveType::F64))) {
                        lctx.float_regs.insert(*t);
                    }
                    if matches!(lctx.fn_ret_types.get(fn_name), Some(Type::Primitive(PrimitiveType::I32))) {
                        lctx.i32_regs.insert(*t);
                    }
                }
                AirInstruction::IndirectCall { target: Some(t), ret_type, .. } => {
                    if matches!(ret_type, Type::Primitive(PrimitiveType::String)) { lctx.str_regs.insert(*t); }
                    if matches!(ret_type, Type::Primitive(PrimitiveType::F64)) { lctx.float_regs.insert(*t); }
                    if matches!(ret_type, Type::Primitive(PrimitiveType::I32)) { lctx.i32_regs.insert(*t); }
                }
                _ => {}
            }
        }
    }

    for bb in &air_fn.blocks {
        let cl_bb = blocks[&bb.id];
        builder.switch_to_block(cl_bb);
        for instr in &bb.instructions {
            lower_instruction(builder, instr, lctx)?;
        }
        lower_terminator(builder, &bb.terminator, &blocks, &air_fn.return_type, lctx)?;
    }
    Ok(())
}

fn lower_instruction(builder: &mut FunctionBuilder, instr: &AirInstruction, lctx: &mut FnLowerCtx) -> Result<(), String> {
    match instr {
        AirInstruction::Alloca { target, ty } => {
            let slot_ty = cl_type(ty, lctx.ptr_ty).unwrap_or(types::I64);
            let slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
            lctx.slots.insert(*target, (slot, slot_ty));
        }
        AirInstruction::Store { ptr, val } => {
            if lctx.is_str_val(val) {
                lctx.str_regs.insert(*ptr);
            }
            if let AirValue::Register(vr) = val {
                if let Some(layout) = lctx.struct_fields_map.get(vr).cloned() {
                    lctx.struct_fields_map.insert(*ptr, layout);
                }
            }
            let (v, vty) = lctx.lower_val(builder, val)?;
            if let Some((slot, sty)) = lctx.slots.get(ptr).copied() {
                let cv = lctx.coerce(builder, v, vty, sty);
                builder.ins().stack_store(lctx.ptr_ty, cv, slot, 0);
            } else {
                let (addr, _) = lctx.lower_val(builder, &AirValue::Register(*ptr))?;
                builder.ins().store(MemFlagsData::new(), v, addr, 0);
            }
        }
        AirInstruction::Load { target, ptr, ty } => {
            let sty = cl_type(ty, lctx.ptr_ty).unwrap_or(types::I64);
            if matches!(ty, Type::Primitive(PrimitiveType::String)) { lctx.str_regs.insert(*target); }
            if let Some(layout) = lctx.struct_fields_map.get(ptr).cloned() {
                lctx.struct_fields_map.insert(*target, layout);
            } else if let Type::Struct { name, .. } = ty {
                if let Some(def) = lctx.struct_defs.get(name) {
                    let layout: Vec<(String, usize, types::Type)> = def.iter().enumerate()
                        .map(|(idx, (fnm, ann))| (fnm.clone(), idx * 8, ann_to_cl(ann, lctx.ptr_ty).unwrap_or(types::I64)))
                        .collect();
                    lctx.struct_fields_map.insert(*target, layout);
                }
            }
            let val = if let Some((slot, stored_ty)) = lctx.slots.get(ptr).copied() {
                let loaded = builder.ins().stack_load(lctx.ptr_ty, stored_ty, slot, 0);
                lctx.coerce(builder, loaded, stored_ty, sty)
            } else {
                let (addr, _) = lctx.lower_val(builder, &AirValue::Register(*ptr))?;
                builder.ins().load(sty, MemFlagsData::new(), addr, 0)
            };
            lctx.set_reg(builder, *target, val, sty);
        }
        AirInstruction::Binary { target, op, left, right } => {
            if matches!(op, BinaryOp::Add) && (lctx.is_str_val(left) || lctx.is_str_val(right)) {
                let (lv, _) = lctx.lower_val(builder, left)?;
                let (rv, _) = lctx.lower_val(builder, right)?;
                lctx.str_regs.insert(*target);
                if let Some(res) = lctx.call_c_import(builder, "arca_strcat", &[lctx.ptr_ty, lctx.ptr_ty], Some(lctx.ptr_ty), &[lv, rv])? {
                    let var = lctx.get_or_declare_var(builder, *target, lctx.ptr_ty);
                    builder.def_var(var, res);
                }
                return Ok(());
            }
            if matches!(op, BinaryOp::Equal | BinaryOp::NotEqual) && (lctx.is_str_val(left) || lctx.is_str_val(right)) {
                let (lv, _) = lctx.lower_val(builder, left)?;
                let (rv, _) = lctx.lower_val(builder, right)?;
                let cmp = lctx.call_c_import(builder, "arca_strcmp", &[lctx.ptr_ty, lctx.ptr_ty], Some(types::I32), &[lv, rv])?.unwrap();
                let zero = builder.ins().iconst(types::I32, 0);
                let cc = if matches!(op, BinaryOp::Equal) { IntCC::Equal } else { IntCC::NotEqual };
                let b = builder.ins().icmp(cc, cmp, zero);
                let var = lctx.get_or_declare_var(builder, *target, types::I8);
                builder.def_var(var, b);
                return Ok(());
            }
            let (mut lv, lt) = lctx.lower_val(builder, left)?;
            let (mut rv, rt) = lctx.lower_val(builder, right)?;
            if lt == types::F64 || rt == types::F64 {
                lv = lctx.coerce(builder, lv, lt, types::F64);
                rv = lctx.coerce(builder, rv, rt, types::F64);
                let (res, rty) = match op {
                    BinaryOp::Add => (builder.ins().fadd(lv, rv), types::F64),
                    BinaryOp::Sub => (builder.ins().fsub(lv, rv), types::F64),
                    BinaryOp::Mul => (builder.ins().fmul(lv, rv), types::F64),
                    BinaryOp::Div => (builder.ins().fdiv(lv, rv), types::F64),
                    BinaryOp::Equal => (builder.ins().fcmp(FloatCC::Equal, lv, rv), types::I8),
                    BinaryOp::NotEqual => (builder.ins().fcmp(FloatCC::NotEqual, lv, rv), types::I8),
                    BinaryOp::Less => (builder.ins().fcmp(FloatCC::LessThan, lv, rv), types::I8),
                    BinaryOp::LessEqual => (builder.ins().fcmp(FloatCC::LessThanOrEqual, lv, rv), types::I8),
                    BinaryOp::Greater => (builder.ins().fcmp(FloatCC::GreaterThan, lv, rv), types::I8),
                    BinaryOp::GreaterEqual => (builder.ins().fcmp(FloatCC::GreaterThanOrEqual, lv, rv), types::I8),
                    _ => (lv, types::F64),
                };
                if rty == types::F64 { lctx.float_regs.insert(*target); }
                let var = lctx.get_or_declare_var(builder, *target, rty);
                builder.def_var(var, res);
                return Ok(());
            }
            let work_ty = if lt == types::I64 || rt == types::I64 { types::I64 } else if lt == types::I32 || rt == types::I32 { types::I32 } else { types::I64 };
            lv = lctx.coerce(builder, lv, lt, work_ty);
            rv = lctx.coerce(builder, rv, rt, work_ty);
            let (res, rty) = match op {
                BinaryOp::Add => (builder.ins().iadd(lv, rv), work_ty),
                BinaryOp::Sub => (builder.ins().isub(lv, rv), work_ty),
                BinaryOp::Mul => (builder.ins().imul(lv, rv), work_ty),
                BinaryOp::Div => (builder.ins().sdiv(lv, rv), work_ty),
                BinaryOp::Rem => (builder.ins().srem(lv, rv), work_ty),
                BinaryOp::And => (builder.ins().band(lv, rv), work_ty),
                BinaryOp::Or => (builder.ins().bor(lv, rv), work_ty),
                BinaryOp::Equal => (builder.ins().icmp(IntCC::Equal, lv, rv), types::I8),
                BinaryOp::NotEqual => (builder.ins().icmp(IntCC::NotEqual, lv, rv), types::I8),
                BinaryOp::Less => (builder.ins().icmp(IntCC::SignedLessThan, lv, rv), types::I8),
                BinaryOp::LessEqual => (builder.ins().icmp(IntCC::SignedLessThanOrEqual, lv, rv), types::I8),
                BinaryOp::Greater => (builder.ins().icmp(IntCC::SignedGreaterThan, lv, rv), types::I8),
                BinaryOp::GreaterEqual => (builder.ins().icmp(IntCC::SignedGreaterThanOrEqual, lv, rv), types::I8),
            };
            if rty == types::I32 { lctx.i32_regs.insert(*target); }
            let var = lctx.get_or_declare_var(builder, *target, rty);
            builder.def_var(var, res);
        }
        AirInstruction::StructInit { target, struct_name, fields } => {
            let count = fields.len().max(1);
            let slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, (count * 8) as u32, 3));
            let decl = lctx.struct_defs.get(struct_name).cloned();
            let mut layout = Vec::new();
            for (idx, (fname, fval)) in fields.iter().enumerate() {
                let fty = decl.as_ref()
                    .and_then(|d| d.iter().find(|(n, _)| n == fname))
                    .and_then(|(_, ann)| ann_to_cl(ann, lctx.ptr_ty))
                    .unwrap_or_else(|| lctx.val_type(fval));
                let (v, vt) = lctx.lower_val(builder, fval)?;
                let cv = lctx.coerce(builder, v, vt, fty);
                builder.ins().stack_store(lctx.ptr_ty, cv, slot, (idx * 8) as i32);
                layout.push((fname.clone(), idx * 8, fty));
            }
            lctx.struct_fields_map.insert(*target, layout);
            let addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
            let var = lctx.get_or_declare_var(builder, *target, lctx.ptr_ty);
            builder.def_var(var, addr);
        }
        AirInstruction::FieldLoad { target, object, field } => {
            let (addr, _) = lctx.lower_val(builder, &AirValue::Register(*object))?;
            let (offset, fty) = lctx.struct_fields_map.get(object)
                .and_then(|fs| fs.iter().find(|(n, _, _)| n == field).map(|(_, off, t)| (*off, *t)))
                .or_else(|| {
                    lctx.struct_defs.values().find_map(|def| {
                        def.iter().enumerate().find(|(_, (n, _))| n == field)
                            .map(|(idx, (_, ann))| (idx * 8, ann_to_cl(ann, lctx.ptr_ty).unwrap_or(types::I64)))
                    })
                })
                .unwrap_or((0, types::I64));
            let val = builder.ins().load(fty, MemFlagsData::new(), addr, offset as i32);
            if fty == types::F64 { lctx.float_regs.insert(*target); }
            if fty == types::I32 { lctx.i32_regs.insert(*target); }
            lctx.set_reg(builder, *target, val, fty);
        }
        AirInstruction::Ref { target, source } => {
            if let Some((slot, _)) = lctx.slots.get(source).copied() {
                let addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                let var = lctx.get_or_declare_var(builder, *target, lctx.ptr_ty);
                builder.def_var(var, addr);
            } else {
                let (v, vt) = lctx.lower_val(builder, &AirValue::Register(*source))?;
                let slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
                builder.ins().stack_store(lctx.ptr_ty, v, slot, 0);
                lctx.slots.insert(*source, (slot, vt));
                let addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                let var = lctx.get_or_declare_var(builder, *target, lctx.ptr_ty);
                builder.def_var(var, addr);
            }
        }
        AirInstruction::Deref { target, ptr } => {
            let (addr, _) = lctx.lower_val(builder, &AirValue::Register(*ptr))?;
            let val = builder.ins().load(types::I64, MemFlagsData::new(), addr, 0);
            let var = lctx.get_or_declare_var(builder, *target, types::I64);
            builder.def_var(var, val);
        }
        AirInstruction::Call { target, fn_name, args } => {
            lower_call(builder, target, fn_name, args, lctx)?;
        }
        AirInstruction::IndirectCall { target, callee, ret_type, args } => {
            let (cval, _) = lctx.lower_val(builder, callee)?;
            let mut sig = lctx.module.make_signature();
            let mut lowered_args = Vec::with_capacity(args.len());
            for a in args {
                let (v, t) = lctx.lower_val(builder, a)?;
                sig.params.push(AbiParam::new(t));
                lowered_args.push(v);
            }
            if let Some(rt) = cl_type(ret_type, lctx.ptr_ty) {
                sig.returns.push(AbiParam::new(rt));
            }
            let sig_ref = builder.import_signature(sig);
            let call = builder.ins().call_indirect(sig_ref, cval, &lowered_args);
            if let (Some(t), Some(res)) = (target, builder.inst_results(call).first().copied()) {
                let rt = cl_type(ret_type, lctx.ptr_ty).unwrap_or(types::I64);
                if matches!(ret_type, Type::Primitive(PrimitiveType::String)) { lctx.str_regs.insert(*t); }
                lctx.set_reg(builder, *t, res, rt);
            }
        }
    }
    Ok(())
}

fn lower_call(builder: &mut FunctionBuilder, target: &Option<RegisterId>, fn_name: &str, args: &[AirValue], lctx: &mut FnLowerCtx) -> Result<(), String> {
    if fn_name == "println" || fn_name == "print" {
        for arg in args {
            let is_str = lctx.is_str_val(arg);
            let (v, vt) = lctx.lower_val(builder, arg)?;
            if is_str {
                let cv = lctx.coerce(builder, v, vt, lctx.ptr_ty);
                lctx.call_c_import(builder, "arca_print_string", &[lctx.ptr_ty], None, &[cv])?;
            } else {
                let cv = lctx.coerce(builder, v, vt, types::I64);
                lctx.call_c_import(builder, "arca_print_int", &[types::I64], None, &[cv])?;
            }
        }
        if fn_name == "println" {
            let nl = builder.ins().iconst(types::I32, 10);
            lctx.call_c_import(builder, "putchar", &[types::I32], Some(types::I32), &[nl])?;
        }
        return Ok(());
    }
    if fn_name == "__arca_setjmp" || fn_name == "__arca_try_push" || fn_name == "__arca_try_pop" {
        return Ok(());
    }
    if let Some(fid) = lctx.func_ids.get(fn_name).copied() {
        let sig = lctx.fn_sigs[fn_name].clone();
        let mut cargs = Vec::with_capacity(args.len());
        for (i, a) in args.iter().enumerate() {
            let (v, vt) = lctx.lower_val(builder, a)?;
            let pt = sig.params.get(i).map(|p| p.value_type).unwrap_or(vt);
            cargs.push(lctx.coerce(builder, v, vt, pt));
        }
        let fref = lctx.module.declare_func_in_func(fid, builder.func);
        let call = builder.ins().call(fref, &cargs);
        if let (Some(t), Some(res)) = (target, builder.inst_results(call).first().copied()) {
            let rt = sig.returns.first().map(|r| r.value_type).unwrap_or(types::I64);
            if rt == types::F64 { lctx.float_regs.insert(*t); }
            if rt == types::I32 { lctx.i32_regs.insert(*t); }
            let var = lctx.get_or_declare_var(builder, *t, rt);
            builder.def_var(var, res);
        }
        return Ok(());
    }
    let c_sym = c_sym_for_builtin(fn_name).unwrap_or(fn_name);
    let mut lowered = Vec::with_capacity(args.len());
    let mut param_tys = Vec::with_capacity(args.len());
    let decl_sig = lctx.extern_sigs.get(fn_name).cloned();
    for (i, a) in args.iter().enumerate() {
        let (v, vt) = lctx.lower_val(builder, a)?;
        let pt = decl_sig.as_ref().and_then(|(ps, _)| ps.get(i)).and_then(|ann| ann_to_cl(ann, lctx.ptr_ty)).unwrap_or(vt);
        param_tys.push(pt);
        lowered.push(lctx.coerce(builder, v, vt, pt));
    }
    let ret_ty = match c_sym {
        "arca_int_to_str" | "arca_f64_to_str" | "arca_bool_to_str" | "arca_str_trim" => Some(lctx.ptr_ty),
        "arca_print_string" | "arca_print_int" | "arca_sleep_ms" => None,
        "arca_parse_int" | "arca_starts_with" | "arca_str_contains" => Some(types::I32),
        _ => decl_sig.as_ref().and_then(|(_, r)| r.as_ref().and_then(|ann| ann_to_cl(ann, lctx.ptr_ty))).or(Some(types::I64)),
    };
    if let Some(res) = lctx.call_c_import(builder, c_sym, &param_tys, ret_ty, &lowered)? {
        if let Some(t) = target {
            let rt = ret_ty.unwrap_or(types::I64);
            let var = lctx.get_or_declare_var(builder, *t, rt);
            builder.def_var(var, res);
        }
    }
    Ok(())
}

fn lower_terminator(builder: &mut FunctionBuilder, term: &AirTerminator, blocks: &HashMap<BlockId, Block>, ret_type: &Type, lctx: &mut FnLowerCtx) -> Result<(), String> {
    match term {
        AirTerminator::Br(target) => {
            builder.ins().jump(blocks[target], &[]);
        }
        AirTerminator::CondBr { cond, then_block, else_block } => {
            let (cv, _) = lctx.lower_val(builder, cond)?;
            builder.ins().brif(cv, blocks[then_block], &[], blocks[else_block], &[]);
        }
        AirTerminator::Ret(None) => {
            if matches!(ret_type, Type::Primitive(PrimitiveType::Void)) {
                builder.ins().return_(&[]);
            } else {
                let rt = cl_type(ret_type, lctx.ptr_ty).unwrap_or(types::I64);
                let z = if rt == types::F64 { builder.ins().f64const(0.0) } else { builder.ins().iconst(rt, 0) };
                builder.ins().return_(&[z]);
            }
        }
        AirTerminator::Ret(Some(v)) => {
            let (rv, vt) = lctx.lower_val(builder, v)?;
            if let Some(rt) = cl_type(ret_type, lctx.ptr_ty) {
                let cv = lctx.coerce(builder, rv, vt, rt);
                builder.ins().return_(&[cv]);
            } else {
                builder.ins().return_(&[]);
            }
        }
        AirTerminator::Unreachable => {
            builder.ins().trap(TrapCode::unwrap_user(1));
        }
    }
    Ok(())
}
