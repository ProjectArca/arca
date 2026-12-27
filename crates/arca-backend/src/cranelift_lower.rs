//! Cranelift AIR function and instruction lowering helpers.

use crate::cranelift_codegen::{ann_to_cl, c_sym_for_builtin, cl_type, FnLowerCtx};
use arca_air::{AirFunction, AirInstruction, AirTerminator, AirValue, BlockId, RegisterId};
use arca_ast::BinaryOp;
use arca_typechecker::{PrimitiveType, Type};
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{types, AbiParam, Block, InstBuilder, MemFlagsData, StackSlotData, StackSlotKind, TrapCode};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::Module;
use std::collections::HashMap;

pub(crate) fn lower_air_function(
    builder: &mut FunctionBuilder,
    air_fn: &AirFunction,
    lctx: &mut FnLowerCtx,
) -> Result<(), String> {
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
            lower_binary(builder, *target, op, left, right, lctx)?;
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
        AirInstruction::FieldStore { object, field, val } => {
            let (addr, _) = lctx.lower_val(builder, &AirValue::Register(*object))?;
            let (offset, _fty) = lctx.struct_fields_map.get(object)
                .and_then(|fs| fs.iter().find(|(n, _, _)| n == field).map(|(_, off, t)| (*off, *t)))
                .or_else(|| {
                    lctx.struct_defs.values().find_map(|def| {
                        def.iter().enumerate().find(|(_, (n, _))| n == field)
                            .map(|(idx, (_, ann))| (idx * 8, ann_to_cl(ann, lctx.ptr_ty).unwrap_or(types::I64)))
                    })
                })
                .unwrap_or((0, types::I64));
            let (v, _) = lctx.lower_val(builder, val)?;
            builder.ins().store(MemFlagsData::new(), v, addr, offset as i32);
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
            let fn_ptr = builder.ins().load(lctx.ptr_ty, MemFlagsData::new(), cval, 0);
            let env_ptr = builder.ins().load(lctx.ptr_ty, MemFlagsData::new(), cval, 8);
            let mut sig = lctx.module.make_signature();
            sig.params.push(AbiParam::new(lctx.ptr_ty));
            let mut lowered_args = Vec::with_capacity(args.len() + 1);
            lowered_args.push(env_ptr);
            for a in args {
                let (v, t) = lctx.lower_val(builder, a)?;
                sig.params.push(AbiParam::new(t));
                lowered_args.push(v);
            }
            if let Some(rt) = cl_type(ret_type, lctx.ptr_ty) {
                sig.returns.push(AbiParam::new(rt));
            }
            let sig_ref = builder.import_signature(sig);
            let call = builder.ins().call_indirect(sig_ref, fn_ptr, &lowered_args);
            if let (Some(t), Some(res)) = (target, builder.inst_results(call).first().copied()) {
                let rt = cl_type(ret_type, lctx.ptr_ty).unwrap_or(types::I64);
                if matches!(ret_type, Type::Primitive(PrimitiveType::String)) { lctx.str_regs.insert(*t); }
                if matches!(ret_type, Type::Primitive(PrimitiveType::F64)) { lctx.float_regs.insert(*t); }
                if matches!(ret_type, Type::Primitive(PrimitiveType::I32)) { lctx.i32_regs.insert(*t); }
                lctx.set_reg(builder, *t, res, rt);
            }
        }
        AirInstruction::MakeClosure { target, fn_name, captures, .. } => {
            let (fn_addr, _) = lctx.lower_val(builder, &AirValue::FnRef(fn_name.clone()))?;
            let (env_addr, env_size) = if captures.is_empty() {
                (
                    builder.ins().iconst(lctx.ptr_ty, 0),
                    builder.ins().iconst(types::I64, 0),
                )
            } else {
                let sz = (captures.len() * 8) as u32;
                let slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, sz, 3));
                for (idx, (_, cty, cval)) in captures.iter().enumerate() {
                    let fty = cl_type(cty, lctx.ptr_ty).unwrap_or(types::I64);
                    let (v, vt) = lctx.lower_val(builder, cval)?;
                    let cv = lctx.coerce(builder, v, vt, fty);
                    builder.ins().stack_store(lctx.ptr_ty, cv, slot, (idx * 8) as i32);
                }
                (
                    builder.ins().stack_addr(lctx.ptr_ty, slot, 0),
                    builder.ins().iconst(types::I64, sz as i64),
                )
            };
            if let Some(res) = lctx.call_c_import(
                builder,
                "arca_closure_new",
                &[lctx.ptr_ty, lctx.ptr_ty, types::I64],
                Some(lctx.ptr_ty),
                &[fn_addr, env_addr, env_size],
            )? {
                lctx.set_reg(builder, *target, res, lctx.ptr_ty);
            }
        }
        AirInstruction::ClosureEnvUnpack { env_reg, fields } => {
            let (env_ptr, _) = lctx.lower_val(builder, &AirValue::Register(*env_reg))?;
            for (idx, (reg, _, ty)) in fields.iter().enumerate() {
                let fty = cl_type(ty, lctx.ptr_ty).unwrap_or(types::I64);
                let val = builder.ins().load(fty, MemFlagsData::new(), env_ptr, (idx * 8) as i32);
                if matches!(ty, Type::Primitive(PrimitiveType::String)) { lctx.str_regs.insert(*reg); }
                if matches!(ty, Type::Primitive(PrimitiveType::F64)) { lctx.float_regs.insert(*reg); }
                if matches!(ty, Type::Primitive(PrimitiveType::I32)) { lctx.i32_regs.insert(*reg); }
                lctx.set_reg(builder, *reg, val, fty);
            }
        }
    }
    Ok(())
}

