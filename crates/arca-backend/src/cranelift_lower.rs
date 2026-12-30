//! Cranelift AIR function and instruction lowering (full struct ABI, generics, closures, error unions).

use crate::cranelift_codegen::{ann_to_cl, c_sym_for_builtin, cl_type, FnLowerCtx};
use crate::layout::{align_up, LayoutTable};
use arca_air::{AirFunction, AirInstruction, AirTerminator, AirValue, BlockId, RegisterId};
use arca_ast::{BinaryOp, TypeAnnotation};
use arca_typechecker::{PrimitiveType, Type};
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{
    types, AbiParam, Block, InstBuilder, MemFlagsData, StackSlotData, StackSlotKind, TrapCode, Value,
};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::Module;
use std::collections::HashMap;

fn align_shift(align: u32) -> u8 {
    match align {
        0 | 1 => 0,
        2 => 1,
        4 => 2,
        _ => 3,
    }
}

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

    let has_sret = lctx.layouts.is_aggregate_type(&air_fn.return_type);
    let param_offset = if has_sret {
        lctx.sret_ptr = Some(builder.block_params(entry_bb)[0]);
        1usize
    } else {
        0usize
    };

    for (i, ((_, pty), preg)) in air_fn.params.iter().zip(air_fn.param_registers.iter()).enumerate() {
        let cty = cl_type(pty, lctx.ptr_ty).unwrap_or(types::I64);
        if matches!(pty, Type::Primitive(PrimitiveType::String)) {
            lctx.str_regs.insert(*preg);
        }
        if matches!(pty, Type::Primitive(PrimitiveType::F64)) {
            lctx.float_regs.insert(*preg);
        }
        if matches!(pty, Type::Primitive(PrimitiveType::I32)) {
            lctx.i32_regs.insert(*preg);
        }
        let el = lctx.layouts.layout_of_type(pty);
        let pval = builder.block_params(entry_bb)[i + param_offset];
        if el.is_aggregate {
            let sz = el.size.max(8);
            let slot = builder.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                sz,
                align_shift(el.align),
            ));
            let dst = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
            lctx.emit_memcpy(builder, dst, pval, sz)?;
            lctx.agg_slots.insert(*preg, (slot, el.struct_name.clone(), sz));
            lctx.agg_regs.insert(*preg, (el.struct_name.clone(), sz));
        } else {
            lctx.set_reg(builder, *preg, pval, cty);
        }
    }

    // Pre-scan register types (strings, floats, i32, aggregates, error unions) across all basic blocks.
    let mut eu_regs: std::collections::HashSet<RegisterId> = std::collections::HashSet::new();
    let mut eu_ok_types: HashMap<RegisterId, Type> = HashMap::new();
    let mut alloca_agg_override: HashMap<RegisterId, (Option<String>, u32, u32)> = HashMap::new();
    for bb in &air_fn.blocks {
        for instr in &bb.instructions {
            match instr {
                AirInstruction::Load { target, ty, .. } => {
                    if matches!(ty, Type::Primitive(PrimitiveType::String)) { lctx.str_regs.insert(*target); }
                    if matches!(ty, Type::Primitive(PrimitiveType::F64)) { lctx.float_regs.insert(*target); }
                    if matches!(ty, Type::Primitive(PrimitiveType::I32)) { lctx.i32_regs.insert(*target); }
                    if matches!(ty, Type::ErrorUnion(_)) { eu_regs.insert(*target); }
                    let el = lctx.layouts.layout_of_type(ty);
                    if el.is_aggregate {
                        lctx.agg_regs.insert(*target, (el.struct_name, el.size));
                    }
                }
                AirInstruction::StructInit { target, struct_name, .. } => {
                    if let Some(sl) = lctx.layouts.struct_layout(struct_name) {
                        lctx.agg_regs.insert(*target, (Some(sl.name.clone()), sl.size));
                    }
                }
                AirInstruction::Call { target: Some(t), fn_name, args } => {
                    if matches!(
                        fn_name.as_str(),
                        "__arca_int_to_str"
                            | "__arca_to_string"
                            | "__arca_f64_to_str"
                            | "f64_to_str"
                            | "__arca_bool_to_str"
                            | "__arca_str_trim"
                            | "__arca_str_slice"
                            | "arca_str_slice"
                            | "env"
                            | "env_get"
                            | "arca_env_get"
                            | "current_dir"
                            | "stdin_read_line"
                            | "arch"
                            | "format"
                            | "arca_str_format"
                            | "path_extension"
                            | "path_filename"
                            | "path_parent"
                            | "path_normalize"
                            | "path_join"
                            | "json_stringify"
                    ) || matches!(lctx.fn_ret_types.get(fn_name), Some(Type::Primitive(PrimitiveType::String)))
                        || matches!(
                            lctx.extern_sigs.get(fn_name).and_then(|(_, r)| r.as_ref()),
                            Some(TypeAnnotation::Named(n)) if n == "string" || n == "str"
                        )
                    {
                        lctx.str_regs.insert(*t);
                    }
                    if matches!(
                        fn_name.as_str(),
                        "to_f64"
                            | "__arca_i64_to_f64"
                            | "parse_f64"
                            | "f_sin"
                            | "f_cos"
                            | "f_tan"
                            | "f_asin"
                            | "f_acos"
                            | "f_sqrt"
                            | "f_floor"
                            | "f_ceil"
                            | "f_round"
                            | "f_abs"
                            | "f_exp"
                            | "f_log"
                            | "f_atan2"
                            | "f_pow"
                            | "f_min"
                            | "f_max"
                            | "f_clamp"
                            | "arca_mem_load_f32"
                            | "arca_mem_load_f64"
                    ) || matches!(lctx.fn_ret_types.get(fn_name), Some(Type::Primitive(PrimitiveType::F64)))
                        || matches!(
                            lctx.extern_sigs.get(fn_name).and_then(|(_, r)| r.as_ref()),
                            Some(TypeAnnotation::Named(n)) if n == "f64"
                        )
                    {
                        lctx.float_regs.insert(*t);
                    }
                    if matches!(lctx.fn_ret_types.get(fn_name), Some(Type::Primitive(PrimitiveType::I32)))
                        || matches!(
                            lctx.extern_sigs.get(fn_name).and_then(|(_, r)| r.as_ref()),
                            Some(TypeAnnotation::Named(n)) if n == "i32" || n == "u32"
                        )
                    {
                        lctx.i32_regs.insert(*t);
                    }
                    if let Some(rt) = lctx.fn_ret_types.get(fn_name) {
                        if let Type::ErrorUnion(vs) = rt {
                            eu_regs.insert(*t);
                            if let Some(ok_t) = vs.first() {
                                eu_ok_types.insert(*t, ok_t.clone());
                            }
                        }
                        let el = lctx.layouts.layout_of_type(rt);
                        if el.is_aggregate {
                            lctx.agg_regs.insert(*t, (el.struct_name, el.size));
                        }
                    }
                    if fn_name == "__arca_eu_unwrap" {
                        if let Some(AirValue::Register(src)) = args.first() {
                            if let Some(ok_ty) = eu_ok_types.get(src).cloned() {
                                if matches!(ok_ty, Type::Primitive(PrimitiveType::String)) { lctx.str_regs.insert(*t); }
                                if matches!(ok_ty, Type::Primitive(PrimitiveType::F64)) { lctx.float_regs.insert(*t); }
                                if matches!(ok_ty, Type::Primitive(PrimitiveType::I32)) { lctx.i32_regs.insert(*t); }
                                let el = lctx.layouts.layout_of_type(&ok_ty);
                                if el.is_aggregate {
                                    lctx.agg_regs.insert(*t, (el.struct_name, el.size));
                                }
                            }
                        }
                    }
                    if matches!(
                        fn_name.as_str(),
                        "__arca_glist_get" | "__arca_glist_pop" | "__arca_gmap_get" | "__arca_gmap_val_at"
                    ) {
                        if let Some(AirValue::ConstString(ts)) = args.first() {
                            let el = lctx.layouts.layout_of_intrinsic_type(ts);
                            if el.is_string { lctx.str_regs.insert(*t); }
                            if el.cl_ty == types::F64 { lctx.float_regs.insert(*t); }
                            if el.cl_ty == types::I32 { lctx.i32_regs.insert(*t); }
                            if el.is_aggregate {
                                lctx.agg_regs.insert(*t, (el.struct_name, el.size));
                            }
                        }
                    }
                    if fn_name == "fail" || fn_name == "__arca_eu_into_err" {
                        eu_regs.insert(*t);
                        lctx.agg_regs.insert(*t, (None, LayoutTable::EU_SIZE));
                    }
                }
                AirInstruction::IndirectCall { target: Some(t), ret_type, .. } => {
                    if matches!(ret_type, Type::Primitive(PrimitiveType::String)) { lctx.str_regs.insert(*t); }
                    if matches!(ret_type, Type::Primitive(PrimitiveType::F64)) { lctx.float_regs.insert(*t); }
                    if matches!(ret_type, Type::Primitive(PrimitiveType::I32)) { lctx.i32_regs.insert(*t); }
                    if matches!(ret_type, Type::ErrorUnion(_)) { eu_regs.insert(*t); }
                    let el = lctx.layouts.layout_of_type(ret_type);
                    if el.is_aggregate {
                        lctx.agg_regs.insert(*t, (el.struct_name, el.size));
                    }
                }
                _ => {}
            }
        }
    }

    // Propagate aggregate/EU/type info through `Store` into untyped `Alloca` slots (fixed-point 2 passes).
    for _ in 0..3 {
        for bb in &air_fn.blocks {
            for instr in &bb.instructions {
                match instr {
                    AirInstruction::Store { ptr, val: AirValue::Register(vr) } => {
                        if eu_regs.contains(vr) {
                            eu_regs.insert(*ptr);
                        }
                        if let Some((sname, sz)) = lctx.agg_regs.get(vr).cloned() {
                            let align = sname
                                .as_deref()
                                .and_then(|n| lctx.layouts.struct_layout(n))
                                .map(|s| s.align)
                                .unwrap_or(8);
                            alloca_agg_override.entry(*ptr).or_insert((sname.clone(), sz, align));
                            lctx.agg_regs.entry(*ptr).or_insert((sname, sz));
                        }
                    }
                    AirInstruction::Load { target, ptr, .. } => {
                        if eu_regs.contains(ptr) {
                            eu_regs.insert(*target);
                        }
                        if let Some(info) = lctx.agg_regs.get(ptr).cloned() {
                            lctx.agg_regs.entry(*target).or_insert(info);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    for bb in &air_fn.blocks {
        let cl_bb = blocks[&bb.id];
        if builder.current_block() != Some(cl_bb) {
            builder.switch_to_block(cl_bb);
        }
        for instr in &bb.instructions {
            lower_instruction(builder, instr, lctx, &alloca_agg_override)?;
        }
        lower_terminator(builder, &bb.terminator, &blocks, &air_fn.return_type, lctx, &eu_regs)?;
    }
    Ok(())
}

fn lower_instruction(
    builder: &mut FunctionBuilder,
    instr: &AirInstruction,
    lctx: &mut FnLowerCtx,
    alloca_agg_override: &HashMap<RegisterId, (Option<String>, u32, u32)>,
) -> Result<(), String> {
    match instr {
        AirInstruction::Alloca { target, ty } => {
            let el = lctx.layouts.layout_of_type(ty);
            if el.is_aggregate {
                let sz = el.size.max(8);
                let slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    sz,
                    align_shift(el.align),
                ));
                let addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                lctx.emit_zero(builder, addr, sz)?;
                lctx.agg_slots.insert(*target, (slot, el.struct_name.clone(), sz));
                lctx.agg_regs.insert(*target, (el.struct_name, sz));
            } else if let Some((sname, sz, align)) = alloca_agg_override.get(target).cloned() {
                let sz = sz.max(8);
                let slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    sz,
                    align_shift(align),
                ));
                let addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                lctx.emit_zero(builder, addr, sz)?;
                lctx.agg_slots.insert(*target, (slot, sname.clone(), sz));
                lctx.agg_regs.insert(*target, (sname, sz));
            } else {
                let slot_ty = cl_type(ty, lctx.ptr_ty).unwrap_or(types::I64);
                let slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
                lctx.slots.insert(*target, (slot, slot_ty));
                if el.is_string { lctx.str_regs.insert(*target); }
                if slot_ty == types::F64 { lctx.float_regs.insert(*target); }
                if slot_ty == types::I32 { lctx.i32_regs.insert(*target); }
            }
        }
        AirInstruction::Store { ptr, val } => {
            if lctx.is_str_val(val) {
                lctx.str_regs.insert(*ptr);
            }
            if let Some((slot, sz)) = lctx.agg_slots.get(ptr).map(|(s, _, sz)| (*s, *sz)) {
                let dst = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                if matches!(val, AirValue::ConstInt(0)) {
                    lctx.emit_zero(builder, dst, sz)?;
                    return Ok(());
                }
                let (src, _) = lctx.lower_val(builder, val)?;
                lctx.emit_memcpy(builder, dst, src, sz)?;
                return Ok(());
            }
            // If storing an aggregate register into an untyped alloca slot, upgrade it to pointer copy or slot
            if let AirValue::Register(vr) = val {
                if let Some(agg_info) = lctx.agg_regs.get(vr).cloned() {
                    lctx.agg_regs.insert(*ptr, agg_info);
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
            let el = lctx.layouts.layout_of_type(ty);
            let agg_override = if !el.is_aggregate {
                lctx.agg_slots
                    .get(ptr)
                    .map(|(_, sname, sz)| (sname.clone(), *sz, 8u32))
            } else {
                None
            };
            if el.is_aggregate || agg_override.is_some() {
                let (sname, sz, align) = if el.is_aggregate {
                    (el.struct_name, el.size.max(8), el.align)
                } else {
                    let (sn, s, a) = agg_override.unwrap();
                    (sn, s.max(8), a)
                };
                let src = if let Some(slot) = lctx.agg_slots.get(ptr).map(|(s, _, _)| *s) {
                    builder.ins().stack_addr(lctx.ptr_ty, slot, 0)
                } else if let Some((slot, _)) = lctx.slots.get(ptr).copied() {
                    builder.ins().stack_load(lctx.ptr_ty, lctx.ptr_ty, slot, 0)
                } else {
                    lctx.lower_val(builder, &AirValue::Register(*ptr))?.0
                };
                let dst_slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    sz,
                    align_shift(align),
                ));
                let dst = builder.ins().stack_addr(lctx.ptr_ty, dst_slot, 0);
                lctx.emit_memcpy(builder, dst, src, sz)?;
                lctx.agg_regs.insert(*target, (sname, sz));
                lctx.set_reg(builder, *target, dst, lctx.ptr_ty);
                return Ok(());
            }
            let sty = cl_type(ty, lctx.ptr_ty).unwrap_or(types::I64);
            if matches!(ty, Type::Primitive(PrimitiveType::String)) { lctx.str_regs.insert(*target); }
            if sty == types::F64 { lctx.float_regs.insert(*target); }
            if sty == types::I32 { lctx.i32_regs.insert(*target); }
            let val = if let Some((slot, stored_ty)) = lctx.slots.get(ptr).copied() {
                let loaded = builder.ins().stack_load(lctx.ptr_ty, stored_ty, slot, 0);
                lctx.coerce(builder, loaded, stored_ty, sty)
            } else {
                let (addr, _) = lctx.lower_val(builder, &AirValue::Register(*ptr))?;
                builder.ins().load(sty, MemFlagsData::new(), addr, 0)
            };
            if matches!(ty, Type::Primitive(PrimitiveType::U8 | PrimitiveType::U16 | PrimitiveType::U32))
                && sty.is_int()
                && sty.bits() < 64
            {
                let ext = builder.ins().uextend(types::I64, val);
                lctx.set_reg(builder, *target, ext, types::I64);
            } else {
                lctx.set_reg(builder, *target, val, sty);
            }
        }
        AirInstruction::Binary { target, op, left, right } => {
            lower_binary(builder, *target, op, left, right, lctx)?;
        }
        AirInstruction::StructInit { target, struct_name, fields } => {
            if let Some(sl) = lctx.layouts.struct_layout(struct_name).cloned() {
                let sz = sl.size.max(8);
                let slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    sz,
                    align_shift(sl.align),
                ));
                let base_addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                lctx.emit_zero(builder, base_addr, sz)?;

                for (fname, fval) in fields {
                    if let Some(fl) = sl.field(fname) {
                        let (v, vt) = lctx.lower_val(builder, fval)?;
                        if fl.is_aggregate {
                            let dst = builder.ins().iadd_imm_s(base_addr, fl.offset as i64);
                            lctx.emit_memcpy(builder, dst, v, fl.size)?;
                        } else {
                            let cv = lctx.coerce(builder, v, vt, fl.cl_ty);
                            builder.ins().store(MemFlagsData::new(), cv, base_addr, fl.offset as i32);
                        }
                    }
                }
                lctx.agg_regs.insert(*target, (Some(sl.name), sz));
                lctx.set_reg(builder, *target, base_addr, lctx.ptr_ty);
            } else {
                // Anonymous / unknown struct fallback: 8-byte slots
                let sz = (fields.len().max(1) * 8) as u32;
                let slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, sz, 3));
                let base_addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                for (idx, (_, fval)) in fields.iter().enumerate() {
                    let (v, _) = lctx.lower_val(builder, fval)?;
                    builder.ins().store(MemFlagsData::new(), v, base_addr, (idx * 8) as i32);
                }
                lctx.set_reg(builder, *target, base_addr, lctx.ptr_ty);
            }
        }
        AirInstruction::FieldStore { object, field, val } => {
            let (addr, _) = lctx.lower_val(builder, &AirValue::Register(*object))?;
            let fl = resolve_field_layout(lctx, *object, field);
            let (v, vt) = lctx.lower_val(builder, val)?;
            if let Some(fl) = fl {
                if fl.is_aggregate {
                    let dst = builder.ins().iadd_imm_s(addr, fl.offset as i64);
                    lctx.emit_memcpy(builder, dst, v, fl.size)?;
                } else {
                    let cv = lctx.coerce(builder, v, vt, fl.cl_ty);
                    builder.ins().store(MemFlagsData::new(), cv, addr, fl.offset as i32);
                }
            } else {
                builder.ins().store(MemFlagsData::new(), v, addr, 0);
            }
        }
        AirInstruction::FieldLoad { target, object, field } => {
            let (addr, _) = lctx.lower_val(builder, &AirValue::Register(*object))?;
            if let Some(fl) = resolve_field_layout(lctx, *object, field) {
                if fl.is_aggregate {
                    let src = builder.ins().iadd_imm_s(addr, fl.offset as i64);
                    let sz = fl.size.max(8);
                    let slot = builder.create_sized_stack_slot(StackSlotData::new(
                        StackSlotKind::ExplicitSlot,
                        sz,
                        align_shift(fl.align),
                    ));
                    let dst = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                    lctx.emit_memcpy(builder, dst, src, sz)?;
                    lctx.agg_regs.insert(*target, (fl.struct_name, sz));
                    lctx.set_reg(builder, *target, dst, lctx.ptr_ty);
                } else {
                    let val = builder.ins().load(fl.cl_ty, MemFlagsData::new(), addr, fl.offset as i32);
                    if fl.is_string { lctx.str_regs.insert(*target); }
                    if fl.cl_ty == types::F64 { lctx.float_regs.insert(*target); }
                    if fl.cl_ty == types::I32 { lctx.i32_regs.insert(*target); }
                    lctx.set_reg(builder, *target, val, fl.cl_ty);
                }
            } else {
                let val = builder.ins().load(types::I64, MemFlagsData::new(), addr, 0);
                lctx.set_reg(builder, *target, val, types::I64);
            }
        }
        AirInstruction::Ref { target, source } => {
            if let Some(slot) = lctx.agg_slots.get(source).map(|(s, _, _)| *s) {
                let addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                lctx.set_reg(builder, *target, addr, lctx.ptr_ty);
            } else if let Some((slot, _)) = lctx.slots.get(source).copied() {
                let addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                lctx.set_reg(builder, *target, addr, lctx.ptr_ty);
            } else {
                let (v, vt) = lctx.lower_val(builder, &AirValue::Register(*source))?;
                let slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
                builder.ins().stack_store(lctx.ptr_ty, v, slot, 0);
                lctx.slots.insert(*source, (slot, vt));
                let addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                lctx.set_reg(builder, *target, addr, lctx.ptr_ty);
            }
        }
        AirInstruction::Deref { target, ptr } => {
            let (addr, _) = lctx.lower_val(builder, &AirValue::Register(*ptr))?;
            let val = builder.ins().load(types::I64, MemFlagsData::new(), addr, 0);
            lctx.set_reg(builder, *target, val, types::I64);
        }
        AirInstruction::Cast { target, val, to_ty } => {
            let (v, vty) = lctx.lower_val(builder, val)?;
            let target_cl = cl_type(to_ty, lctx.ptr_ty).unwrap_or(types::I64);
            let coerced = lctx.coerce(builder, v, vty, target_cl);
            if matches!(to_ty, Type::Primitive(PrimitiveType::String)) { lctx.str_regs.insert(*target); }
            if target_cl == types::F64 || target_cl == types::F32 { lctx.float_regs.insert(*target); }
            if target_cl == types::I32 { lctx.i32_regs.insert(*target); }
            lctx.set_reg(builder, *target, coerced, target_cl);
        }
        AirInstruction::Call { target, fn_name, args } => {
            lower_call(builder, target, fn_name, args, lctx)?;
        }
        AirInstruction::IndirectCall { target, callee, ret_type, args } => {
            let (cval, _) = lctx.lower_val(builder, callee)?;
            let fn_ptr = builder.ins().load(lctx.ptr_ty, MemFlagsData::new(), cval, 0);
            let env_ptr = builder.ins().load(lctx.ptr_ty, MemFlagsData::new(), cval, 8);
            let ret_el = lctx.layouts.layout_of_type(ret_type);
            let mut sig = lctx.module.make_signature();
            let mut lowered_args = Vec::with_capacity(args.len() + 2);

            let sret_addr = if ret_el.is_aggregate {
                let sz = ret_el.size.max(8);
                let slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    sz,
                    align_shift(ret_el.align),
                ));
                let addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                sig.params.push(AbiParam::new(lctx.ptr_ty));
                lowered_args.push(addr);
                Some((addr, sz))
            } else {
                None
            };

            sig.params.push(AbiParam::new(lctx.ptr_ty));
            lowered_args.push(env_ptr);
            for a in args {
                let (v, t) = lctx.lower_val(builder, a)?;
                sig.params.push(AbiParam::new(t));
                lowered_args.push(v);
            }
            if !ret_el.is_aggregate {
                if let Some(rt) = cl_type(ret_type, lctx.ptr_ty) {
                    sig.returns.push(AbiParam::new(rt));
                }
            }
            let sig_ref = builder.import_signature(sig);
            let call = builder.ins().call_indirect(sig_ref, fn_ptr, &lowered_args);

            if let Some((addr, sz)) = sret_addr {
                if let Some(t) = target {
                    lctx.agg_regs.insert(*t, (ret_el.struct_name, sz));
                    lctx.set_reg(builder, *t, addr, lctx.ptr_ty);
                }
            } else if let (Some(t), Some(res)) = (target, builder.inst_results(call).first().copied()) {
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
                // Compute aligned capture env layout (supports both scalars and aggregate structs)
                let mut offset: u32 = 0;
                let mut max_align: u32 = 1;
                let mut cap_layouts = Vec::with_capacity(captures.len());
                for (_, cty, _) in captures {
                    let el = lctx.layouts.layout_of_type(cty);
                    offset = align_up(offset, el.align);
                    max_align = max_align.max(el.align);
                    cap_layouts.push((offset, el.clone()));
                    offset += el.size.max(1);
                }
                let total_sz = align_up(offset, max_align).max(8);
                let slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    total_sz,
                    align_shift(max_align),
                ));
                let base_addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                lctx.emit_zero(builder, base_addr, total_sz)?;
                for ((off, el), (_, _, cval)) in cap_layouts.iter().zip(captures.iter()) {
                    let (v, vt) = lctx.lower_val(builder, cval)?;
                    if el.is_aggregate {
                        let dst = builder.ins().iadd_imm_s(base_addr, *off as i64);
                        lctx.emit_memcpy(builder, dst, v, el.size)?;
                    } else {
                        let cv = lctx.coerce(builder, v, vt, el.cl_ty);
                        builder.ins().store(MemFlagsData::new(), cv, base_addr, *off as i32);
                    }
                }
                (base_addr, builder.ins().iconst(types::I64, total_sz as i64))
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
            let mut offset: u32 = 0;
            for (reg, _, ty) in fields {
                let el = lctx.layouts.layout_of_type(ty);
                offset = align_up(offset, el.align);
                if el.is_aggregate {
                    let src = builder.ins().iadd_imm_s(env_ptr, offset as i64);
                    let sz = el.size.max(8);
                    let slot = builder.create_sized_stack_slot(StackSlotData::new(
                        StackSlotKind::ExplicitSlot,
                        sz,
                        align_shift(el.align),
                    ));
                    let dst = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                    lctx.emit_memcpy(builder, dst, src, sz)?;
                    lctx.agg_regs.insert(*reg, (el.struct_name, sz));
                    lctx.set_reg(builder, *reg, dst, lctx.ptr_ty);
                } else {
                    let val = builder.ins().load(el.cl_ty, MemFlagsData::new(), env_ptr, offset as i32);
                    if el.is_string { lctx.str_regs.insert(*reg); }
                    if el.cl_ty == types::F64 { lctx.float_regs.insert(*reg); }
                    if el.cl_ty == types::I32 { lctx.i32_regs.insert(*reg); }
                    lctx.set_reg(builder, *reg, val, el.cl_ty);
                }
                offset += el.size.max(1);
            }
        }
    }
    Ok(())
}

