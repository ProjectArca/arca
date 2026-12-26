//! Expression lowering (variables, calls, operators, try/catch, ?, spawn, arrays).

use super::{hir_type_to_air_type, infer_binary_air_type, AirBuilder, LoweringCtx};
use crate::nodes::*;
use arca_ast::{BinaryOp, LiteralKind};
use arca_hir::*;
use arca_typechecker::{PrimitiveType, Type};
use std::collections::HashMap;

impl AirBuilder {
    pub(crate) fn lower_expr(&mut self, expr: &HirExpr, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        match expr {
            HirExpr::Literal(lit) => match lit {
                LiteralKind::Int(n) => AirValue::ConstInt(*n),
                LiteralKind::Float(f) => AirValue::ConstFloat(*f),
                LiteralKind::String(s) => AirValue::ConstString(s.clone()),
                LiteralKind::Char(c) => AirValue::ConstInt(*c as i64),
                LiteralKind::Bool(b) => AirValue::ConstBool(*b),
                LiteralKind::None => AirValue::ConstInt(0),
            },
            HirExpr::VarRef(name) => {
                if let Some(&reg) = var_map.get(name) {
                    if ctx.param_regs.contains(&reg) {
                        AirValue::Register(reg)
                    } else {
                        let ty = ctx.slot_types.get(&reg).cloned().unwrap_or(Type::Primitive(PrimitiveType::I64));
                        let target = self.fresh_reg();
                        ctx.current.push(AirInstruction::Load { target, ptr: reg, ty: ty.clone() });
                        if let Some(sname) = self.known_struct_vars.get(name).or_else(|| self.param_structs.get(name)) {
                            ctx.reg_structs.insert(target, sname.clone());
                        }
                        if let Type::ErrorUnion(v) = &ty {
                            if let Some(Type::Struct { name: ok_s, .. }) = v.first() {
                                if self.struct_names.contains(ok_s) {
                                    ctx.eu_ok_structs.insert(target, ok_s.clone());
                                }
                            }
                        }
                        if !matches!(ty, Type::Primitive(PrimitiveType::I64)) {
                            ctx.reg_types.insert(target, ty);
                        }
                        AirValue::Register(target)
                    }
                } else {
                    if let Some(tag) = self.enum_map.values().find_map(|vmap| vmap.get(name).copied()) {
                        return AirValue::ConstInt(tag);
                    }
                    if self.fn_sigs.contains_key(name) {
                        return AirValue::FnRef(name.clone());
                    }
                    AirValue::ConstInt(0)
                }
            }
            HirExpr::Binary { left, op, right } => {
                let lval = self.lower_expr(left, ctx, var_map);
                let rval = self.lower_expr(right, ctx, var_map);
                let target = self.fresh_reg();
                ctx.current.push(AirInstruction::Binary { target, op: *op, left: lval.clone(), right: rval.clone() });
                if let Some(bty) = infer_binary_air_type(*op, &lval, &rval, ctx) {
                    ctx.reg_types.insert(target, bty);
                }
                AirValue::Register(target)
            }
            HirExpr::Unary { op, expr } => {
                let val = self.lower_expr(expr, ctx, var_map);
                let target = self.fresh_reg();
                let is_float = matches!(val, AirValue::ConstFloat(_))
                    || matches!(val, AirValue::Register(r) if matches!(ctx.reg_types.get(&r), Some(Type::Primitive(PrimitiveType::F32 | PrimitiveType::F64))));
                let (left, right, air_op) = match op {
                    arca_ast::UnaryOp::Not => (val, AirValue::ConstBool(false), BinaryOp::Equal),
                    arca_ast::UnaryOp::Neg => {
                        let zero = if is_float { AirValue::ConstFloat(0.0) } else { AirValue::ConstInt(0) };
                        (zero, val, BinaryOp::Sub)
                    }
                };
                ctx.current.push(AirInstruction::Binary { target, op: air_op, left, right });
                if matches!(op, arca_ast::UnaryOp::Not) {
                    ctx.reg_types.insert(target, Type::Primitive(PrimitiveType::Bool));
                } else if is_float {
                    ctx.reg_types.insert(target, Type::Primitive(PrimitiveType::F64));
                }
                AirValue::Register(target)
            }
            HirExpr::Call { callee, args, .. } => self.lower_call(callee, args, ctx, var_map),
            HirExpr::StructInit { struct_name, fields, .. } => {
                let mut field_vals = Vec::new();
                for (fname, fexpr) in fields {
                    field_vals.push((fname.clone(), self.lower_expr(fexpr, ctx, var_map)));
                }
                let target = self.fresh_reg();
                if !struct_name.is_empty() {
                    ctx.reg_structs.insert(target, struct_name.clone());
                }
                ctx.current.push(AirInstruction::StructInit { target, struct_name: struct_name.clone(), fields: field_vals });
                AirValue::Register(target)
            }
            HirExpr::Member { object, property, .. } => {
                // `Enum.Variant` used as a plain expression: enum construction.
                if let HirExpr::VarRef(n) = &**object {
                    if !var_map.contains_key(n.as_str()) {
                        if let Some(vmap) = self.enum_map.get(n.as_str()) {
                            if let Some(&tag) = vmap.get(property.as_str()) {
                                if self.enum_payloads.contains_key(n.as_str()) {
                                    let args = vec![AirValue::ConstString(n.clone()), AirValue::ConstInt(tag)];
                                    return self.emit_enum_struct_init(&args, ctx);
                                }
                                return AirValue::ConstInt(tag);
                            }
                        }
                    }
                }
                let obj_val = self.lower_expr(object, ctx, var_map);
                let obj_struct = match &**object {
                    HirExpr::VarRef(n) => self.known_struct_vars.get(n).or_else(|| self.param_structs.get(n)).cloned(),
                    _ => match obj_val {
                        AirValue::Register(r) => ctx.reg_structs.get(&r).cloned(),
                        _ => None,
                    },
                };
                let eu_struct = match obj_val {
                    AirValue::Register(r) => ctx.eu_ok_structs.get(&r).cloned(),
                    _ => None,
                };
                let obj_reg = match obj_val {
                    AirValue::Register(r) => r,
                    _ => {
                        let r = self.fresh_reg();
                        ctx.current.push(AirInstruction::Alloca { target: r, ty: Type::Primitive(PrimitiveType::I64) });
                        ctx.current.push(AirInstruction::Store { ptr: r, val: obj_val });
                        r
                    }
                };
                let target = self.fresh_reg();
                ctx.current.push(AirInstruction::FieldLoad { target, object: obj_reg, field: property.clone() });
                if property == "err" {
                    ctx.reg_types.insert(target, Type::Primitive(PrimitiveType::String));
                } else if let Some(os) = &obj_struct {
                    if let Some(fty) = self.struct_field_types.get(&(os.clone(), property.clone())) {
                        ctx.reg_types.insert(target, fty.clone());
                    }
                }
                let result_struct = if property == "ok" {
                    eu_struct
                } else {
                    obj_struct.and_then(|os| self.struct_fields.get(&(os, property.clone())).cloned())
                };
                if let Some(sname) = result_struct {
                    ctx.reg_structs.insert(target, sname.clone());
                    ctx.reg_types.insert(target, Type::Struct {
                        name: sname,
                        fields: HashMap::new(),
                        methods: HashMap::new(),
                    });
                }
                AirValue::Register(target)
            }
            HirExpr::If { cond, then_branch, else_branch } => self.lower_if(cond, then_branch, else_branch.as_deref(), ctx, var_map),
            HirExpr::Match { value, arms } => self.lower_match(value, arms, ctx, var_map),
            HirExpr::Loop(body) => self.lower_loop(body, ctx, var_map),
            HirExpr::Block(b) => {
                let defer_base = ctx.defer_stack.len();
                for stmt in &b.statements { self.lower_stmt(stmt, ctx, var_map); }
                let res = b.final_expr.as_ref().map(|fe| self.lower_expr(fe, ctx, var_map))
                    .or_else(|| ctx.last_expr_value.take())
                    .unwrap_or(AirValue::ConstInt(0));
                self.drain_scope_defers(defer_base, ctx, var_map);
                res
            }
            HirExpr::Borrow(inner) => {
                let inner_reg = if let HirExpr::VarRef(name) = &**inner {
                    var_map.get(name).copied().unwrap_or_else(|| {
                        let r = self.fresh_reg();
                        ctx.current.push(AirInstruction::Alloca { target: r, ty: Type::Primitive(PrimitiveType::I64) });
                        r
                    })
                } else {
                    let inner_val = self.lower_expr(inner, ctx, var_map);
                    let r = self.fresh_reg();
                    ctx.current.push(AirInstruction::Alloca { target: r, ty: Type::Primitive(PrimitiveType::I64) });
                    ctx.current.push(AirInstruction::Store { ptr: r, val: inner_val });
                    r
                };
                let target = self.fresh_reg();
                ctx.current.push(AirInstruction::Ref { target, source: inner_reg });
                AirValue::Register(target)
            }
            HirExpr::Move(inner) => self.lower_expr(inner, ctx, var_map),
            HirExpr::Comptime(b) | HirExpr::GroupBlock(b) | HirExpr::Provide { body: b, .. } => {
                for stmt in &b.statements { self.lower_stmt(stmt, ctx, var_map); }
                b.final_expr.as_ref().map(|fe| self.lower_expr(fe, ctx, var_map)).unwrap_or(AirValue::ConstInt(0))
            }
            HirExpr::Closure { body, .. } => self.lower_expr(body, ctx, var_map),
            HirExpr::TryBlock { body, catch_var, catch_body } => {
                self.lower_try(body, catch_var.as_deref(), catch_body.as_ref(), ctx, var_map)
            }
            HirExpr::TryPropagate(inner) => self.lower_try_propagate(inner, ctx, var_map),
            HirExpr::Spawn(b) => self.lower_spawn(b, ctx, var_map),
            HirExpr::ForLoop { init, cond, update, body } => {
                self.lower_for_loop(init.as_deref(), cond.as_deref(), update.as_deref(), body, ctx, var_map)
            }
            HirExpr::ForIn { index_var, item_var, iterable, body } => {
                self.lower_for_in(index_var, item_var, iterable, body, ctx, var_map)
            }
            HirExpr::Throw(value) => {
                let val = self.lower_expr(value, ctx, var_map);
                ctx.current.push(AirInstruction::Call { target: None, fn_name: "__arca_throw".to_string(), args: vec![val] });
                let dead = self.fresh_block();
                ctx.set_terminator_and_switch(AirTerminator::Unreachable, dead);
                AirValue::ConstInt(0)
            }
            HirExpr::Array(elements) => {
                let handle = self.fresh_reg();
                ctx.current.push(AirInstruction::Alloca { target: handle, ty: Type::Primitive(PrimitiveType::I64) });
                ctx.current.push(AirInstruction::Call { target: Some(handle), fn_name: "arca_vec_new".to_string(), args: vec![] });
                for elem in elements {
                    let ev = self.lower_expr(elem, ctx, var_map);
                    ctx.current.push(AirInstruction::Call {
                        target: None,
                        fn_name: "arca_vec_push".to_string(),
                        args: vec![AirValue::Register(handle), ev],
                    });
                }
                let result = self.fresh_reg();
                ctx.current.push(AirInstruction::Alloca { target: result, ty: Type::Primitive(PrimitiveType::I64) });
                ctx.current.push(AirInstruction::Store { ptr: result, val: AirValue::Register(handle) });
                let load = self.fresh_reg();
                ctx.current.push(AirInstruction::Load { target: load, ptr: result, ty: Type::Primitive(PrimitiveType::I64) });
                AirValue::Register(load)
            }
            HirExpr::Template(parts) => self.lower_template(parts, ctx, var_map),
        }
    }

