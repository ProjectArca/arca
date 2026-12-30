//! Cranelift native machine-code / object generator (`--backend=cranelift`, cross-platform).

use crate::cranelift_lower::lower_air_function;
use crate::layout::LayoutTable;
use crate::target_spec::TargetSpec;
use crate::CodeGenerator;
use arca_air::{AirFunction, AirModule, AirValue, RegisterId};
use arca_ast::TypeAnnotation;
use arca_typechecker::{PrimitiveType, Type};
use cranelift_codegen::ir::{types, AbiParam, InstBuilder, MemFlagsData, Signature, StackSlot, Value};
use cranelift_codegen::isa;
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
            "void" | "null" => None,
            "bool" | "boolean" | "i8" | "u8" | "char" => Some(types::I8),
            "i16" | "u16" => Some(types::I16),
            "i32" | "u32" => Some(types::I32),
            "f32" => Some(types::F32),
            "f64" | "number" => Some(types::F64),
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
        "__arca_f64_to_str" | "f64_to_str" => Some("arca_f64_to_str"),
        "__arca_bool_to_str" => Some("arca_bool_to_str"),
        "__arca_parse_int" => Some("arca_parse_int"),
        "__arca_parse_i64" => Some("arca_parse_i64"),
        "__arca_starts_with" | "starts_with" => Some("arca_starts_with"),
        "__arca_ends_with" | "ends_with" => Some("arca_ends_with"),
        "__arca_str_trim" => Some("arca_str_trim"),
        "__arca_str_contains" => Some("arca_str_contains"),
        "__arca_str_slice" | "arca_str_slice" => Some("arca_str_slice"),
        "__arca_len" | "len" => Some("arca_str_len"),
        "Instant.now" | "Instant_now" | "now" => Some("arca_time_ns"),
        "unix_ms" | "arca_unix_ms" => Some("arca_unix_ms"),
        "sleep" => Some("arca_sleep_ms"),
        "env" | "env_get" | "arca_env_get" => Some("arca_env_get"),
        "env_set" => Some("arca_env_set"),
        "current_dir" => Some("arca_current_dir"),
        "stdin_read_line" => Some("arca_stdin_read_line"),
        "stdout_write" => Some("arca_stdout_write"),
        "stderr_write" => Some("arca_stderr_write"),
        "exit" => Some("arca_exit"),
        "arch" => Some("arca_os_arch"),
        "cpu_count" => Some("arca_os_cpu_count"),
        "fs_exists" => Some("arca_fs_exists"),
        "fs_remove" => Some("arca_fs_remove"),
        "fs_rename" => Some("arca_fs_rename"),
        "fs_copy" => Some("arca_fs_copy"),
        "fs_metadata" => Some("arca_fs_metadata"),
        "path_extension" => Some("arca_path_extension"),
        "path_filename" => Some("arca_path_filename"),
        "path_parent" => Some("arca_path_parent"),
        "path_normalize" => Some("arca_path_normalize"),
        "path_join" => Some("arca_path_join"),
        "json_stringify" => Some("arca_json_stringify"),
        "parse" => Some("arca_json_parse"),
        "format" => Some("arca_str_format"),
        "split" => Some("arca_str_split"),
        "replace" => Some("arca_str_replace"),
        _ => None,
    }
}