fn resolve_field_layout(lctx: &FnLowerCtx, obj_reg: RegisterId, field: &str) -> Option<crate::layout::FieldLayout> {
    if let Some((Some(sname), _)) = lctx.agg_regs.get(&obj_reg) {
        if let Some(sl) = lctx.layouts.struct_layout(sname) {
            if let Some(fl) = sl.field(field) {
                return Some(fl.clone());
            }
        }
    }
    if let Some((_, Some(sname), _)) = lctx.agg_slots.get(&obj_reg) {
        if let Some(sl) = lctx.layouts.struct_layout(sname) {
            if let Some(fl) = sl.field(field) {
                return Some(fl.clone());
            }
        }
    }
    // Fallback: deterministic lookup across declared structs
    let mut names: Vec<&String> = lctx.layouts.structs.keys().collect();
    names.sort();
    for name in names {
        if let Some(fl) = lctx.layouts.structs[name].field(field) {
            return Some(fl.clone());
        }
    }
    None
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
        let (lv, lvt) = lctx.lower_val(builder, left)?;
        let (rv, rvt) = lctx.lower_val(builder, right)?;
        let lv = lctx.coerce(builder, lv, lvt, lctx.ptr_ty);
        let rv = lctx.coerce(builder, rv, rvt, lctx.ptr_ty);
        lctx.str_regs.insert(target);
        if let Some(res) = lctx.call_c_import(builder, "arca_strcat", &[lctx.ptr_ty, lctx.ptr_ty], Some(lctx.ptr_ty), &[lv, rv])? {
            lctx.set_reg(builder, target, res, lctx.ptr_ty);
        }
        return Ok(());
    }
    if matches!(op, BinaryOp::Equal | BinaryOp::NotEqual) && (lctx.is_str_val(left) || lctx.is_str_val(right)) {
        let (lv, lvt) = lctx.lower_val(builder, left)?;
        let (rv, rvt) = lctx.lower_val(builder, right)?;
        let lv = lctx.coerce(builder, lv, lvt, lctx.ptr_ty);
        let rv = lctx.coerce(builder, rv, rvt, lctx.ptr_ty);
        let cmp = lctx.call_c_import(builder, "arca_strcmp", &[lctx.ptr_ty, lctx.ptr_ty], Some(types::I32), &[lv, rv])?.unwrap();
        let zero = builder.ins().iconst(types::I32, 0);
        let cc = if matches!(op, BinaryOp::Equal) { IntCC::Equal } else { IntCC::NotEqual };
        let b = builder.ins().icmp(cc, cmp, zero);
        lctx.set_reg(builder, target, b, types::I8);
        return Ok(());
    }
    let (mut lv, lt) = lctx.lower_val(builder, left)?;
    let (mut rv, rt) = lctx.lower_val(builder, right)?;
    if lt == types::F64 || rt == types::F64 || lt == types::F32 || rt == types::F32 {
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
        lctx.set_reg(builder, target, res, rty);
        return Ok(());
    }
    let work_ty = if lt == types::I64 || rt == types::I64 {
        types::I64
    } else if lt == types::I32 || rt == types::I32 {
        types::I32
    } else {
        types::I64
    };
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
    lctx.set_reg(builder, target, res, rty);
    Ok(())
}