    fn lower_call(&mut self, callee: &HirExpr, args: &[HirExpr], ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let mut arg_vals = Vec::new();
        for a in args { arg_vals.push(self.lower_expr(a, ctx, var_map)); }
        let (callee_name, method_obj) = match callee {
            HirExpr::VarRef(n) => {
                if var_map.contains_key(n) {
                    let fn_val = self.lower_expr(callee, ctx, var_map);
                    if let AirValue::Register(r) = &fn_val {
                        if let Some(Type::Fn(fnt)) = ctx.reg_types.get(r).cloned() {
                            let is_void = matches!(*fnt.return_type, Type::Primitive(PrimitiveType::Void));
                            let target = if is_void { None } else { Some(self.fresh_reg()) };
                            ctx.current.push(AirInstruction::IndirectCall {
                                target,
                                callee: fn_val,
                                ret_type: *fnt.return_type.clone(),
                                args: arg_vals,
                            });
                            return if let Some(t) = target {
                                ctx.reg_types.insert(t, *fnt.return_type);
                                AirValue::Register(t)
                            } else {
                                AirValue::ConstInt(0)
                            };
                        }
                    }
                }
                if self.fn_sigs.contains_key(n) {
                    return self.emit_user_call(n, arg_vals, ctx);
                }
                (n.clone(), None)
            }
            HirExpr::Literal(LiteralKind::Int(tag)) => {
                let mut found = String::new();
                for (ename, vmap) in &self.enum_map {
                    for (vname, &vt) in vmap {
                        if vt == *tag && !arg_vals.is_empty() {
                            found = format!("{}.{}", ename, vname);
                            break;
                        }
                    }
                    if !found.is_empty() { break; }
                }
                if !found.is_empty() { (found, None) } else { ("unknown_callee".to_string(), None) }
            }
            HirExpr::Member { object, property, .. } => {
                if let HirExpr::VarRef(n) = &**object {
                    if !var_map.contains_key(n.as_str()) {
                        if let Some(vmap) = self.enum_map.get(n.as_str()) {
                            if let Some(&tag) = vmap.get(property.as_str()) {
                                let (normalized_name, final_args) = self.normalize_call(
                                    &format!("{}.{}", n, property),
                                    None,
                                    &arg_vals,
                                );
                                if normalized_name == "__enum_struct_init" {
                                    return self.emit_enum_struct_init(&final_args, ctx);
                                }
                                return AirValue::ConstInt(tag);
                            }
                        }
                    }
                }
                let obj_val = self.lower_expr(object, ctx, var_map);
                let is_variable = matches!(&**object, HirExpr::VarRef(n) if var_map.contains_key(n.as_str()));
                let receiver = match &**object {
                    HirExpr::VarRef(n) if is_variable => self.known_struct_vars.get(n)
                        .or_else(|| self.param_structs.get(n)).cloned(),
                    HirExpr::VarRef(_) => None,
                    _ => match obj_val {
                        AirValue::Register(r) => ctx.reg_structs.get(&r).cloned(),
                        _ => None,
                    },
                };
                if let Some(sname) = receiver {
                    let method = format!("{}.{}", sname, property);
                    if self.fn_sigs.contains_key(&method) {
                        let mut full = vec![obj_val];
                        full.append(&mut arg_vals);
                        return self.emit_user_call(&method, full, ctx);
                    }
                }
                if let HirExpr::VarRef(n) = &**object {
                    if !is_variable {
                        let owner = if n == "Self" { self.current_struct.clone().unwrap_or_default() } else { n.clone() };
                        let method = format!("{}.{}", owner, property);
                        if self.fn_sigs.contains_key(&method) {
                            return self.emit_user_call(&method, arg_vals, ctx);
                        }
                    }
                }
                let fn_name = match &**object {
                    HirExpr::VarRef(n) => if let Some(sname) = self.known_struct_vars.get(n) {
                        format!("{}.{}", sname, property)
                    } else {
                        format!("{}.{}", n, property)
                    },
                    _ => property.clone(),
                };
                (fn_name, Some(obj_val))
            }
            _ => ("unknown_callee".to_string(), None),
        };
        let (normalized_name, final_args) = self.normalize_call(&callee_name, method_obj, &arg_vals);
        if normalized_name == "__enum_struct_init" {
            return self.emit_enum_struct_init(&final_args, ctx);
        }
        if normalized_name == "println" || normalized_name == "print" {
            let target = self.fresh_reg();
            ctx.current.push(AirInstruction::Call { target: Some(target), fn_name: normalized_name, args: final_args });
            AirValue::ConstInt(0)
        } else {
            let ret_ty = self.declared_return_type(&normalized_name);
            let is_void = matches!(ret_ty, Some(Type::Primitive(PrimitiveType::Void)));
            let target = if is_void { None } else { Some(self.fresh_reg()) };
            ctx.current.push(AirInstruction::Call { target, fn_name: normalized_name, args: final_args });
            if let Some(target) = target {
                if let Some(ret) = ret_ty { ctx.reg_types.insert(target, ret); }
                AirValue::Register(target)
            } else {
                AirValue::ConstInt(0)
            }
        }
    }