pub(crate) struct FnLowerCtx<'a> {
    pub(crate) module: &'a mut ObjectModule,
    pub(crate) ptr_ty: types::Type,
    pub(crate) layouts: &'a LayoutTable,
    pub(crate) func_ids: &'a HashMap<String, FuncId>,
    pub(crate) ext_funcs: &'a mut HashMap<String, FuncId>,
    pub(crate) str_lits: &'a mut HashMap<String, DataId>,
    pub(crate) extern_sigs: &'a HashMap<String, (Vec<TypeAnnotation>, Option<TypeAnnotation>)>,
    pub(crate) fn_sigs: &'a HashMap<String, Signature>,
    pub(crate) fn_ret_types: &'a HashMap<String, Type>,
    pub(crate) fn_has_sret: &'a HashSet<String>,
    /// Hidden `sret` pointer parameter for the current function (when returning a struct or error union).
    pub(crate) sret_ptr: Option<Value>,
    pub(crate) vars: HashMap<RegisterId, (Variable, types::Type)>,
    pub(crate) slots: HashMap<RegisterId, (StackSlot, types::Type)>,
    /// Aggregate local slots: `Alloca` for a struct or error union (`slot`, `struct_name`, `size`).
    pub(crate) agg_slots: HashMap<RegisterId, (StackSlot, Option<String>, u32)>,
    /// Aggregate value registers holding a pointer to a struct/EU (`struct_name`, `size`).
    pub(crate) agg_regs: HashMap<RegisterId, (Option<String>, u32)>,
    pub(crate) str_regs: HashSet<RegisterId>,
    pub(crate) float_regs: HashSet<RegisterId>,
    pub(crate) i32_regs: HashSet<RegisterId>,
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
        if from == types::F32 && to == types::F64 {
            return builder.ins().fpromote(types::F64, val);
        }
        if from == types::F64 && to == types::F32 {
            return builder.ins().fdemote(types::F32, val);
        }
        if (from == types::F64 || from == types::F32) && to.is_int() {
            return builder.ins().fcvt_to_sint(to, val);
        }
        if from.is_int() && (to == types::F64 || to == types::F32) {
            return builder.ins().fcvt_from_sint(to, val);
        }
        val
    }

    #[allow(dead_code)]
    pub(crate) fn val_type(&self, val: &AirValue) -> types::Type {
        match val {
            AirValue::ConstInt(_) => types::I64,
            AirValue::ConstFloat(_) => types::F64,
            AirValue::ConstBool(_) => types::I8,
            AirValue::ConstString(_) | AirValue::FnRef(_) => self.ptr_ty,
            AirValue::Register(r) => {
                if let Some((_, t)) = self.vars.get(r) {
                    *t
                } else if self.agg_regs.contains_key(r) || self.agg_slots.contains_key(r) {
                    self.ptr_ty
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

    pub(crate) fn intern_string(&mut self, builder: &mut FunctionBuilder, s: &str) -> Result<Value, String> {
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
                if let Some(slot) = self.agg_slots.get(r).map(|(s, _, _)| *s) {
                    Ok((builder.ins().stack_addr(self.ptr_ty, slot, 0), self.ptr_ty))
                } else if let Some((var, ty)) = self.vars.get(r).copied() {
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

    pub(crate) fn call_c_import(
        &mut self,
        builder: &mut FunctionBuilder,
        c_name: &str,
        params: &[types::Type],
        ret: Option<types::Type>,
        args: &[Value],
    ) -> Result<Option<Value>, String> {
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

    /// Copy `size` bytes from `src` to `dst` (inline 8-byte words for small structs, `memcpy` for large).
    pub(crate) fn emit_memcpy(&mut self, builder: &mut FunctionBuilder, dst: Value, src: Value, size: u32) -> Result<(), String> {
        if size == 0 {
            return Ok(());
        }
        if size <= 32 && size % 8 == 0 {
            let mut off: i32 = 0;
            while (off as u32) < size {
                let w = builder.ins().load(types::I64, MemFlagsData::new(), src, off);
                builder.ins().store(MemFlagsData::new(), w, dst, off);
                off += 8;
            }
            return Ok(());
        }
        let n = builder.ins().iconst(self.ptr_ty, size as i64);
        self.call_c_import(builder, "memcpy", &[self.ptr_ty, self.ptr_ty, self.ptr_ty], Some(self.ptr_ty), &[dst, src, n])?;
        Ok(())
    }

    /// Zero-initialize `size` bytes at `dst`.
    pub(crate) fn emit_zero(&mut self, builder: &mut FunctionBuilder, dst: Value, size: u32) -> Result<(), String> {
        if size == 0 {
            return Ok(());
        }
        if size <= 32 && size % 8 == 0 {
            let z = builder.ins().iconst(types::I64, 0);
            let mut off: i32 = 0;
            while (off as u32) < size {
                builder.ins().store(MemFlagsData::new(), z, dst, off);
                off += 8;
            }
            return Ok(());
        }
        let z = builder.ins().iconst(types::I32, 0);
        let n = builder.ins().iconst(self.ptr_ty, size as i64);
        self.call_c_import(builder, "memset", &[self.ptr_ty, types::I32, self.ptr_ty], Some(self.ptr_ty), &[dst, z, n])?;
        Ok(())
    }
}

impl CodeGenerator {
    /// Lower an `AirModule` directly to a host native object (`.o`) via Cranelift.
    pub fn generate_cranelift_object(&mut self, module: &AirModule) -> Result<Vec<u8>, String> {
        self.generate_cranelift_object_for_target(module, &TargetSpec::host())
    }

    /// Lower an `AirModule` directly to a native object (`.o`) for any cross-platform `TargetSpec`.
    pub fn generate_cranelift_object_for_target(
        &mut self,
        module: &AirModule,
        target: &TargetSpec,
    ) -> Result<Vec<u8>, String> {
        let mut flag_builder = settings::builder();
        flag_builder.set("opt_level", "speed").map_err(|e| e.to_string())?;
        flag_builder.set("is_pic", "true").map_err(|e| e.to_string())?;

        let isa_builder = if target.is_host() {
            cranelift_native::builder().map_err(|e| e.to_string())?
        } else {
            let triple = target.cranelift_triple()?;
            isa::lookup(triple).map_err(|e| format!("Cranelift ISA lookup failed for '{}': {}", target.triple, e))?
        };
        let isa = isa_builder.finish(settings::Flags::new(flag_builder)).map_err(|e| e.to_string())?;
        let ptr_ty = isa.pointer_type();

        let obj_name = if module.name.is_empty() { "arca_mod" } else { module.name.as_str() };
        let obj_builder = ObjectBuilder::new(isa, obj_name, cranelift_module::default_libcall_names())
            .map_err(|e| e.to_string())?;
        let mut obj_mod = ObjectModule::new(obj_builder);

        let mut all_structs = self.struct_defs.clone();
        for enum_name in self.enum_payloads.keys() {
            all_structs.entry(enum_name.clone()).or_insert_with(|| {
                vec![
                    ("tag".to_string(), TypeAnnotation::Named("i64".to_string())),
                    ("i".to_string(), TypeAnnotation::Named("i64".to_string())),
                    ("f".to_string(), TypeAnnotation::Named("f64".to_string())),
                    ("s".to_string(), TypeAnnotation::Named("string".to_string())),
                ]
            });
        }
        let layouts = LayoutTable::build(&all_structs, &self.plain_enums, ptr_ty);

        let mut fn_names: Vec<String> = module.functions.keys().cloned().collect();
        fn_names.sort();

        let mut func_ids: HashMap<String, FuncId> = HashMap::new();
        let mut fn_sigs: HashMap<String, Signature> = HashMap::new();
        let mut fn_ret_types: HashMap<String, Type> = HashMap::new();
        let mut fn_has_sret: HashSet<String> = HashSet::new();

        for name in &fn_names {
            let f = &module.functions[name];
            fn_ret_types.insert(name.clone(), f.return_type.clone());
            let mut sig = obj_mod.make_signature();
            let ret_is_agg = layouts.is_aggregate_type(&f.return_type);
            if ret_is_agg {
                // Hidden `sret` destination buffer pointer as parameter 0
                sig.params.push(AbiParam::new(ptr_ty));
                fn_has_sret.insert(name.clone());
            }
            for (_, pty) in &f.params {
                sig.params.push(AbiParam::new(cl_type(pty, ptr_ty).unwrap_or(types::I64)));
            }
            if !ret_is_agg {
                if let Some(rt) = cl_type(&f.return_type, ptr_ty) {
                    sig.returns.push(AbiParam::new(rt));
                }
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
                    layouts: &layouts,
                    func_ids: &func_ids,
                    ext_funcs: &mut ext_funcs,
                    str_lits: &mut str_lits,
                    extern_sigs: &self.extern_sigs,
                    fn_sigs: &fn_sigs,
                    fn_ret_types: &fn_ret_types,
                    fn_has_sret: &fn_has_sret,
                    sret_ptr: None,
                    vars: HashMap::new(),
                    slots: HashMap::new(),
                    agg_slots: HashMap::new(),
                    agg_regs: HashMap::new(),
                    str_regs: HashSet::new(),
                    float_regs: HashSet::new(),
                    i32_regs: HashSet::new(),
                };
                lower_air_function(&mut builder, air_fn, &mut lctx)?;
                builder.seal_all_blocks();
                builder.finalize(frontend_cfg);
            }
            if let Err(verr) = cranelift_codegen::verify_function(&ctx.func, obj_mod.isa()) {
                return Err(format!("Cranelift verifier failed in '{}': {}", name, verr));
            }
            obj_mod.define_function(fid, &mut ctx).map_err(|e| format!("in '{}': {}", name, e))?;
            obj_mod.clear_context(&mut ctx);
        }

        if let Some(arca_main_id) = func_ids.get("main").copied() {
            let main_has_sret = fn_has_sret.contains("main");
            emit_c_main_wrapper(
                &mut obj_mod,
                &mut fb_ctx,
                ptr_ty,
                frontend_cfg,
                arca_main_id,
                &module.functions["main"],
                main_has_sret,
                &layouts,
                &mut ext_funcs,
            )?;
        }

        let product = obj_mod.finish();
        product.emit().map_err(|e| e.to_string())
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_c_main_wrapper(
    obj_mod: &mut ObjectModule,
    fb_ctx: &mut FunctionBuilderContext,
    ptr_ty: types::Type,
    frontend_cfg: cranelift_codegen::isa::TargetFrontendConfig,
    arca_main_id: FuncId,
    main_fn: &AirFunction,
    main_has_sret: bool,
    layouts: &LayoutTable,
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
        if main_has_sret {
            let sz = layouts.layout_of_type(&main_fn.return_type).size.max(8);
            let slot = builder.create_sized_stack_slot(cranelift_codegen::ir::StackSlotData::new(
                cranelift_codegen::ir::StackSlotKind::ExplicitSlot,
                sz,
                3,
            ));
            let sret = builder.ins().stack_addr(ptr_ty, slot, 0);
            builder.ins().call(am_ref, &[sret]);

            if let Type::ErrorUnion(variants) = &main_fn.return_type {
                let ok_ty = variants.first().cloned().unwrap_or(Type::Primitive(PrimitiveType::Void));
                let err_ty = variants.get(1).cloned().unwrap_or(Type::Primitive(PrimitiveType::String));

                let is_err = builder.ins().load(types::I64, cranelift_codegen::ir::MemFlagsData::new(), sret, 0);
                let err_bb = builder.create_block();
                let ok_bb = builder.create_block();
                builder.ins().brif(is_err, err_bb, &[], ok_bb, &[]);

                // --- err_bb: print "ERROR: <err>\n" to stderr and return 1 ---
                builder.switch_to_block(err_bb);
                builder.seal_block(err_bb);

                let stderr_id = if let Some(id) = ext_funcs.get("arca_stderr_write") {
                    *id
                } else {
                    let mut s = obj_mod.make_signature();
                    s.params.push(AbiParam::new(ptr_ty));
                    let id = obj_mod
                        .declare_function("arca_stderr_write", Linkage::Import, &s)
                        .map_err(|e| e.to_string())?;
                    ext_funcs.insert("arca_stderr_write".to_string(), id);
                    id
                };
                let stderr_ref = obj_mod.declare_func_in_func(stderr_id, builder.func);

                let emit_rodata = |om: &mut ObjectModule, name: &str, bytes: &[u8]| -> Result<DataId, String> {
                    let did = om.declare_data(name, Linkage::Local, false, false).map_err(|e| e.to_string())?;
                    let mut dd = DataDescription::new();
                    dd.define(bytes.to_vec().into_boxed_slice());
                    om.define_data(did, &dd).map_err(|e| e.to_string())?;
                    Ok(did)
                };

                let pfx_did = emit_rodata(obj_mod, "__arca_main_err_pfx", b"ERROR: \0")?;
                let pfx_gv = obj_mod.declare_data_in_func(pfx_did, builder.func);
                let pfx_ptr = builder.ins().symbol_value(ptr_ty, pfx_gv);
                builder.ins().call(stderr_ref, &[pfx_ptr]);

                match err_ty {
                    Type::Primitive(PrimitiveType::String) => {
                        let err_ptr = builder.ins().load(ptr_ty, cranelift_codegen::ir::MemFlagsData::new(), sret, 16);
                        builder.ins().call(stderr_ref, &[err_ptr]);
                    }
                    Type::Primitive(
                        PrimitiveType::I8
                        | PrimitiveType::I16
                        | PrimitiveType::I32
                        | PrimitiveType::I64
                        | PrimitiveType::U8
                        | PrimitiveType::U16
                        | PrimitiveType::U32
                        | PrimitiveType::U64,
                    ) => {
                        let i2s_id = if let Some(id) = ext_funcs.get("arca_int_to_str") {
                            *id
                        } else {
                            let mut s = obj_mod.make_signature();
                            s.params.push(AbiParam::new(types::I64));
                            s.returns.push(AbiParam::new(ptr_ty));
                            let id = obj_mod
                                .declare_function("arca_int_to_str", Linkage::Import, &s)
                                .map_err(|e| e.to_string())?;
                            ext_funcs.insert("arca_int_to_str".to_string(), id);
                            id
                        };
                        let i2s_ref = obj_mod.declare_func_in_func(i2s_id, builder.func);
                        let err_val = builder.ins().load(types::I64, cranelift_codegen::ir::MemFlagsData::new(), sret, 16);
                        let c = builder.ins().call(i2s_ref, &[err_val]);
                        let sptr = builder.inst_results(c)[0];
                        builder.ins().call(stderr_ref, &[sptr]);
                    }
                    _ => {
                        let msg_did = emit_rodata(obj_mod, "__arca_main_err_msg", b"operation failed\0")?;
                        let msg_gv = obj_mod.declare_data_in_func(msg_did, builder.func);
                        let msg_ptr = builder.ins().symbol_value(ptr_ty, msg_gv);
                        builder.ins().call(stderr_ref, &[msg_ptr]);
                    }
                }

                let nl_did = emit_rodata(obj_mod, "__arca_main_err_nl", b"\n\0")?;
                let nl_gv = obj_mod.declare_data_in_func(nl_did, builder.func);
                let nl_ptr = builder.ins().symbol_value(ptr_ty, nl_gv);
                builder.ins().call(stderr_ref, &[nl_ptr]);

                let one = builder.ins().iconst(types::I32, 1);
                builder.ins().return_(&[one]);

                // --- ok_bb: return ok payload if integral, else 0 ---
                builder.switch_to_block(ok_bb);
                builder.seal_block(ok_bb);
                let ok_exit = match ok_ty {
                    Type::Primitive(
                        PrimitiveType::I8
                        | PrimitiveType::I16
                        | PrimitiveType::I32
                        | PrimitiveType::I64
                        | PrimitiveType::U8
                        | PrimitiveType::U16
                        | PrimitiveType::U32
                        | PrimitiveType::U64,
                    ) => {
                        let v = builder.ins().load(types::I64, cranelift_codegen::ir::MemFlagsData::new(), sret, 8);
                        builder.ins().ireduce(types::I32, v)
                    }
                    _ => builder.ins().iconst(types::I32, 0),
                };
                builder.ins().return_(&[ok_exit]);
            } else {
                let zero = builder.ins().iconst(types::I32, 0);
                builder.ins().return_(&[zero]);
            }
        } else {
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
        }
        builder.finalize(frontend_cfg);
    }
    obj_mod.define_function(main_id, &mut ctx).map_err(|e| e.to_string())?;
    obj_mod.clear_context(&mut ctx);
    Ok(())
}