fn lower_intrinsic_call(
    builder: &mut FunctionBuilder,
    target: &Option<RegisterId>,
    fn_name: &str,
    args: &[AirValue],
    lctx: &mut FnLowerCtx,
) -> Result<bool, String> {
    match fn_name {
        "__arca_sizeof" => {
            if let (Some(t), Some(AirValue::ConstString(ts))) = (target, args.first()) {
                let sz = lctx.layouts.layout_of_intrinsic_type(ts).size as i64;
                let v = builder.ins().iconst(types::I64, sz);
                lctx.set_reg(builder, *t, v, types::I64);
            }
            return Ok(true);
        }
        "__arca_glist_push" => {
            if let (Some(AirValue::ConstString(ts)), Some(h_arg), Some(val_arg)) = (args.first(), args.get(1), args.get(2)) {
                let el = lctx.layouts.layout_of_intrinsic_type(ts);
                let (h, ht) = lctx.lower_val(builder, h_arg)?;
                let h = lctx.coerce(builder, h, ht, types::I64);
                let slot_ptr = lctx
                    .call_c_import(builder, "arca_glist_push_slot", &[types::I64], Some(lctx.ptr_ty), &[h])?
                    .unwrap();
                store_into_container_slot(builder, slot_ptr, val_arg, &el, lctx)?;
            }
            return Ok(true);
        }
        "__arca_glist_set" => {
            if let (Some(AirValue::ConstString(ts)), Some(h_arg), Some(idx_arg), Some(val_arg)) =
                (args.first(), args.get(1), args.get(2), args.get(3))
            {
                let el = lctx.layouts.layout_of_intrinsic_type(ts);
                let (h, ht) = lctx.lower_val(builder, h_arg)?;
                let (idx, it) = lctx.lower_val(builder, idx_arg)?;
                let h = lctx.coerce(builder, h, ht, types::I64);
                let idx = lctx.coerce(builder, idx, it, types::I64);
                let slot_ptr = lctx
                    .call_c_import(builder, "arca_glist_get_ptr", &[types::I64, types::I64], Some(lctx.ptr_ty), &[h, idx])?
                    .unwrap();
                store_into_container_slot(builder, slot_ptr, val_arg, &el, lctx)?;
            }
            return Ok(true);
        }
        "__arca_glist_get" => {
            if let (Some(t), Some(AirValue::ConstString(ts)), Some(h_arg), Some(idx_arg)) =
                (target, args.first(), args.get(1), args.get(2))
            {
                let el = lctx.layouts.layout_of_intrinsic_type(ts);
                let (h, ht) = lctx.lower_val(builder, h_arg)?;
                let (idx, it) = lctx.lower_val(builder, idx_arg)?;
                let h = lctx.coerce(builder, h, ht, types::I64);
                let idx = lctx.coerce(builder, idx, it, types::I64);
                let src_ptr = lctx
                    .call_c_import(builder, "arca_glist_get_ptr", &[types::I64, types::I64], Some(lctx.ptr_ty), &[h, idx])?
                    .unwrap();
                load_from_container_slot(builder, *t, src_ptr, &el, lctx)?;
            }
            return Ok(true);
        }
        "__arca_glist_pop" => {
            if let (Some(t), Some(AirValue::ConstString(ts)), Some(h_arg)) = (target, args.first(), args.get(1)) {
                let el = lctx.layouts.layout_of_intrinsic_type(ts);
                let (h, ht) = lctx.lower_val(builder, h_arg)?;
                let h = lctx.coerce(builder, h, ht, types::I64);
                let src_ptr = lctx
                    .call_c_import(builder, "arca_glist_pop_ptr", &[types::I64], Some(lctx.ptr_ty), &[h])?
                    .unwrap();
                load_from_container_slot(builder, *t, src_ptr, &el, lctx)?;
            }
            return Ok(true);
        }
        "__arca_gmap_set" => {
            if let (Some(AirValue::ConstString(ts)), Some(h_arg), Some(k_arg), Some(val_arg)) =
                (args.first(), args.get(1), args.get(2), args.get(3))
            {
                let el = lctx.layouts.layout_of_intrinsic_type(ts);
                let (h, ht) = lctx.lower_val(builder, h_arg)?;
                let (k, kt) = lctx.lower_val(builder, k_arg)?;
                let h = lctx.coerce(builder, h, ht, types::I64);
                let k = lctx.coerce(builder, k, kt, lctx.ptr_ty);
                let slot_ptr = lctx
                    .call_c_import(builder, "arca_gmap_set_slot", &[types::I64, lctx.ptr_ty], Some(lctx.ptr_ty), &[h, k])?
                    .unwrap();
                store_into_container_slot(builder, slot_ptr, val_arg, &el, lctx)?;
            }
            return Ok(true);
        }
        "__arca_gmap_get" => {
            if let (Some(t), Some(AirValue::ConstString(ts)), Some(h_arg), Some(k_arg)) =
                (target, args.first(), args.get(1), args.get(2))
            {
                let el = lctx.layouts.layout_of_intrinsic_type(ts);
                let (h, ht) = lctx.lower_val(builder, h_arg)?;
                let (k, kt) = lctx.lower_val(builder, k_arg)?;
                let h = lctx.coerce(builder, h, ht, types::I64);
                let k = lctx.coerce(builder, k, kt, lctx.ptr_ty);
                let src_ptr = lctx
                    .call_c_import(builder, "arca_gmap_get_ptr", &[types::I64, lctx.ptr_ty], Some(lctx.ptr_ty), &[h, k])?
                    .unwrap();
                load_from_container_slot(builder, *t, src_ptr, &el, lctx)?;
            }
            return Ok(true);
        }
        "__arca_gmap_val_at" => {
            if let (Some(t), Some(AirValue::ConstString(ts)), Some(h_arg), Some(idx_arg)) =
                (target, args.first(), args.get(1), args.get(2))
            {
                let el = lctx.layouts.layout_of_intrinsic_type(ts);
                let (h, ht) = lctx.lower_val(builder, h_arg)?;
                let (idx, it) = lctx.lower_val(builder, idx_arg)?;
                let h = lctx.coerce(builder, h, ht, types::I64);
                let idx = lctx.coerce(builder, idx, it, types::I64);
                let src_ptr = lctx
                    .call_c_import(builder, "arca_gmap_val_ptr_at", &[types::I64, types::I64], Some(lctx.ptr_ty), &[h, idx])?
                    .unwrap();
                load_from_container_slot(builder, *t, src_ptr, &el, lctx)?;
            }
            return Ok(true);
        }
        "to_f64" | "__arca_i64_to_f64" => {
            if let (Some(t), Some(arg)) = (target, args.first()) {
                let (v, vt) = lctx.lower_val(builder, arg)?;
                let fv = lctx.coerce(builder, v, vt, types::F64);
                lctx.float_regs.insert(*t);
                lctx.set_reg(builder, *t, fv, types::F64);
            }
            return Ok(true);
        }
        "to_i64" | "__arca_f64_to_i64" => {
            if let (Some(t), Some(arg)) = (target, args.first()) {
                let (v, vt) = lctx.lower_val(builder, arg)?;
                let iv = lctx.coerce(builder, v, vt, types::I64);
                lctx.set_reg(builder, *t, iv, types::I64);
            }
            return Ok(true);
        }
        "parse_f64" => {
            if let (Some(t), Some(arg)) = (target, args.first()) {
                let (s, st) = lctx.lower_val(builder, arg)?;
                let s = lctx.coerce(builder, s, st, lctx.ptr_ty);
                let zero_s = lctx.intern_string(builder, "0")?;
                let zero_p = builder.ins().iconst(lctx.ptr_ty, 0);
                let is_null = builder.ins().icmp(IntCC::Equal, s, zero_p);
                let safe_s = builder.ins().select(is_null, zero_s, s);
                let null_end = builder.ins().iconst(lctx.ptr_ty, 0);
                let res = lctx
                    .call_c_import(builder, "strtod", &[lctx.ptr_ty, lctx.ptr_ty], Some(types::F64), &[safe_s, null_end])?
                    .unwrap();
                lctx.float_regs.insert(*t);
                lctx.set_reg(builder, *t, res, types::F64);
            }
            return Ok(true);
        }
        "f_sin" | "f_cos" | "f_tan" | "f_asin" | "f_acos" | "f_sqrt" | "f_floor" | "f_ceil" | "f_round" | "f_abs" | "f_exp" | "f_log" => {
            if let (Some(t), Some(arg)) = (target, args.first()) {
                let (v, vt) = lctx.lower_val(builder, arg)?;
                let x = lctx.coerce(builder, v, vt, types::F64);
                let res = match fn_name {
                    "f_sqrt" => builder.ins().sqrt(x),
                    "f_floor" => builder.ins().floor(x),
                    "f_ceil" => builder.ins().ceil(x),
                    "f_abs" => builder.ins().fabs(x),
                    _ => {
                        let cfn = &fn_name[2..];
                        lctx.call_c_import(builder, cfn, &[types::F64], Some(types::F64), &[x])?.unwrap()
                    }
                };
                lctx.float_regs.insert(*t);
                lctx.set_reg(builder, *t, res, types::F64);
            }
            return Ok(true);
        }
        "arca_alloc" | "arca_lin_alloc" => {
            let (v, vt) = if let Some(a0) = args.first() { lctx.lower_val(builder, a0)? } else { (builder.ins().iconst(types::I64, 0), types::I64) };
            let n = lctx.coerce(builder, v, vt, types::I64);
            let res = lctx.call_c_import(builder, "arca_lin_alloc", &[types::I64], Some(types::I64), &[n])?.unwrap();
            if let Some(t) = target { lctx.set_reg(builder, *t, res, types::I64); }
            return Ok(true);
        }
        "arca_arena_mark" | "arca_lin_mark" => {
            let res = lctx.call_c_import(builder, "arca_lin_mark", &[], Some(types::I64), &[])?.unwrap();
            if let Some(t) = target { lctx.set_reg(builder, *t, res, types::I64); }
            return Ok(true);
        }
        "arca_mem_heap_ptr" => {
            let res = lctx.call_c_import(builder, "arca_lin_heap_ptr", &[], Some(types::I64), &[])?.unwrap();
            if let Some(t) = target { lctx.set_reg(builder, *t, res, types::I64); }
            return Ok(true);
        }
        "arca_arena_reset" | "arca_lin_reset" if !lctx.extern_sigs.contains_key("arca_arena_reset") => {
            if let Some(a0) = args.first() {
                let (v, vt) = lctx.lower_val(builder, a0)?;
                let m = lctx.coerce(builder, v, vt, types::I64);
                lctx.call_c_import(builder, "arca_lin_reset", &[types::I64], None, &[m])?;
            }
            return Ok(true);
        }
        "arca_mem_zero" => {
            if let (Some(a0), Some(a1)) = (args.first(), args.get(1)) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let (v1, t1) = lctx.lower_val(builder, a1)?;
                let p = lctx.coerce(builder, v0, t0, types::I64);
                let n = lctx.coerce(builder, v1, t1, types::I64);
                lctx.call_c_import(builder, "arca_mem_zero", &[types::I64, types::I64], None, &[p, n])?;
            }
            return Ok(true);
        }
        "arca_mem_copy" => {
            if let (Some(a0), Some(a1), Some(a2)) = (args.first(), args.get(1), args.get(2)) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let (v1, t1) = lctx.lower_val(builder, a1)?;
                let (v2, t2) = lctx.lower_val(builder, a2)?;
                let d = lctx.coerce(builder, v0, t0, types::I64);
                let s = lctx.coerce(builder, v1, t1, types::I64);
                let n = lctx.coerce(builder, v2, t2, types::I64);
                lctx.call_c_import(builder, "arca_mem_copy", &[types::I64, types::I64, types::I64], None, &[d, s, n])?;
            }
            return Ok(true);
        }
        "arca_mem_store_f32" => {
            if let (Some(a0), Some(a1)) = (args.first(), args.get(1)) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let (v1, t1) = lctx.lower_val(builder, a1)?;
                let addr = lctx.coerce(builder, v0, t0, lctx.ptr_ty);
                let fv = lctx.coerce(builder, v1, t1, types::F64);
                let f32v = builder.ins().fdemote(types::F32, fv);
                builder.ins().store(MemFlagsData::new(), f32v, addr, 0);
            }
            return Ok(true);
        }
        "arca_mem_load_f32" => {
            if let (Some(t), Some(a0)) = (target, args.first()) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let addr = lctx.coerce(builder, v0, t0, lctx.ptr_ty);
                let f32v = builder.ins().load(types::F32, MemFlagsData::new(), addr, 0);
                let res = builder.ins().fpromote(types::F64, f32v);
                lctx.float_regs.insert(*t);
                lctx.set_reg(builder, *t, res, types::F64);
            }
            return Ok(true);
        }
        "arca_mem_store_f64" => {
            if let (Some(a0), Some(a1)) = (args.first(), args.get(1)) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let (v1, t1) = lctx.lower_val(builder, a1)?;
                let addr = lctx.coerce(builder, v0, t0, lctx.ptr_ty);
                let fv = lctx.coerce(builder, v1, t1, types::F64);
                builder.ins().store(MemFlagsData::new(), fv, addr, 0);
            }
            return Ok(true);
        }
        "arca_mem_load_f64" => {
            if let (Some(t), Some(a0)) = (target, args.first()) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let addr = lctx.coerce(builder, v0, t0, lctx.ptr_ty);
                let res = builder.ins().load(types::F64, MemFlagsData::new(), addr, 0);
                lctx.float_regs.insert(*t);
                lctx.set_reg(builder, *t, res, types::F64);
            }
            return Ok(true);
        }
        "arca_mem_store_i32" | "arca_mem_store_u32" => {
            if let (Some(a0), Some(a1)) = (args.first(), args.get(1)) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let (v1, t1) = lctx.lower_val(builder, a1)?;
                let addr = lctx.coerce(builder, v0, t0, lctx.ptr_ty);
                let iv = lctx.coerce(builder, v1, t1, types::I64);
                let i32v = builder.ins().ireduce(types::I32, iv);
                builder.ins().store(MemFlagsData::new(), i32v, addr, 0);
            }
            return Ok(true);
        }
        "arca_mem_load_i32" => {
            if let (Some(t), Some(a0)) = (target, args.first()) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let addr = lctx.coerce(builder, v0, t0, lctx.ptr_ty);
                let i32v = builder.ins().load(types::I32, MemFlagsData::new(), addr, 0);
                let res = builder.ins().sextend(types::I64, i32v);
                lctx.set_reg(builder, *t, res, types::I64);
            }
            return Ok(true);
        }
        "arca_mem_load_u32" => {
            if let (Some(t), Some(a0)) = (target, args.first()) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let addr = lctx.coerce(builder, v0, t0, lctx.ptr_ty);
                let i32v = builder.ins().load(types::I32, MemFlagsData::new(), addr, 0);
                let res = builder.ins().uextend(types::I64, i32v);
                lctx.set_reg(builder, *t, res, types::I64);
            }
            return Ok(true);
        }
        "arca_mem_store_u8" => {
            if let (Some(a0), Some(a1)) = (args.first(), args.get(1)) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let (v1, t1) = lctx.lower_val(builder, a1)?;
                let addr = lctx.coerce(builder, v0, t0, lctx.ptr_ty);
                let iv = lctx.coerce(builder, v1, t1, types::I64);
                let u8v = builder.ins().ireduce(types::I8, iv);
                builder.ins().store(MemFlagsData::new(), u8v, addr, 0);
            }
            return Ok(true);
        }
        "arca_mem_load_u8" => {
            if let (Some(t), Some(a0)) = (target, args.first()) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let addr = lctx.coerce(builder, v0, t0, lctx.ptr_ty);
                let u8v = builder.ins().load(types::I8, MemFlagsData::new(), addr, 0);
                let res = builder.ins().uextend(types::I64, u8v);
                lctx.set_reg(builder, *t, res, types::I64);
            }
            return Ok(true);
        }
        "arca_f32_bits" => {
            if let (Some(t), Some(a0)) = (target, args.first()) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let fv = lctx.coerce(builder, v0, t0, types::F64);
                let f32v = builder.ins().fdemote(types::F32, fv);
                let bits = builder.ins().bitcast(types::I32, MemFlagsData::new(), f32v);
                let res = builder.ins().uextend(types::I64, bits);
                lctx.set_reg(builder, *t, res, types::I64);
            }
            return Ok(true);
        }
        "f_atan2" | "f_pow" => {
            if let (Some(t), Some(a0), Some(a1)) = (target, args.first(), args.get(1)) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let (v1, t1) = lctx.lower_val(builder, a1)?;
                let x = lctx.coerce(builder, v0, t0, types::F64);
                let y = lctx.coerce(builder, v1, t1, types::F64);
                let res = lctx.call_c_import(builder, &fn_name[2..], &[types::F64, types::F64], Some(types::F64), &[x, y])?.unwrap();
                lctx.float_regs.insert(*t);
                lctx.set_reg(builder, *t, res, types::F64);
            }
            return Ok(true);
        }
        "f_min" | "f_max" => {
            if let (Some(t), Some(a0), Some(a1)) = (target, args.first(), args.get(1)) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let (v1, t1) = lctx.lower_val(builder, a1)?;
                let x = lctx.coerce(builder, v0, t0, types::F64);
                let y = lctx.coerce(builder, v1, t1, types::F64);
                let cc = if fn_name == "f_min" { FloatCC::LessThan } else { FloatCC::GreaterThan };
                let cmp = builder.ins().fcmp(cc, x, y);
                let res = builder.ins().select(cmp, x, y);
                lctx.float_regs.insert(*t);
                lctx.set_reg(builder, *t, res, types::F64);
            }
            return Ok(true);
        }
        "f_clamp" => {
            if let (Some(t), Some(a0), Some(a1), Some(a2)) = (target, args.first(), args.get(1), args.get(2)) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let (v1, t1) = lctx.lower_val(builder, a1)?;
                let (v2, t2) = lctx.lower_val(builder, a2)?;
                let x = lctx.coerce(builder, v0, t0, types::F64);
                let lo = lctx.coerce(builder, v1, t1, types::F64);
                let hi = lctx.coerce(builder, v2, t2, types::F64);
                let c_lo = builder.ins().fcmp(FloatCC::LessThan, x, lo);
                let tmp = builder.ins().select(c_lo, lo, x);
                let c_hi = builder.ins().fcmp(FloatCC::GreaterThan, tmp, hi);
                let res = builder.ins().select(c_hi, hi, tmp);
                lctx.float_regs.insert(*t);
                lctx.set_reg(builder, *t, res, types::F64);
            }
            return Ok(true);
        }
        "min" | "max" => {
            if let (Some(t), Some(a0), Some(a1)) = (target, args.first(), args.get(1)) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let (v1, t1) = lctx.lower_val(builder, a1)?;
                let x = lctx.coerce(builder, v0, t0, types::I64);
                let y = lctx.coerce(builder, v1, t1, types::I64);
                let cc = if fn_name == "min" { IntCC::SignedLessThan } else { IntCC::SignedGreaterThan };
                let cmp = builder.ins().icmp(cc, x, y);
                let res = builder.ins().select(cmp, x, y);
                lctx.set_reg(builder, *t, res, types::I64);
            }
            return Ok(true);
        }
        "clamp" => {
            if let (Some(t), Some(a0), Some(a1), Some(a2)) = (target, args.first(), args.get(1), args.get(2)) {
                let (v0, t0) = lctx.lower_val(builder, a0)?;
                let (v1, t1) = lctx.lower_val(builder, a1)?;
                let (v2, t2) = lctx.lower_val(builder, a2)?;
                let x = lctx.coerce(builder, v0, t0, types::I64);
                let lo = lctx.coerce(builder, v1, t1, types::I64);
                let hi = lctx.coerce(builder, v2, t2, types::I64);
                let c_lo = builder.ins().icmp(IntCC::SignedLessThan, x, lo);
                let tmp = builder.ins().select(c_lo, lo, x);
                let c_hi = builder.ins().icmp(IntCC::SignedGreaterThan, tmp, hi);
                let res = builder.ins().select(c_hi, hi, tmp);
                lctx.set_reg(builder, *t, res, types::I64);
            }
            return Ok(true);
        }
        "expect" | "__enum_tag" => {
            if let (Some(t), Some(a0)) = (target, args.first()) {
                let (v, vt) = lctx.lower_val(builder, a0)?;
                lctx.set_reg(builder, *t, v, vt);
            }
            return Ok(true);
        }
        "fail" => {
            if let Some(t) = target {
                let slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    LayoutTable::EU_SIZE,
                    3,
                ));
                let addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                lctx.emit_zero(builder, addr, LayoutTable::EU_SIZE)?;
                let one = builder.ins().iconst(types::I8, 1);
                builder.ins().store(MemFlagsData::new(), one, addr, LayoutTable::EU_OFF_IS_ERR);
                let err_v = if let Some(a0) = args.first() {
                    let (v, vt) = lctx.lower_val(builder, a0)?;
                    lctx.coerce(builder, v, vt, types::I64)
                } else {
                    lctx.intern_string(builder, "error")?
                };
                builder.ins().store(MemFlagsData::new(), err_v, addr, LayoutTable::EU_OFF_ERR);
                lctx.agg_regs.insert(*t, (None, LayoutTable::EU_SIZE));
                lctx.set_reg(builder, *t, addr, lctx.ptr_ty);
            }
            return Ok(true);
        }
        "__arca_eu_into_err" => {
            if let (Some(t), Some(a0)) = (target, args.first()) {
                let (src, _) = lctx.lower_val(builder, a0)?;
                let slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    LayoutTable::EU_SIZE,
                    3,
                ));
                let addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
                lctx.emit_zero(builder, addr, LayoutTable::EU_SIZE)?;
                let one = builder.ins().iconst(types::I8, 1);
                builder.ins().store(MemFlagsData::new(), one, addr, LayoutTable::EU_OFF_IS_ERR);
                let err_v = builder.ins().load(types::I64, MemFlagsData::new(), src, LayoutTable::EU_OFF_ERR);
                builder.ins().store(MemFlagsData::new(), err_v, addr, LayoutTable::EU_OFF_ERR);
                lctx.agg_regs.insert(*t, (None, LayoutTable::EU_SIZE));
                lctx.set_reg(builder, *t, addr, lctx.ptr_ty);
            }
            return Ok(true);
        }
        "__arca_eu_is_err" => {
            if let (Some(t), Some(a0)) = (target, args.first()) {
                let (src, _) = lctx.lower_val(builder, a0)?;
                let b = builder.ins().load(types::I8, MemFlagsData::new(), src, LayoutTable::EU_OFF_IS_ERR);
                lctx.set_reg(builder, *t, b, types::I8);
            }
            return Ok(true);
        }
        "__arca_eu_unwrap" => {
            if let (Some(t), Some(a0)) = (target, args.first()) {
                let (src, _) = lctx.lower_val(builder, a0)?;
                let lty = if lctx.float_regs.contains(t) { types::F64 } else { types::I64 };
                let ok_v = builder.ins().load(lty, MemFlagsData::new(), src, LayoutTable::EU_OFF_OK);
                lctx.set_reg(builder, *t, ok_v, lty);
            }
            return Ok(true);
        }
        "info" | "warn" | "error" | "debug" => {
            if let Some(a0) = args.first() {
                let (v, vt) = lctx.lower_val(builder, a0)?;
                let cv = lctx.coerce(builder, v, vt, lctx.ptr_ty);
                lctx.call_c_import(builder, "arca_print_string", &[lctx.ptr_ty], None, &[cv])?;
                let nl = builder.ins().iconst(types::I32, 10);
                lctx.call_c_import(builder, "putchar", &[types::I32], Some(types::I32), &[nl])?;
            }
            return Ok(true);
        }
        n if n.ends_with("elapsed_ms") || n.ends_with("elapsed_ns") => {
            if let (Some(t), Some(a0)) = (target, args.first()) {
                let (start, st) = lctx.lower_val(builder, a0)?;
                let start = lctx.coerce(builder, start, st, types::I64);
                let now = lctx.call_c_import(builder, "arca_time_ns", &[], Some(types::I64), &[])?.unwrap();
                let diff = builder.ins().isub(now, start);
                let res = if n.ends_with("elapsed_ms") {
                    builder.ins().sdiv_imm_s(diff, 1_000_000)
                } else {
                    diff
                };
                lctx.set_reg(builder, *t, res, types::I64);
            }
            return Ok(true);
        }
        _ => {}
    }
    Ok(false)
}