    fn lower_try_propagate(&mut self, inner: &HirExpr, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let val = self.lower_expr(inner, ctx, var_map);
        let is_err_reg = self.fresh_reg();
        ctx.current.push(AirInstruction::Call { target: Some(is_err_reg), fn_name: "__arca_eu_is_err".to_string(), args: vec![val.clone()] });
        let err_bb = self.fresh_block();
        let ok_bb = self.fresh_block();
        ctx.set_terminator_and_switch(
            AirTerminator::CondBr { cond: AirValue::Register(is_err_reg), then_block: err_bb, else_block: ok_bb },
            err_bb,
        );
        let propagated = self.fresh_reg();
        ctx.current.push(AirInstruction::Call { target: Some(propagated), fn_name: "__arca_eu_into_err".to_string(), args: vec![val.clone()] });
        if let Some(ret) = &self.current_ret_ann {
            ctx.reg_types.insert(propagated, hir_type_to_air_type(ret));
        }
        self.emit_try_pops(ctx, ctx.try_depth);
        let defers = ctx.defer_stack.clone();
        for d in defers.into_iter().rev() {
            self.lower_expr(&d, ctx, var_map);
        }
        ctx.set_terminator_and_switch(AirTerminator::Ret(Some(AirValue::Register(propagated))), ok_bb);
        let unwrapped = self.fresh_reg();
        if let AirValue::Register(r) = &val {
            if let Some(sname) = ctx.eu_ok_structs.get(r) {
                ctx.reg_structs.insert(unwrapped, sname.clone());
            }
        }
        ctx.current.push(AirInstruction::Call { target: Some(unwrapped), fn_name: "__arca_eu_unwrap".to_string(), args: vec![val] });
        AirValue::Register(unwrapped)
    }
}