fn lower_binary(
    builder: &mut FunctionBuilder,
    target: RegisterId,
    op: &BinaryOp,
    left: &AirValue,
    right: &AirValue,
    lctx: &mut FnLowerCtx,
) -> Result<(), String> {
    if matches!(op, BinaryOp::Add) && (lctx.is_str_val(left) || lctx.is_str_val(right)) {
        let (lv, _) = lctx.lower_val(builder, left)?;
        let (rv, _) = lctx.lower_val(builder, right)?;
        lctx.str_regs.insert(target);
        if let Some(res) = lctx.call_c_import(builder, "arca_strcat", &[lctx.ptr_ty, lctx.ptr_ty], Some(lctx.ptr_ty), &[lv, rv])? {
            let var = lctx.get_or_declare_var(builder, target, lctx.ptr_ty);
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
        let var = lctx.get_or_declare_var(builder, target, types::I8);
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
        if rty == types::F64 { lctx.float_regs.insert(target); }
        let var = lctx.get_or_declare_var(builder, target, rty);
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
        BinaryOp::BitAnd => (builder.ins().band(lv, rv), work_ty),
        BinaryOp::BitOr => (builder.ins().bor(lv, rv), work_ty),
        BinaryOp::BitXor => (builder.ins().bxor(lv, rv), work_ty),
        BinaryOp::Shl => (builder.ins().ishl(lv, rv), work_ty),
        BinaryOp::Shr => (builder.ins().sshr(lv, rv), work_ty),
        BinaryOp::And => (builder.ins().band(lv, rv), work_ty),
        BinaryOp::Or => (builder.ins().bor(lv, rv), work_ty),
        BinaryOp::Equal => (builder.ins().icmp(IntCC::Equal, lv, rv), types::I8),
        BinaryOp::NotEqual => (builder.ins().icmp(IntCC::NotEqual, lv, rv), types::I8),
        BinaryOp::Less => (builder.ins().icmp(IntCC::SignedLessThan, lv, rv), types::I8),
        BinaryOp::LessEqual => (builder.ins().icmp(IntCC::SignedLessThanOrEqual, lv, rv), types::I8),
        BinaryOp::Greater => (builder.ins().icmp(IntCC::SignedGreaterThan, lv, rv), types::I8),
        BinaryOp::GreaterEqual => (builder.ins().icmp(IntCC::SignedGreaterThanOrEqual, lv, rv), types::I8),
    };
    if rty == types::I32 { lctx.i32_regs.insert(target); }
    let var = lctx.get_or_declare_var(builder, target, rty);
    builder.def_var(var, res);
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