fn store_into_container_slot(
    builder: &mut FunctionBuilder,
    slot_ptr: Value,
    val_arg: &AirValue,
    el: &crate::layout::ElemLayout,
    lctx: &mut FnLowerCtx,
) -> Result<(), String> {
    let zero = builder.ins().iconst(lctx.ptr_ty, 0);
    let ok_bb = builder.create_block();
    let done_bb = builder.create_block();
    let is_non_null = builder.ins().icmp(IntCC::NotEqual, slot_ptr, zero);
    builder.ins().brif(is_non_null, ok_bb, &[], done_bb, &[]);

    builder.switch_to_block(ok_bb);
    builder.seal_block(ok_bb);
    let (v, vt) = lctx.lower_val(builder, val_arg)?;
    if el.is_aggregate {
        lctx.emit_memcpy(builder, slot_ptr, v, el.size)?;
    } else if el.is_string {
        let s = lctx.coerce(builder, v, vt, lctx.ptr_ty);
        let owned = lctx
            .call_c_import(builder, "arca_str_own", &[lctx.ptr_ty], Some(lctx.ptr_ty), &[s])?
            .unwrap();
        builder.ins().store(MemFlagsData::new(), owned, slot_ptr, 0);
    } else {
        let cv = lctx.coerce(builder, v, vt, el.cl_ty);
        builder.ins().store(MemFlagsData::new(), cv, slot_ptr, 0);
    }
    builder.ins().jump(done_bb, &[]);

    builder.switch_to_block(done_bb);
    builder.seal_block(done_bb);
    Ok(())
}

