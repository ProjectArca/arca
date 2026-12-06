//! Control-flow lowering: if/else, match, loops, try/catch, spawn.

use super::{AirBuilder, LoweringCtx};
use crate::nodes::*;
use arca_ast::{LiteralKind, Pattern};
use arca_hir::*;
use arca_typechecker::{PrimitiveType, Type};
use std::collections::HashMap;

impl AirBuilder {
    pub(crate) fn emit_try_pops(&mut self, ctx: &mut LoweringCtx, count: usize) {
        for _ in 0..count {
            ctx.current.push(AirInstruction::Call { target: None, fn_name: "__arca_try_pop".to_string(), args: vec![] });
        }
    }

    pub(crate) fn lower_try(&mut self, body: &HirBlock, catch_var: Option<&str>, catch_body: Option<&HirBlock>,
                 ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let int64 = Type::Primitive(PrimitiveType::I64);
        let err_slot = self.fresh_reg();
        ctx.current.push(AirInstruction::Alloca { target: err_slot, ty: int64.clone() });
        ctx.current.push(AirInstruction::Store { ptr: err_slot, val: AirValue::ConstInt(0) });
        let result_slot = self.fresh_reg();
        ctx.current.push(AirInstruction::Alloca { target: result_slot, ty: int64.clone() });

        let try_block = self.fresh_block();
        let handler_block = self.fresh_block();
        let merge_block = self.fresh_block();

        ctx.current.push(AirInstruction::Call {
            target: Some(self.fresh_reg()),
            fn_name: "__arca_try_push".to_string(),
            args: vec![AirValue::ConstInt(handler_block.0 as i64), AirValue::Register(err_slot)],
        });
        let armed = self.fresh_reg();
        ctx.current.push(AirInstruction::Call { target: Some(armed), fn_name: "__arca_setjmp".to_string(), args: vec![] });
        ctx.set_terminator_and_switch(
            AirTerminator::CondBr { cond: AirValue::Register(armed), then_block: try_block, else_block: handler_block },
            try_block,
        );

        let body_map = var_map.clone();
        ctx.try_depth += 1;
        for stmt in &body.statements { self.lower_stmt(stmt, ctx, var_map); }
        let body_val = body.final_expr.as_ref().map(|fe| self.lower_expr(fe, ctx, var_map)).unwrap_or(AirValue::ConstInt(0));
        ctx.try_depth -= 1;
        ctx.current.push(AirInstruction::Store { ptr: result_slot, val: body_val });
        self.emit_try_pops(ctx, 1);
        ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), handler_block);
        *var_map = body_map;

        let thrown = self.fresh_reg();
        ctx.current.push(AirInstruction::Call { target: Some(thrown), fn_name: "__arca_try_value".to_string(), args: vec![] });
        ctx.current.push(AirInstruction::Store { ptr: err_slot, val: AirValue::Register(thrown) });
        self.emit_try_pops(ctx, 1);

        if let Some(handler) = catch_body {
            let handler_map = var_map.clone();
            if let Some(name) = catch_var {
                let slot = self.fresh_reg();
                ctx.current.push(AirInstruction::Alloca { target: slot, ty: int64.clone() });
                var_map.insert(name.to_string(), slot);
                let value = self.fresh_reg();
                ctx.current.push(AirInstruction::Load { target: value, ptr: err_slot, ty: int64.clone() });
                ctx.current.push(AirInstruction::Store { ptr: slot, val: AirValue::Register(value) });
            }
            for stmt in &handler.statements { self.lower_stmt(stmt, ctx, var_map); }
            let handler_val = handler.final_expr.as_ref().map(|fe| self.lower_expr(fe, ctx, var_map)).unwrap_or(AirValue::ConstInt(0));
            ctx.current.push(AirInstruction::Store { ptr: result_slot, val: handler_val });
            ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), merge_block);
            *var_map = handler_map;
        } else {
            let value = self.fresh_reg();
            ctx.current.push(AirInstruction::Load { target: value, ptr: err_slot, ty: int64.clone() });
            ctx.current.push(AirInstruction::Call { target: None, fn_name: "__arca_throw".to_string(), args: vec![AirValue::Register(value)] });
            ctx.set_terminator_and_switch(AirTerminator::Unreachable, merge_block);
        }

        let loaded = self.fresh_reg();
        ctx.current.push(AirInstruction::Load { target: loaded, ptr: result_slot, ty: int64 });
        AirValue::Register(loaded)
    }

    fn find_captured_var(expr: &HirExpr, var_map: &HashMap<String, RegisterId>) -> Option<String> {
        match expr {
            HirExpr::VarRef(vname) if var_map.contains_key(vname) => Some(vname.clone()),
            HirExpr::Call { callee, args } => Self::find_captured_var(callee, var_map)
                .or_else(|| args.iter().find_map(|a| Self::find_captured_var(a, var_map))),
            HirExpr::Member { object, .. } => Self::find_captured_var(object, var_map),
            HirExpr::Binary { left, right, .. } => {
                Self::find_captured_var(left, var_map).or_else(|| Self::find_captured_var(right, var_map))
            }
            HirExpr::Unary { expr, .. } | HirExpr::Borrow(expr) | HirExpr::Throw(expr) => {
                Self::find_captured_var(expr, var_map)
            }
            _ => None,
        }
    }

    pub(crate) fn lower_spawn(&mut self, body: &HirBlock, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let wrapper_name = format!("__arca_spawn_wrapper_{}", self.spawn_counter);
        self.spawn_counter += 1;

        let mut captured_var: Option<(String, AirValue)> = None;
        let mut exprs_to_check: Vec<&HirExpr> = body.statements.iter().filter_map(|s| match s {
            HirStmt::Expr(expr) => Some(expr),
            _ => None,
        }).collect();
        if let Some(fe) = &body.final_expr { exprs_to_check.push(fe); }

        for expr in exprs_to_check {
            if let Some(vname) = Self::find_captured_var(expr, var_map) {
                let val = self.lower_expr(&HirExpr::VarRef(vname.clone()), ctx, var_map);
                captured_var = Some((vname, val));
                break;
            }
        }

        let entry_id = self.fresh_block();
        let mut wrapper_ctx = LoweringCtx::new(entry_id);
        let mut wrapper_var_map = HashMap::new();

        let p0 = self.fresh_reg();
        wrapper_ctx.param_regs.push(p0);
        let arg_val = if let Some((vname, val)) = captured_var {
            let slot = self.fresh_reg();
            wrapper_ctx.current.push(AirInstruction::Alloca { target: slot, ty: Type::Primitive(PrimitiveType::I64) });
            wrapper_ctx.current.push(AirInstruction::Store { ptr: slot, val: AirValue::Register(p0) });
            wrapper_var_map.insert(vname, slot);
            val
        } else {
            AirValue::ConstInt(0)
        };

        for stmt in &body.statements { self.lower_stmt(stmt, &mut wrapper_ctx, &mut wrapper_var_map); }
        let ret_val = body.final_expr.as_ref()
            .map(|fe| self.lower_expr(fe, &mut wrapper_ctx, &mut wrapper_var_map))
            .unwrap_or(AirValue::ConstInt(0));

        let param_regs = wrapper_ctx.param_regs.clone();
        let blocks = wrapper_ctx.finish_all(AirTerminator::Ret(Some(ret_val)));
        self.extra_functions.insert(wrapper_name.clone(), AirFunction {
            name: wrapper_name.clone(),
            params: vec![("arg".to_string(), Type::Primitive(PrimitiveType::I64))],
            param_registers: param_regs,
            return_type: Type::Primitive(PrimitiveType::Void),
            blocks,
            entry_block: entry_id,
        });

        let target = self.fresh_reg();
        ctx.current.push(AirInstruction::Call {
            target: Some(target),
            fn_name: "arca_scheduler_spawn".to_string(),
            args: vec![AirValue::ConstString(wrapper_name), arg_val],
        });
        AirValue::Register(target)
    }

    pub(crate) fn lower_if(&mut self, cond: &HirExpr, then_branch: &HirBlock, else_branch: Option<&HirExpr>,
                 ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let cond_val = self.lower_expr(cond, ctx, var_map);
        let result_slot = self.fresh_reg();
        let alloca_block_idx = ctx.blocks.len();
        let alloca_instr_idx = ctx.current.instrs.len();
        ctx.current.push(AirInstruction::Alloca { target: result_slot, ty: Type::Primitive(PrimitiveType::I64) });
        let then_block = self.fresh_block();
        let else_block = self.fresh_block();
        let merge_block = self.fresh_block();
        ctx.set_terminator_and_switch(AirTerminator::CondBr { cond: cond_val, then_block, else_block }, then_block);

        let pre_if_vars = var_map.clone();
        let then_defer_base = ctx.defer_stack.len();
        for stmt in &then_branch.statements { self.lower_stmt(stmt, ctx, var_map); }
        let then_val = then_branch.final_expr.as_ref().map(|fe| self.lower_expr(fe, ctx, var_map)).unwrap_or(AirValue::ConstInt(0));
        let (mut branch_ty, mut branch_struct) = self.value_type_and_struct(&then_val, ctx);
        self.drain_scope_defers(then_defer_base, ctx, var_map);
        ctx.current.push(AirInstruction::Store { ptr: result_slot, val: then_val });
        ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), else_block);

        *var_map = pre_if_vars.clone();
        if let Some(eb) = else_branch {
            let else_defer_base = ctx.defer_stack.len();
            let else_val = match eb {
                HirExpr::Block(b) => {
                    for stmt in &b.statements { self.lower_stmt(stmt, ctx, var_map); }
                    b.final_expr.as_ref().map(|fe| self.lower_expr(fe, ctx, var_map)).unwrap_or(AirValue::ConstInt(0))
                }
                _ => self.lower_expr(eb, ctx, var_map),
            };
            let (e_ty, e_struct) = self.value_type_and_struct(&else_val, ctx);
            if branch_ty.is_none() { branch_ty = e_ty; }
            if branch_struct.is_none() { branch_struct = e_struct; }
            self.drain_scope_defers(else_defer_base, ctx, var_map);
            ctx.current.push(AirInstruction::Store { ptr: result_slot, val: else_val });
        } else {
            ctx.current.push(AirInstruction::Store { ptr: result_slot, val: AirValue::ConstInt(0) });
        }
        *var_map = pre_if_vars;
        ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), merge_block);
        let load_ty = branch_ty.unwrap_or(Type::Primitive(PrimitiveType::I64));
        if let Some(blk) = ctx.blocks.get_mut(alloca_block_idx) {
            if let Some(AirInstruction::Alloca { ty: aty, .. }) = blk.instructions.get_mut(alloca_instr_idx) {
                *aty = load_ty.clone();
            }
        }
        ctx.slot_types.insert(result_slot, load_ty.clone());
        let loaded = self.fresh_reg();
        ctx.current.push(AirInstruction::Load { target: loaded, ptr: result_slot, ty: load_ty.clone() });
        ctx.reg_types.insert(loaded, load_ty);
        if let Some(sname) = branch_struct {
            ctx.reg_structs.insert(loaded, sname);
        }
        AirValue::Register(loaded)
    }

    pub(crate) fn lower_match(&mut self, value: &HirExpr, arms: &[HirMatchArm],
                    ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let match_val = self.lower_expr(value, ctx, var_map);
        let result_slot = self.fresh_reg();
        ctx.current.push(AirInstruction::Alloca { target: result_slot, ty: Type::Primitive(PrimitiveType::I64) });
        let merge_block = self.fresh_block();

        if arms.is_empty() {
            ctx.current.push(AirInstruction::Store { ptr: result_slot, val: AirValue::ConstInt(0) });
            ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), merge_block);
        } else {
            for (i, arm) in arms.iter().enumerate() {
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
                        ctx.current.push(AirInstruction::Binary { target: cmp_reg, op: arca_ast::BinaryOp::Equal, left: match_val.clone(), right: lit_val });
                        ctx.set_terminator_and_switch(AirTerminator::CondBr { cond: AirValue::Register(cmp_reg), then_block: body_block, else_block: next_test_block }, body_block);
                    }
                    Pattern::Variant { enum_name, variant, inner } => {
                        let tag = enum_name.as_ref()
                            .and_then(|ename| self.enum_map.get(ename).and_then(|v| v.get(variant)).copied())
                            .or_else(|| self.enum_map.values().find_map(|v| v.get(variant).copied()))
                            .unwrap_or(0);
                        let cmp_reg = self.fresh_reg();
                        let (op, rhs) = if !inner.is_empty() {
                            (if tag == 0 { arca_ast::BinaryOp::NotEqual } else { arca_ast::BinaryOp::Equal }, AirValue::ConstInt(0))
                        } else {
                            (arca_ast::BinaryOp::Equal, AirValue::ConstInt(tag))
                        };
                        ctx.current.push(AirInstruction::Binary { target: cmp_reg, op, left: match_val.clone(), right: rhs });
                        ctx.set_terminator_and_switch(AirTerminator::CondBr { cond: AirValue::Register(cmp_reg), then_block: body_block, else_block: next_test_block }, body_block);
                        for pat in inner {
                            if let Pattern::Identifier(pname) = pat {
                                if pname != "_" {
                                    let unwrap_target = self.fresh_reg();
                                    ctx.current.push(AirInstruction::Call { target: Some(unwrap_target), fn_name: "arca_result_unwrap".to_string(), args: vec![match_val.clone()] });
                                    let ptr_reg = self.fresh_reg();
                                    ctx.current.push(AirInstruction::Alloca { target: ptr_reg, ty: Type::Primitive(PrimitiveType::I64) });
                                    ctx.current.push(AirInstruction::Store { ptr: ptr_reg, val: AirValue::Register(unwrap_target) });
                                    var_map.insert(pname.clone(), ptr_reg);
                                }
                            }
                        }
                    }
                    Pattern::Identifier(name) if name != "_" => {
                        if let Some(tag) = self.enum_map.values().find_map(|v| v.get(name).copied()) {
                            let cmp_reg = self.fresh_reg();
                            ctx.current.push(AirInstruction::Binary { target: cmp_reg, op: arca_ast::BinaryOp::Equal, left: match_val.clone(), right: AirValue::ConstInt(tag) });
                            ctx.set_terminator_and_switch(AirTerminator::CondBr { cond: AirValue::Register(cmp_reg), then_block: body_block, else_block: next_test_block }, body_block);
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
                ctx.current.push(AirInstruction::Store { ptr: result_slot, val: arm_val });
                ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), next_test_block);
            }
        }
        let loaded = self.fresh_reg();
        ctx.current.push(AirInstruction::Load { target: loaded, ptr: result_slot, ty: Type::Primitive(PrimitiveType::I64) });
        AirValue::Register(loaded)
    }

    pub(crate) fn lower_for_loop(&mut self, init: Option<&HirStmt>, cond: Option<&HirExpr>, update: Option<&HirStmt>,
                       body: &HirBlock, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let header_block = self.fresh_block();
        let body_block = self.fresh_block();
        let update_block = self.fresh_block();
        let exit_block = self.fresh_block();

        if let Some(init_stmt) = init { self.lower_stmt(init_stmt, ctx, var_map); }
        ctx.set_terminator_and_switch(AirTerminator::Br(header_block), header_block);

        let cond_val = cond.map(|c| self.lower_expr(c, ctx, var_map)).unwrap_or(AirValue::ConstBool(true));
        ctx.set_terminator_and_switch(AirTerminator::CondBr { cond: cond_val, then_block: body_block, else_block: exit_block }, body_block);

        ctx.push_loop(update_block, exit_block);
        let body_var_map = var_map.clone();
        let defer_base = ctx.defer_stack.len();
        for stmt in &body.statements { self.lower_stmt(stmt, ctx, var_map); }
        if let Some(ref fe) = body.final_expr { self.lower_expr(fe, ctx, var_map); }
        self.drain_scope_defers(defer_base, ctx, var_map);
        ctx.set_terminator_and_switch(AirTerminator::Br(update_block), update_block);
        if let Some(u) = update { self.lower_stmt(u, ctx, var_map); }
        ctx.set_terminator_and_switch(AirTerminator::Br(header_block), exit_block);
        ctx.pop_loop();
        *var_map = body_var_map;
        AirValue::ConstInt(0)
    }

    pub(crate) fn lower_for_in(&mut self, index_var: &Option<String>, item_var: &str, iterable: &HirExpr,
                     body: &HirBlock, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let _iter_val = self.lower_expr(iterable, ctx, var_map);
        let _idx_ptr = self.fresh_reg();
        ctx.current.push(AirInstruction::Alloca { target: _idx_ptr, ty: Type::Primitive(PrimitiveType::I64) });
        ctx.current.push(AirInstruction::Call { target: Some(_idx_ptr), fn_name: "__arca_for_in_iter".to_string(), args: vec![] });

        let item_ptr = self.fresh_reg();
        ctx.current.push(AirInstruction::Alloca { target: item_ptr, ty: Type::Primitive(PrimitiveType::I64) });
        var_map.insert(item_var.to_string(), item_ptr);
        if let Some(idx_var) = index_var {
            let idx_ptr = self.fresh_reg();
            ctx.current.push(AirInstruction::Alloca { target: idx_ptr, ty: Type::Primitive(PrimitiveType::I64) });
            var_map.insert(idx_var.clone(), idx_ptr);
        }
        for stmt in &body.statements { self.lower_stmt(stmt, ctx, var_map); }
        if let Some(ref fe) = body.final_expr { self.lower_expr(fe, ctx, var_map); }
        AirValue::ConstInt(0)
    }

    pub(crate) fn lower_loop(&mut self, body: &HirBlock, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let header_block = self.fresh_block();
        let body_block = self.fresh_block();
        let exit_block = self.fresh_block();

        ctx.push_loop(header_block, exit_block);
        ctx.set_terminator_and_switch(AirTerminator::Br(header_block), header_block);
        ctx.set_terminator_and_switch(AirTerminator::CondBr { cond: AirValue::ConstBool(true), then_block: body_block, else_block: exit_block }, body_block);

        let body_var_map = var_map.clone();
        let defer_base = ctx.defer_stack.len();
        for stmt in &body.statements { self.lower_stmt(stmt, ctx, var_map); }
        if let Some(ref fe) = body.final_expr { self.lower_expr(fe, ctx, var_map); }
        self.drain_scope_defers(defer_base, ctx, var_map);
        ctx.set_terminator_and_switch(AirTerminator::Br(header_block), exit_block);
        ctx.pop_loop();
        *var_map = body_var_map;
        AirValue::ConstInt(0)
    }

    pub(crate) fn drain_scope_defers(
        &mut self,
        base: usize,
        ctx: &mut LoweringCtx,
        var_map: &mut HashMap<String, RegisterId>,
    ) {
        if ctx.defer_stack.len() > base {
            let scoped: Vec<HirExpr> = ctx.defer_stack.drain(base..).collect();
            for d in scoped.into_iter().rev() {
                self.lower_expr(&d, ctx, var_map);
            }
        }
    }

    fn value_type_and_struct(&self, val: &AirValue, ctx: &LoweringCtx) -> (Option<Type>, Option<String>) {
        match val {
            AirValue::ConstString(_) => (Some(Type::Primitive(PrimitiveType::String)), None),
            AirValue::ConstFloat(_) => (Some(Type::Primitive(PrimitiveType::F64)), None),
            AirValue::ConstBool(_) => (Some(Type::Primitive(PrimitiveType::Bool)), None),
            AirValue::Register(r) => {
                let sname = ctx.reg_structs.get(r).cloned();
                let ty = ctx.reg_types.get(r).cloned().or_else(|| {
                    sname.as_ref().map(|s| Type::Struct { name: s.clone(), fields: HashMap::new(), methods: HashMap::new() })
                });
                (ty, sname)
            }
            _ => (None, None),
        }
    }
}
