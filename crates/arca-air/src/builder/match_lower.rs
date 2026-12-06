//! Match expression lowering (plain tags, literals, and payload-carrying enum destructuring).

use super::{enum_payload_slot, hir_type_to_air_type, AirBuilder, LoweringCtx};
use crate::nodes::*;
use arca_ast::{LiteralKind, Pattern};
use arca_hir::*;
use arca_typechecker::{PrimitiveType, Type};
use std::collections::HashMap;

impl AirBuilder {
    pub(crate) fn lower_match(
        &mut self,
        value: &HirExpr,
        arms: &[HirMatchArm],
        ctx: &mut LoweringCtx,
        var_map: &mut HashMap<String, RegisterId>,
    ) -> AirValue {
        let match_val = self.lower_expr(value, ctx, var_map);
        let result_slot = self.fresh_reg();
        let alloca_block_idx = ctx.blocks.len();
        let alloca_instr_idx = ctx.current.instrs.len();
        ctx.current.push(AirInstruction::Alloca { target: result_slot, ty: Type::Primitive(PrimitiveType::I64) });
        let merge_block = self.fresh_block();
        let mut arm_ty: Option<Type> = None;
        let mut arm_struct: Option<String> = None;

        if arms.is_empty() {
            ctx.current.push(AirInstruction::Store { ptr: result_slot, val: AirValue::ConstInt(0) });
            ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), merge_block);
        } else {
            let pre_match_vars = var_map.clone();
            for (i, arm) in arms.iter().enumerate() {
                *var_map = pre_match_vars.clone();
                let body_block = self.fresh_block();
                let next_test_block = if i + 1 < arms.len() { self.fresh_block() } else { merge_block };
                match &arm.pattern {
                    Pattern::Literal(lit) => {
                        let lit_val = match lit {
                            LiteralKind::Int(n) => AirValue::ConstInt(*n),
                            LiteralKind::Bool(b) => AirValue::ConstBool(*b),
                            LiteralKind::String(s) => AirValue::ConstString(s.clone()),
                            _ => AirValue::ConstInt(0),
                        };
                        let cmp_reg = self.fresh_reg();
                        ctx.current.push(AirInstruction::Binary {
                            target: cmp_reg,
                            op: arca_ast::BinaryOp::Equal,
                            left: match_val.clone(),
                            right: lit_val,
                        });
                        ctx.set_terminator_and_switch(
                            AirTerminator::CondBr { cond: AirValue::Register(cmp_reg), then_block: body_block, else_block: next_test_block },
                            body_block,
                        );
                    }
                    Pattern::Variant { enum_name, variant, inner } => {
                        let tag = enum_name
                            .as_ref()
                            .and_then(|ename| self.enum_map.get(ename).and_then(|v| v.get(variant)).copied())
                            .or_else(|| self.enum_map.values().find_map(|v| v.get(variant).copied()))
                            .unwrap_or(0);
                        let is_payload_enum = enum_name
                            .as_ref()
                            .map(|ename| self.enum_payloads.contains_key(ename.as_str()))
                            .unwrap_or(false);
                        let payload_ann = enum_name
                            .as_ref()
                            .and_then(|ename| self.enum_payloads.get(ename))
                            .and_then(|m| m.get(variant))
                            .cloned();
                        let cmp_left = if is_payload_enum {
                            if let AirValue::Register(obj) = &match_val {
                                let tag_reg = self.fresh_reg();
                                ctx.current.push(AirInstruction::FieldLoad {
                                    target: tag_reg,
                                    object: *obj,
                                    field: "tag".to_string(),
                                });
                                ctx.reg_types.insert(tag_reg, Type::Primitive(PrimitiveType::I64));
                                AirValue::Register(tag_reg)
                            } else {
                                match_val.clone()
                            }
                        } else {
                            match_val.clone()
                        };
                        let cmp_reg = self.fresh_reg();
                        ctx.current.push(AirInstruction::Binary {
                            target: cmp_reg,
                            op: arca_ast::BinaryOp::Equal,
                            left: cmp_left,
                            right: AirValue::ConstInt(tag),
                        });
                        ctx.set_terminator_and_switch(
                            AirTerminator::CondBr { cond: AirValue::Register(cmp_reg), then_block: body_block, else_block: next_test_block },
                            body_block,
                        );
                        for pat in inner {
                            if let Pattern::Identifier(pname) = pat {
                                if pname != "_" {
                                    if let (Some(ann), AirValue::Register(obj)) = (&payload_ann, &match_val) {
                                        let load_reg = self.fresh_reg();
                                        ctx.current.push(AirInstruction::FieldLoad {
                                            target: load_reg,
                                            object: *obj,
                                            field: enum_payload_slot(ann).to_string(),
                                        });
                                        let load_ty = hir_type_to_air_type(ann);
                                        ctx.reg_types.insert(load_reg, load_ty.clone());
                                        let ptr_reg = self.fresh_reg();
                                        ctx.current.push(AirInstruction::Alloca { target: ptr_reg, ty: load_ty.clone() });
                                        ctx.slot_types.insert(ptr_reg, load_ty);
                                        ctx.current.push(AirInstruction::Store { ptr: ptr_reg, val: AirValue::Register(load_reg) });
                                        var_map.insert(pname.clone(), ptr_reg);
                                    } else {
                                        let ptr_reg = self.fresh_reg();
                                        ctx.current.push(AirInstruction::Alloca { target: ptr_reg, ty: Type::Primitive(PrimitiveType::I64) });
                                        ctx.current.push(AirInstruction::Store { ptr: ptr_reg, val: match_val.clone() });
                                        var_map.insert(pname.clone(), ptr_reg);
                                    }
                                }
                            }
                        }
                    }
                    Pattern::Identifier(name) if name != "_" => {
                        if let Some(tag) = self.enum_map.values().find_map(|v| v.get(name).copied()) {
                            let cmp_reg = self.fresh_reg();
                            ctx.current.push(AirInstruction::Binary {
                                target: cmp_reg,
                                op: arca_ast::BinaryOp::Equal,
                                left: match_val.clone(),
                                right: AirValue::ConstInt(tag),
                            });
                            ctx.set_terminator_and_switch(
                                AirTerminator::CondBr { cond: AirValue::Register(cmp_reg), then_block: body_block, else_block: next_test_block },
                                body_block,
                            );
                        } else {
                            let ptr_reg = self.fresh_reg();
                            ctx.current.push(AirInstruction::Alloca { target: ptr_reg, ty: Type::Primitive(PrimitiveType::I64) });
                            ctx.current.push(AirInstruction::Store { ptr: ptr_reg, val: match_val.clone() });
                            var_map.insert(name.clone(), ptr_reg);
                            ctx.set_terminator_and_switch(AirTerminator::Br(body_block), body_block);
                        }
                    }
                    _ => ctx.set_terminator_and_switch(AirTerminator::Br(body_block), body_block),
                }
                let arm_val = self.lower_expr(&arm.body, ctx, var_map);
                let (v_ty, v_struct) = self.value_type_and_struct(&arm_val, ctx);
                if arm_ty.is_none() { arm_ty = v_ty; }
                if arm_struct.is_none() { arm_struct = v_struct; }
                ctx.current.push(AirInstruction::Store { ptr: result_slot, val: arm_val });
                ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), next_test_block);
            }
            *var_map = pre_match_vars;
        }
        let load_ty = arm_ty.unwrap_or(Type::Primitive(PrimitiveType::I64));
        if let Some(blk) = ctx.blocks.get_mut(alloca_block_idx) {
            if let Some(AirInstruction::Alloca { ty: aty, .. }) = blk.instructions.get_mut(alloca_instr_idx) {
                *aty = load_ty.clone();
            }
        }
        ctx.slot_types.insert(result_slot, load_ty.clone());
        let loaded = self.fresh_reg();
        ctx.current.push(AirInstruction::Load { target: loaded, ptr: result_slot, ty: load_ty.clone() });
        ctx.reg_types.insert(loaded, load_ty);
        if let Some(sname) = arm_struct {
            ctx.reg_structs.insert(loaded, sname);
        }
        AirValue::Register(loaded)
    }
}