fn load_from_container_slot(
    builder: &mut FunctionBuilder,
    target: RegisterId,
    src_ptr: Value,
    el: &crate::layout::ElemLayout,
    lctx: &mut FnLowerCtx,
) -> Result<(), String> {
    let zero = builder.ins().iconst(lctx.ptr_ty, 0);
    let is_non_null = builder.ins().icmp(IntCC::NotEqual, src_ptr, zero);

    if el.is_aggregate {
        let sz = el.size.max(8);
        let dst_slot = builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            sz,
            align_shift(el.align),
        ));
        let dst = builder.ins().stack_addr(lctx.ptr_ty, dst_slot, 0);
        lctx.emit_zero(builder, dst, sz)?;

        let copy_bb = builder.create_block();
        let done_bb = builder.create_block();
        builder.ins().brif(is_non_null, copy_bb, &[], done_bb, &[]);

        builder.switch_to_block(copy_bb);
        builder.seal_block(copy_bb);
        lctx.emit_memcpy(builder, dst, src_ptr, sz)?;
        builder.ins().jump(done_bb, &[]);

        builder.switch_to_block(done_bb);
        builder.seal_block(done_bb);
        lctx.agg_regs.insert(target, (el.struct_name.clone(), sz));
        lctx.set_reg(builder, target, dst, lctx.ptr_ty);
    } else {
        let load_bb = builder.create_block();
        let null_bb = builder.create_block();
        let done_bb = builder.create_block();
        builder.append_block_param(done_bb, el.cl_ty);

        builder.ins().brif(is_non_null, load_bb, &[], null_bb, &[]);

        builder.switch_to_block(load_bb);
        builder.seal_block(load_bb);
        let lv = builder.ins().load(el.cl_ty, MemFlagsData::new(), src_ptr, 0);
        builder.ins().jump(done_bb, &[lv.into()]);

        builder.switch_to_block(null_bb);
        builder.seal_block(null_bb);
        let zv = if el.cl_ty == types::F64 {
            builder.ins().f64const(0.0)
        } else if el.cl_ty == types::F32 {
            builder.ins().f32const(0.0)
        } else if el.is_string {
            lctx.intern_string(builder, "")?
        } else {
            builder.ins().iconst(el.cl_ty, 0)
        };
        builder.ins().jump(done_bb, &[zv.into()]);

        builder.switch_to_block(done_bb);
        builder.seal_block(done_bb);
        let res = builder.block_params(done_bb)[0];
        if el.is_string { lctx.str_regs.insert(target); }
        if el.cl_ty == types::F64 { lctx.float_regs.insert(target); }
        if el.cl_ty == types::I32 { lctx.i32_regs.insert(target); }
        lctx.set_reg(builder, target, res, el.cl_ty);
    }
    Ok(())
}

