//! Expression lowering (variables, calls, operators, try/catch, ?, spawn, arrays).

use super::{hir_type_to_air_type, infer_binary_air_type, AirBuilder, LoweringCtx};
use crate::nodes::*;
use arca_ast::{BinaryOp, LiteralKind, TypeAnnotation};
use arca_hir::*;
use arca_typechecker::{FnType, PrimitiveType, Type};
use std::collections::{HashMap, HashSet};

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
                    if let Some(c) = self.consts.get(name).cloned() {
                        return self.lower_expr(&c.value, ctx, var_map);
                    }
                    if self.fn_sigs.contains_key(name) {
                        return self.lower_fn_thunk(name, ctx);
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
            HirExpr::Cast { expr, to_type } => {
                let val = self.lower_expr(expr, ctx, var_map);
                let ty = hir_type_to_air_type(to_type);
                let target = self.fresh_reg();
                ctx.current.push(AirInstruction::Cast { target, val, to_ty: ty.clone() });
                ctx.reg_types.insert(target, ty);
                AirValue::Register(target)
            }
            HirExpr::Call { callee, type_args, args, .. } => self.lower_call(callee, type_args, args, ctx, var_map),
            HirExpr::StructInit { struct_name, fields, .. } => {
                let mut field_vals = Vec::new();
                for (fname, fexpr) in fields {
                    if let HirExpr::VarRef(v) = fexpr {
                        ctx.moved_vars.insert(v.clone());
                    }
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
                let drop_base = ctx.owned_drops.len();
                for stmt in &b.statements { self.lower_stmt(stmt, ctx, var_map); }
                if let Some(fe) = &b.final_expr {
                    if let HirExpr::VarRef(v) = &**fe {
                        ctx.moved_vars.insert(v.clone());
                    }
                }
                let res = b.final_expr.as_ref().map(|fe| self.lower_expr(fe, ctx, var_map))
                    .or_else(|| ctx.last_expr_value.take())
                    .unwrap_or(AirValue::ConstInt(0));
                self.drain_scope_defers(defer_base, ctx, var_map);
                self.drain_scope_drops(drop_base, ctx);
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
            HirExpr::Closure { params, body } => self.lower_closure(params, body, ctx, var_map),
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

    fn lower_call(&mut self, callee: &HirExpr, type_args: &[TypeAnnotation], args: &[HirExpr], ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        // Arca v2 Generic Container Intrinsics (`__arca_sizeof<T>`, `__arca_glist_*<T>`, `__arca_gmap_*<T>`)
        if let HirExpr::VarRef(n) = callee {
            if !type_args.is_empty()
                && matches!(
                    n.as_str(),
                    "__arca_sizeof"
                        | "__arca_glist_push"
                        | "__arca_glist_get"
                        | "__arca_glist_set"
                        | "__arca_glist_pop"
                        | "__arca_gmap_set"
                        | "__arca_gmap_get"
                        | "__arca_gmap_val_at"
                )
            {
                let mut iargs = vec![AirValue::ConstString(type_args[0].to_string())];
                for a in args {
                    if let HirExpr::VarRef(v) = a {
                        if matches!(n.as_str(), "__arca_glist_push" | "__arca_glist_set" | "__arca_gmap_set") {
                            ctx.moved_vars.insert(v.clone());
                        }
                    }
                    iargs.push(self.lower_expr(a, ctx, var_map));
                }
                let is_void = matches!(n.as_str(), "__arca_glist_push" | "__arca_glist_set" | "__arca_gmap_set");
                let target = if is_void { None } else { Some(self.fresh_reg()) };
                ctx.current.push(AirInstruction::Call { target, fn_name: n.clone(), args: iargs });
                return if let Some(t) = target {
                    if n == "__arca_sizeof" {
                        ctx.reg_types.insert(t, Type::Primitive(PrimitiveType::I64));
                    } else {
                        let ret_ty = hir_type_to_air_type(&type_args[0]);
                        ctx.reg_types.insert(t, ret_ty);
                        if let TypeAnnotation::Named(sn) = &type_args[0] {
                            if self.struct_names.contains(sn) {
                                ctx.reg_structs.insert(t, sn.clone());
                            }
                        }
                    }
                    AirValue::Register(t)
                } else {
                    AirValue::ConstInt(0)
                };
            }
        }
        let mut arg_vals = Vec::new();
        for a in args {
            arg_vals.push(self.lower_expr(a, ctx, var_map));
        }
        // If user explicitly invokes `x.drop()`, mark `x` moved so RAII won't double-drop it.
        if let HirExpr::Member { object, property, .. } = callee {
            if property == "drop" {
                if let HirExpr::VarRef(v) = object.as_ref() {
                    ctx.moved_vars.insert(v.clone());
                }
            }
        }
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
                if let Some(sname) = &receiver {
                    let method = format!("{}.{}", sname, property);
                    if self.fn_sigs.contains_key(&method) {
                        let mut full = vec![obj_val];
                        full.append(&mut arg_vals);
                        return self.emit_user_call(&method, full, ctx);
                    }
                    if let Some(Type::Fn(fnt)) = self.struct_field_types.get(&(sname.clone(), property.clone())).cloned() {
                        let obj_reg = match obj_val {
                            AirValue::Register(r) => r,
                            other => {
                                let tmp = self.fresh_reg();
                                ctx.current.push(AirInstruction::Alloca { target: tmp, ty: Type::Struct { name: sname.clone(), fields: HashMap::new(), methods: HashMap::new() } });
                                ctx.current.push(AirInstruction::Store { ptr: tmp, val: other });
                                tmp
                            }
                        };
                        let freg = self.fresh_reg();
                        ctx.current.push(AirInstruction::FieldLoad { target: freg, object: obj_reg, field: property.clone() });
                        ctx.reg_types.insert(freg, Type::Fn(fnt.clone()));
                        return self.emit_indirect_call(AirValue::Register(freg), fnt, arg_vals, ctx);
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
            _ => {
                let fn_val = self.lower_expr(callee, ctx, var_map);
                if let AirValue::Register(r) = &fn_val {
                    if let Some(Type::Fn(fnt)) = ctx.reg_types.get(r).cloned() {
                        return self.emit_indirect_call(fn_val, fnt, arg_vals, ctx);
                    }
                }
                ("unknown_callee".to_string(), None)
            }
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
            let is_void = matches!(ret_ty, Some(Type::Primitive(PrimitiveType::Void)))
                || matches!(self.extern_sigs.get(&normalized_name), Some(None))
                || matches!(self.fn_sigs.get(&normalized_name), Some(s) if s.ret.is_none());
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

    fn emit_indirect_call(&mut self, callee: AirValue, fnt: FnType, arg_vals: Vec<AirValue>, ctx: &mut LoweringCtx) -> AirValue {
        let is_void = matches!(*fnt.return_type, Type::Primitive(PrimitiveType::Void));
        let target = if is_void { None } else { Some(self.fresh_reg()) };
        ctx.current.push(AirInstruction::IndirectCall {
            target,
            callee,
            ret_type: *fnt.return_type.clone(),
            args: arg_vals,
        });
        if let Some(t) = target {
            if let Type::Struct { name, .. } = &*fnt.return_type {
                ctx.reg_structs.insert(t, name.clone());
            }
            ctx.reg_types.insert(t, *fnt.return_type);
            AirValue::Register(t)
        } else {
            AirValue::ConstInt(0)
        }
    }

    /// Wrap a top-level function `name` in a zero-capture `ArcaClosure*` thunk so it obeys the
    /// uniform `(void* __arca_env, ...)` closure calling convention.
    fn lower_fn_thunk(&mut self, name: &str, ctx: &mut LoweringCtx) -> AirValue {
        let sig = match self.fn_sigs.get(name).cloned() {
            Some(s) => s,
            None => return AirValue::FnRef(name.to_string()),
        };
        let thunk_name = format!("__arca_thunk_{}", name.replace('.', "_"));
        let param_types: Vec<Type> = sig.params.iter().map(hir_type_to_air_type).collect();
        let ret_type = sig.ret.as_ref().map(hir_type_to_air_type)
            .unwrap_or(Type::Primitive(PrimitiveType::Void));
        let fn_type = Type::Fn(FnType {
            params: param_types.clone(),
            return_type: Box::new(ret_type.clone()),
        });

        if !self.extra_functions.contains_key(&thunk_name) {
            let entry_id = self.fresh_block();
            let mut tctx = LoweringCtx::new(entry_id);
            let env_ty = Type::Reference {
                is_mut: false,
                inner: Box::new(Type::Primitive(PrimitiveType::Void)),
            };
            let env_reg = self.fresh_reg();
            tctx.param_regs.push(env_reg);
            tctx.reg_types.insert(env_reg, env_ty.clone());

            let mut air_params = vec![("__arca_env".to_string(), env_ty)];
            let mut call_args = Vec::new();
            for (i, pty) in param_types.iter().enumerate() {
                let preg = self.fresh_reg();
                tctx.param_regs.push(preg);
                tctx.reg_types.insert(preg, pty.clone());
                air_params.push((format!("_p{}", i), pty.clone()));
                call_args.push(AirValue::Register(preg));
            }
            let is_void = matches!(ret_type, Type::Primitive(PrimitiveType::Void));
            let call_target = if is_void { None } else { Some(self.fresh_reg()) };
            tctx.current.push(AirInstruction::Call {
                target: call_target,
                fn_name: name.to_string(),
                args: call_args,
            });
            let ret_val = call_target.map(AirValue::Register);
            let param_registers = tctx.param_regs.clone();
            let blocks = tctx.finish_all(AirTerminator::Ret(ret_val));
            self.extra_functions.insert(
                thunk_name.clone(),
                AirFunction {
                    name: thunk_name.clone(),
                    params: air_params,
                    param_registers,
                    return_type: ret_type,
                    blocks,
                    entry_block: entry_id,
                },
            );
        }

        let target = self.fresh_reg();
        ctx.current.push(AirInstruction::MakeClosure {
            target,
            fn_name: thunk_name,
            captures: Vec::new(),
            fn_type: fn_type.clone(),
        });
        ctx.reg_types.insert(target, fn_type);
        AirValue::Register(target)
    }

    /// Real Capturing Closure Lifting: lifts `(x: i64) => expr` / `() => { ... }` into a
    /// top-level AIR function `__arca_closure_<id>(__arca_env: &void, params...)` with
    /// automatic environment capture packing and unpacking via `ArcaClosure*`.
    fn lower_closure(
        &mut self,
        params: &[arca_ast::ParamDef],
        body: &HirExpr,
        ctx: &mut LoweringCtx,
        var_map: &mut HashMap<String, RegisterId>,
    ) -> AirValue {
        let id = self.spawn_counter;
        self.spawn_counter += 1;
        let cname = format!("__arca_closure_{}", id);

        let mut bound: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
        let mut free_vars: Vec<String> = Vec::new();
        collect_free_vars_expr(body, &mut bound, &mut free_vars);

        let mut captures_info: Vec<(String, Type, AirValue, Option<String>)> = Vec::new();
        for v in free_vars {
            if !var_map.contains_key(&v) {
                continue;
            }
            let cap_val = self.lower_expr(&HirExpr::VarRef(v.clone()), ctx, var_map);
            let (inferred_ty, inferred_sname) = self.value_type_and_struct(&cap_val, ctx);
            let sname = inferred_sname
                .or_else(|| self.known_struct_vars.get(&v).cloned())
                .or_else(|| self.param_structs.get(&v).cloned());
            let mut cap_ty = inferred_ty.unwrap_or(Type::Primitive(PrimitiveType::I64));
            if let Some(sn) = &sname {
                if !matches!(cap_ty, Type::Struct { .. }) {
                    cap_ty = Type::Struct {
                        name: sn.clone(),
                        fields: HashMap::new(),
                        methods: HashMap::new(),
                    };
                }
            }
            captures_info.push((v, cap_ty, cap_val, sname));
        }

        let entry_id = self.fresh_block();
        let mut cctx = LoweringCtx::new(entry_id);
        let mut cmap: HashMap<String, RegisterId> = HashMap::new();

        let env_ty = Type::Reference {
            is_mut: false,
            inner: Box::new(Type::Primitive(PrimitiveType::Void)),
        };
        let env_reg = self.fresh_reg();
        cctx.param_regs.push(env_reg);
        cctx.reg_types.insert(env_reg, env_ty.clone());

        let mut air_params: Vec<(String, Type)> = vec![("__arca_env".to_string(), env_ty)];
        let mut user_param_types: Vec<Type> = Vec::new();
        let mut param_anns: Vec<TypeAnnotation> = Vec::new();

        let saved_param_structs = self.param_structs.clone();
        let saved_known_structs = self.known_struct_vars.clone();
        let saved_ret_ann = self.current_ret_ann.clone();
        self.param_structs.clear();
        self.known_struct_vars.clear();
        self.current_ret_ann = None;

        for p in params {
            let pty = hir_type_to_air_type(&p.type_ann);
            let preg = self.fresh_reg();
            cctx.param_regs.push(preg);
            cctx.reg_types.insert(preg, pty.clone());
            let slot = self.fresh_reg();
            cctx.current.push(AirInstruction::Alloca { target: slot, ty: pty.clone() });
            cctx.current.push(AirInstruction::Store { ptr: slot, val: AirValue::Register(preg) });
            cctx.slot_types.insert(slot, pty.clone());
            cmap.insert(p.name.clone(), slot);
            if let TypeAnnotation::Named(sn) = &p.type_ann {
                if self.struct_names.contains(sn) {
                    self.param_structs.insert(p.name.clone(), sn.clone());
                    cctx.reg_structs.insert(preg, sn.clone());
                }
            }
            air_params.push((p.name.clone(), pty.clone()));
            user_param_types.push(pty);
            param_anns.push(p.type_ann.clone());
        }

        if !captures_info.is_empty() {
            let mut unpack_fields: Vec<(RegisterId, String, Type)> = Vec::new();
            let mut slots_to_bind: Vec<(String, RegisterId, Type, Option<String>)> = Vec::new();
            for (vname, cty, _, sname) in &captures_info {
                let ureg = self.fresh_reg();
                cctx.reg_types.insert(ureg, cty.clone());
                if let Some(sn) = sname {
                    cctx.reg_structs.insert(ureg, sn.clone());
                }
                unpack_fields.push((ureg, vname.clone(), cty.clone()));
                slots_to_bind.push((vname.clone(), ureg, cty.clone(), sname.clone()));
            }
            cctx.current.push(AirInstruction::ClosureEnvUnpack {
                env_reg,
                fields: unpack_fields,
            });
            for (vname, ureg, cty, sname) in slots_to_bind {
                let slot = self.fresh_reg();
                cctx.current.push(AirInstruction::Alloca { target: slot, ty: cty.clone() });
                cctx.current.push(AirInstruction::Store { ptr: slot, val: AirValue::Register(ureg) });
                cctx.slot_types.insert(slot, cty);
                cmap.insert(vname.clone(), slot);
                if let Some(sn) = sname {
                    self.known_struct_vars.insert(vname, sn);
                }
            }
        }

        let ret_val = self.lower_expr(body, &mut cctx, &mut cmap);
        let mut inferred_ty = None;
        let mut has_explicit_value_ret = false;
        let mut has_explicit_void_ret = false;
        for blk in &cctx.blocks {
            match &blk.terminator {
                AirTerminator::Ret(Some(v)) => {
                    has_explicit_value_ret = true;
                    let (ty, _) = self.value_type_and_struct(v, &cctx);
                    if let Some(t) = ty {
                        inferred_ty = Some(t);
                        break;
                    }
                }
                AirTerminator::Ret(None) => {
                    has_explicit_void_ret = true;
                }
                _ => {}
            }
        }
        let body_is_void_block = match body {
            HirExpr::Block(b) => {
                if b.final_expr.is_some() {
                    false
                } else if has_explicit_value_ret {
                    false
                } else {
                    true
                }
            }
            _ => false,
        };
        let return_type = if let Some(t) = inferred_ty {
            t
        } else if body_is_void_block || (has_explicit_void_ret && !has_explicit_value_ret) {
            Type::Primitive(PrimitiveType::Void)
        } else {
            let (ty, _) = self.value_type_and_struct(&ret_val, &cctx);
            ty.unwrap_or(Type::Primitive(PrimitiveType::I64))
        };
        let is_void = matches!(return_type, Type::Primitive(PrimitiveType::Void));

        let defers = std::mem::take(&mut cctx.defer_stack);
        for d in defers.into_iter().rev() {
            self.lower_expr(&d, &mut cctx, &mut cmap);
        }
        self.emit_raii_drops(&mut cctx, None);

        self.param_structs = saved_param_structs;
        self.known_struct_vars = saved_known_structs;
        self.current_ret_ann = saved_ret_ann;

        let ret_ann = match &return_type {
            Type::Primitive(p) => Some(TypeAnnotation::Named(format!("{}", p))),
            Type::Struct { name, .. } => Some(TypeAnnotation::Named(name.clone())),
            _ => Some(TypeAnnotation::Named("i64".into())),
        };
        let fn_type = Type::Fn(FnType {
            params: user_param_types,
            return_type: Box::new(return_type.clone()),
        });
        self.fn_sigs.insert(cname.clone(), crate::builder::FnSig { params: param_anns, ret: ret_ann });
        let param_registers = cctx.param_regs.clone();
        let has_fallthrough_ret = !is_void && match body {
            HirExpr::Block(b) => b.final_expr.is_some() || !has_explicit_value_ret,
            _ => true,
        };
        let end_term = if is_void {
            AirTerminator::Ret(None)
        } else if !has_fallthrough_ret && cctx.current.instrs.is_empty() {
            AirTerminator::Unreachable
        } else {
            AirTerminator::Ret(Some(ret_val))
        };
        let blocks = cctx.finish_all(end_term);
        self.extra_functions.insert(
            cname.clone(),
            AirFunction {
                name: cname.clone(),
                params: air_params,
                param_registers,
                return_type,
                blocks,
                entry_block: entry_id,
            },
        );

        let air_captures: Vec<(String, Type, AirValue)> = captures_info
            .into_iter()
            .map(|(n, ty, val, _)| (n, ty, val))
            .collect();
        let target = self.fresh_reg();
        ctx.current.push(AirInstruction::MakeClosure {
            target,
            fn_name: cname,
            captures: air_captures,
            fn_type: fn_type.clone(),
        });
        ctx.reg_types.insert(target, fn_type);
        AirValue::Register(target)
    }
}

fn collect_free_vars_block(block: &HirBlock, bound: &mut HashSet<String>, out: &mut Vec<String>) {
    let mut local_bound = bound.clone();
    for stmt in &block.statements {
        collect_free_vars_stmt(stmt, &mut local_bound, out);
    }
    if let Some(fe) = &block.final_expr {
        collect_free_vars_expr(fe, &mut local_bound, out);
    }
}

fn collect_free_vars_stmt(stmt: &HirStmt, bound: &mut HashSet<String>, out: &mut Vec<String>) {
    match stmt {
        HirStmt::VarDecl { name, init, .. } => {
            if let Some(e) = init {
                collect_free_vars_expr(e, bound, out);
            }
            bound.insert(name.clone());
        }
        HirStmt::Destructure { fields, init, .. } => {
            collect_free_vars_expr(init, bound, out);
            for f in fields {
                bound.insert(f.clone());
            }
        }
        HirStmt::ArrayDestructure { names, init } => {
            collect_free_vars_expr(init, bound, out);
            for n in names {
                bound.insert(n.clone());
            }
        }
        HirStmt::Assign { target, value } => {
            let root = target.split('.').next().unwrap_or(target);
            if !bound.contains(root) && !out.iter().any(|x| x == root) {
                out.push(root.to_string());
            }
            collect_free_vars_expr(value, bound, out);
        }
        HirStmt::Return(opt) => {
            if let Some(e) = opt {
                collect_free_vars_expr(e, bound, out);
            }
        }
        HirStmt::Expr(e) | HirStmt::Defer(e) => collect_free_vars_expr(e, bound, out),
        HirStmt::Break | HirStmt::Continue => {}
    }
}

fn collect_free_vars_expr(expr: &HirExpr, bound: &mut HashSet<String>, out: &mut Vec<String>) {
    match expr {
        HirExpr::Literal(_) => {}
        HirExpr::VarRef(name) => {
            if !bound.contains(name) && !out.iter().any(|x| x == name) {
                out.push(name.clone());
            }
        }
        HirExpr::Binary { left, right, .. } => {
            collect_free_vars_expr(left, bound, out);
            collect_free_vars_expr(right, bound, out);
        }
        HirExpr::Unary { expr: e, .. }
        | HirExpr::Cast { expr: e, .. }
        | HirExpr::Borrow(e)
        | HirExpr::Move(e)
        | HirExpr::TryPropagate(e)
        | HirExpr::Throw(e) => collect_free_vars_expr(e, bound, out),
        HirExpr::Call { callee, args, .. } => {
            collect_free_vars_expr(callee, bound, out);
            for a in args {
                collect_free_vars_expr(a, bound, out);
            }
        }
        HirExpr::StructInit { fields, .. } => {
            for (_, f) in fields {
                collect_free_vars_expr(f, bound, out);
            }
        }
        HirExpr::Member { object, .. } => collect_free_vars_expr(object, bound, out),
        HirExpr::If { cond, then_branch, else_branch } => {
            collect_free_vars_expr(cond, bound, out);
            collect_free_vars_block(then_branch, bound, out);
            if let Some(eb) = else_branch {
                collect_free_vars_expr(eb, bound, out);
            }
        }
        HirExpr::Match { value, arms } => {
            collect_free_vars_expr(value, bound, out);
            for arm in arms {
                let mut arm_bound = bound.clone();
                fn bind_pattern(pat: &arca_ast::Pattern, bound: &mut HashSet<String>) {
                    match pat {
                        arca_ast::Pattern::Identifier(n) => { bound.insert(n.clone()); }
                        arca_ast::Pattern::Variant { inner, .. } => {
                            for p in inner { bind_pattern(p, bound); }
                        }
                        _ => {}
                    }
                }
                bind_pattern(&arm.pattern, &mut arm_bound);
                if let Some(g) = &arm.guard {
                    collect_free_vars_expr(g, &mut arm_bound, out);
                }
                collect_free_vars_expr(&arm.body, &mut arm_bound, out);
            }
        }
        HirExpr::Loop(b)
        | HirExpr::Block(b)
        | HirExpr::Comptime(b)
        | HirExpr::GroupBlock(b)
        | HirExpr::Provide { body: b, .. }
        | HirExpr::Spawn(b) => collect_free_vars_block(b, bound, out),
        HirExpr::Closure { params, body } => {
            let mut inner_bound = bound.clone();
            for p in params {
                inner_bound.insert(p.name.clone());
            }
            collect_free_vars_expr(body, &mut inner_bound, out);
        }
        HirExpr::TryBlock { body, catch_var, catch_body } => {
            collect_free_vars_block(body, bound, out);
            if let Some(cb) = catch_body {
                let mut cbound = bound.clone();
                if let Some(cv) = catch_var {
                    cbound.insert(cv.clone());
                }
                collect_free_vars_block(cb, &mut cbound, out);
            }
        }
        HirExpr::ForLoop { init, cond, update, body } => {
            let mut fbound = bound.clone();
            if let Some(s) = init {
                collect_free_vars_stmt(s, &mut fbound, out);
            }
            if let Some(c) = cond {
                collect_free_vars_expr(c, &mut fbound, out);
            }
            if let Some(u) = update {
                collect_free_vars_stmt(u, &mut fbound, out);
            }
            collect_free_vars_block(body, &mut fbound, out);
        }
        HirExpr::ForIn { index_var, item_var, iterable, body } => {
            collect_free_vars_expr(iterable, bound, out);
            let mut fbound = bound.clone();
            if let Some(iv) = index_var {
                fbound.insert(iv.clone());
            }
            fbound.insert(item_var.clone());
            collect_free_vars_block(body, &mut fbound, out);
        }
        HirExpr::Array(elems) => {
            for e in elems {
                collect_free_vars_expr(e, bound, out);
            }
        }
        HirExpr::Template(parts) => {
            for p in parts {
                if let HirTemplatePart::Expr(e) = p {
                    collect_free_vars_expr(e, bound, out);
                }
            }
        }
    }
}