fn lower_call(
    builder: &mut FunctionBuilder,
    target: &Option<RegisterId>,
    fn_name: &str,
    args: &[AirValue],
    lctx: &mut FnLowerCtx,
) -> Result<(), String> {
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
    if lower_intrinsic_call(builder, target, fn_name, args, lctx)? {
        return Ok(());
    }

    // Call to an Arca function defined in this module
    if let Some(fid) = lctx.func_ids.get(fn_name).copied() {
        let sig = lctx.fn_sigs[fn_name].clone();
        let has_sret = lctx.fn_has_sret.contains(fn_name);
        let mut cargs = Vec::with_capacity(args.len() + usize::from(has_sret));

        let sret_info = if has_sret {
            let rty = lctx.fn_ret_types.get(fn_name).cloned().unwrap_or(Type::Unknown);
            let el = lctx.layouts.layout_of_type(&rty);
            let sz = el.size.max(8);
            let slot = builder.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                sz,
                align_shift(el.align),
            ));
            let addr = builder.ins().stack_addr(lctx.ptr_ty, slot, 0);
            cargs.push(addr);
            Some((addr, el.struct_name, sz))
        } else {
            None
        };

        let p_off = usize::from(has_sret);
        for (i, a) in args.iter().enumerate() {
            let (v, vt) = lctx.lower_val(builder, a)?;
            let pt = sig.params.get(i + p_off).map(|p| p.value_type).unwrap_or(vt);
            cargs.push(lctx.coerce(builder, v, vt, pt));
        }

        let fref = lctx.module.declare_func_in_func(fid, builder.func);
        let call = builder.ins().call(fref, &cargs);

        if let Some((addr, sname, sz)) = sret_info {
            if let Some(t) = target {
                lctx.agg_regs.insert(*t, (sname, sz));
                lctx.set_reg(builder, *t, addr, lctx.ptr_ty);
            }
        } else if let (Some(t), Some(res)) = (target, builder.inst_results(call).first().copied()) {
            let rt = sig.returns.first().map(|r| r.value_type).unwrap_or(types::I64);
            let is_unsigned_narrow = matches!(
                lctx.fn_ret_types.get(fn_name),
                Some(Type::Primitive(PrimitiveType::U8 | PrimitiveType::U16 | PrimitiveType::U32))
            );
            if is_unsigned_narrow && rt.is_int() && rt.bits() < 64 {
                let ext = builder.ins().uextend(types::I64, res);
                lctx.set_reg(builder, *t, ext, types::I64);
            } else {
                if rt == types::F64 { lctx.float_regs.insert(*t); }
                if rt == types::I32 { lctx.i32_regs.insert(*t); }
                lctx.set_reg(builder, *t, res, rt);
            }
        }
        return Ok(());
    }

    // External C / runtime / FFI function call
    let c_sym = c_sym_for_builtin(fn_name).unwrap_or(fn_name);
    let decl_sig = lctx.extern_sigs.get(fn_name).cloned();
    let mut lowered = Vec::with_capacity(args.len());
    let mut param_tys = Vec::with_capacity(args.len());
    for (i, a) in args.iter().enumerate() {
        let (v, vt) = lctx.lower_val(builder, a)?;
        let pt = decl_sig
            .as_ref()
            .and_then(|(ps, _)| ps.get(i))
            .and_then(|ann| ann_to_cl(ann, lctx.ptr_ty))
            .unwrap_or_else(|| {
                if c_sym == "arca_bool_to_str" && i == 0 {
                    types::I32
                } else if (c_sym == "arca_int_to_str" || c_sym == "arca_print_int" || c_sym == "arca_sleep_ms") && i == 0 {
                    types::I64
                } else if c_sym == "arca_exit" && i == 0 {
                    types::I32
                } else if c_sym == "arca_f64_to_str" && i == 0 {
                    types::F64
                } else if c_sym == "arca_str_slice" && i == 1 {
                    types::I32
                } else {
                    vt
                }
            });
        param_tys.push(pt);
        lowered.push(lctx.coerce(builder, v, vt, pt));
    }
    let ret_ty = match c_sym {
        "arca_int_to_str"
        | "arca_f64_to_str"
        | "arca_bool_to_str"
        | "arca_str_trim"
        | "arca_str_slice"
        | "arca_env_get"
        | "arca_current_dir"
        | "arca_stdin_read_line"
        | "arca_os_arch"
        | "arca_str_format"
        | "arca_str_split"
        | "arca_str_replace"
        | "arca_path_extension"
        | "arca_path_filename"
        | "arca_path_parent"
        | "arca_path_normalize"
        | "arca_path_join"
        | "arca_json_stringify" => Some(lctx.ptr_ty),
        "arca_print_string"
        | "arca_print_int"
        | "arca_sleep_ms"
        | "arca_env_set"
        | "arca_stdout_write"
        | "arca_stderr_write"
        | "arca_exit" => None,
        "arca_parse_int" | "arca_starts_with" | "arca_ends_with" | "arca_str_contains" | "arca_os_cpu_count" => Some(types::I32),
        _ => match &decl_sig {
            Some((_, None)) => None,
            Some((_, Some(ann))) => ann_to_cl(ann, lctx.ptr_ty),
            None => {
                if target.is_some() { Some(types::I64) } else { None }
            }
        },
    };
    if let Some(res) = lctx.call_c_import(builder, c_sym, &param_tys, ret_ty, &lowered)? {
        if let Some(t) = target {
            let rt = ret_ty.unwrap_or(types::I64);
            let is_unsigned_narrow = matches!(
                decl_sig.as_ref().and_then(|(_, r)| r.as_ref()),
                Some(TypeAnnotation::Named(n)) if matches!(n.as_str(), "u8" | "u16" | "u32")
            );
            if is_unsigned_narrow && rt.is_int() && rt.bits() < 64 {
                let ext = builder.ins().uextend(types::I64, res);
                lctx.set_reg(builder, *t, ext, types::I64);
            } else {
                if rt == types::F64 { lctx.float_regs.insert(*t); }
                if rt == types::I32 { lctx.i32_regs.insert(*t); }
                lctx.set_reg(builder, *t, res, rt);
            }
        }
    }
    Ok(())
}

fn lower_terminator(
    builder: &mut FunctionBuilder,
    term: &AirTerminator,
    blocks: &HashMap<BlockId, Block>,
    ret_type: &Type,
    lctx: &mut FnLowerCtx,
    eu_regs: &std::collections::HashSet<RegisterId>,
) -> Result<(), String> {
    match term {
        AirTerminator::Br(target) => {
            builder.ins().jump(blocks[target], &[]);
        }
        AirTerminator::CondBr { cond, then_block, else_block } => {
            let (cv, _) = lctx.lower_val(builder, cond)?;
            builder.ins().brif(cv, blocks[then_block], &[], blocks[else_block], &[]);
        }
        AirTerminator::Ret(None) => {
            if let Some(sret) = lctx.sret_ptr {
                let sz = lctx.layouts.layout_of_type(ret_type).size.max(8);
                lctx.emit_zero(builder, sret, sz)?;
                builder.ins().return_(&[]);
            } else if matches!(ret_type, Type::Primitive(PrimitiveType::Void)) {
                builder.ins().return_(&[]);
            } else {
                let rt = cl_type(ret_type, lctx.ptr_ty).unwrap_or(types::I64);
                let z = if rt == types::F64 {
                    builder.ins().f64const(0.0)
                } else if rt == types::F32 {
                    builder.ins().f32const(0.0)
                } else {
                    builder.ins().iconst(rt, 0)
                };
                builder.ins().return_(&[z]);
            }
        }
        AirTerminator::Ret(Some(v)) => {
            if let Some(sret) = lctx.sret_ptr {
                if let Type::ErrorUnion(variants) = ret_type {
                    let is_already_eu = matches!(v, AirValue::Register(r) if eu_regs.contains(r));
                    if is_already_eu {
                        let (src, _) = lctx.lower_val(builder, v)?;
                        lctx.emit_memcpy(builder, sret, src, LayoutTable::EU_SIZE)?;
                    } else {
                        // Wrap an `ok` scalar/pointer/struct value into `{ is_err: 0, ok: v, err: 0 }`
                        lctx.emit_zero(builder, sret, LayoutTable::EU_SIZE)?;
                        let (rv, vt) = lctx.lower_val(builder, v)?;
                        let ok_agg_sz = variants
                            .first()
                            .map(|ok_t| lctx.layouts.layout_of_type(ok_t))
                            .filter(|el| el.is_aggregate)
                            .map(|el| el.size.max(8));
                        if let Some(sz) = ok_agg_sz {
                            // Heap-copy aggregate `ok` payload so it never dangles past this stack frame!
                            let sz_val = builder.ins().iconst(lctx.ptr_ty, sz as i64);
                            let heap = lctx
                                .call_c_import(builder, "malloc", &[lctx.ptr_ty], Some(lctx.ptr_ty), &[sz_val])?
                                .unwrap();
                            lctx.emit_memcpy(builder, heap, rv, sz)?;
                            let hp = lctx.coerce(builder, heap, lctx.ptr_ty, types::I64);
                            builder.ins().store(MemFlagsData::new(), hp, sret, LayoutTable::EU_OFF_OK);
                        } else if vt == types::F64 {
                            builder.ins().store(MemFlagsData::new(), rv, sret, LayoutTable::EU_OFF_OK);
                        } else if vt == types::F32 {
                            let fv = builder.ins().fpromote(types::F64, rv);
                            builder.ins().store(MemFlagsData::new(), fv, sret, LayoutTable::EU_OFF_OK);
                        } else {
                            let iv = lctx.coerce(builder, rv, vt, types::I64);
                            builder.ins().store(MemFlagsData::new(), iv, sret, LayoutTable::EU_OFF_OK);
                        }
                    }
                    builder.ins().return_(&[]);
                } else {
                    let sz = lctx.layouts.layout_of_type(ret_type).size.max(8);
                    let (src, _) = lctx.lower_val(builder, v)?;
                    lctx.emit_memcpy(builder, sret, src, sz)?;
                    builder.ins().return_(&[]);
                }
            } else {
                let (rv, vt) = lctx.lower_val(builder, v)?;
                if let Some(rt) = cl_type(ret_type, lctx.ptr_ty) {
                    let cv = lctx.coerce(builder, rv, vt, rt);
                    builder.ins().return_(&[cv]);
                } else {
                    builder.ins().return_(&[]);
                }
            }
        }
        AirTerminator::Unreachable => {
            let msg = lctx.intern_string(builder, "entered unreachable code")?;
            let _ = lctx.call_c_import(builder, "arca_panic", &[lctx.ptr_ty], None, &[msg]);
            builder.ins().trap(TrapCode::unwrap_user(1));
        }
    }
    Ok(())
}
