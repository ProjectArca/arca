//! Expression type inference and error checking.

use super::TypeChecker;
use crate::types::{FnType, PrimitiveType, Type};
use arca_ast::{BinaryOp, LiteralKind, UnaryOp};
use arca_diagnostics::Diagnostic;
use arca_hir::HirExpr;
use std::collections::HashMap;

impl TypeChecker {
    pub fn infer_expr(&mut self, expr: &HirExpr) -> Type {
        match expr {
            HirExpr::Literal(lit) => match lit {
                LiteralKind::Int(n) => Type::UntypedInt(*n),
                LiteralKind::Float(f) => Type::UntypedFloat(*f),
                LiteralKind::String(_) => Type::Primitive(PrimitiveType::String),
                LiteralKind::Char(_) => Type::Primitive(PrimitiveType::Char),
                LiteralKind::Bool(_) => Type::Primitive(PrimitiveType::Bool),
                LiteralKind::None => Type::None,
            },
            HirExpr::VarRef(name) => {
                if let Some(ty) = self.env.lookup_var(name) {
                    self.registered(ty)
                } else if let Some(st) = self.env.structs.get(name) {
                    st.clone()
                } else if let Some(fnt) = self.env.functions.get(name) {
                    Type::Fn(fnt.clone())
                } else {
                    self.diagnostics.push(
                        Diagnostic::error(format!("Unknown variable or identifier '{}'", name))
                            .with_code("E0204")
                            .with_hint(format!("Declare '{}' with `let` or `import` it from a module", name)),
                    );
                    Type::Unknown
                }
            }
            HirExpr::Binary { left, op, right } => {
                let lty = self.infer_expr(left);
                let rty = self.infer_expr(right);
                match op {
                    BinaryOp::Equal | BinaryOp::NotEqual | BinaryOp::Less | BinaryOp::LessEqual
                    | BinaryOp::Greater | BinaryOp::GreaterEqual | BinaryOp::And | BinaryOp::Or => {
                        Type::Primitive(PrimitiveType::Bool)
                    }
                    BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor | BinaryOp::Shl | BinaryOp::Shr => {
                        Type::Primitive(PrimitiveType::I64)
                    }
                    BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
                        let l_float = matches!(lty, Type::Primitive(PrimitiveType::F64 | PrimitiveType::F32) | Type::UntypedFloat(_));
                        let r_float = matches!(rty, Type::Primitive(PrimitiveType::F64 | PrimitiveType::F32) | Type::UntypedFloat(_));
                        if l_float {
                            lty
                        } else if r_float {
                            rty
                        } else if lty.is_numeric() {
                            lty
                        } else {
                            rty
                        }
                    }
                }
            }
            HirExpr::Unary { op, expr } => {
                let ty = self.infer_expr(expr);
                match op {
                    UnaryOp::Not => Type::Primitive(PrimitiveType::Bool),
                    UnaryOp::Neg => ty,
                }
            }
            HirExpr::Cast { expr, to_type } => {
                let _ = self.infer_expr(expr);
                self.resolve_ast_type(to_type)
            }
            HirExpr::Call { callee, type_args, args, .. } => {
                if let HirExpr::VarRef(name) = callee.as_ref() {
                    if !type_args.is_empty() {
                        match name.as_str() {
                            "__arca_sizeof" => return Type::Primitive(PrimitiveType::I64),
                            "__arca_glist_push" | "__arca_glist_set" | "__arca_gmap_set" => {
                                for a in args { self.infer_expr(a); }
                                return Type::Primitive(PrimitiveType::Void);
                            }
                            "__arca_glist_get" | "__arca_glist_pop" | "__arca_gmap_get" | "__arca_gmap_val_at" => {
                                for a in args { self.infer_expr(a); }
                                return self.resolve_ast_type(&type_args[0]);
                            }
                            _ => {}
                        }
                    }
                }
                self.infer_call(callee, args)
            }
            HirExpr::Member { object, property, .. } => {
                if let Some(ty) = self.infer_enum_member(object, property) {
                    return ty;
                }
                if let HirExpr::VarRef(ns) = object.as_ref() {
                    if self.env.lookup_var(ns).is_none() {
                        let qname = format!("{}.{}", ns, property);
                        if let Some(fnt) = self.env.functions.get(&qname) {
                            return Type::Fn(fnt.clone());
                        }
                        if let Some(st) = self.env.structs.get(&qname) {
                            return st.clone();
                        }
                    }
                }
                let obj_ty = self.infer_expr(object);
                match obj_ty {
                    Type::Struct { name, fields, methods } => {
                        let (live_fields, live_methods) = match self.env.structs.get(&name) {
                            Some(Type::Struct { fields: f, methods: m, .. }) => (f.clone(), m.clone()),
                            _ => (fields, methods),
                        };
                        if let Some(fty) = live_fields.get(property) {
                            fty.clone()
                        } else if let Some(mty) = live_methods.get(property) {
                            Type::Fn(mty.clone())
                        } else {
                            self.diagnostics.push(
                                Diagnostic::error(format!("Member property '{}' does not exist on struct", property))
                                    .with_code("E0205"),
                            );
                            Type::Unknown
                        }
                    }
                    _ => Type::Unknown,
                }
            }
            HirExpr::StructInit { struct_name, fields, .. } => {
                if let Some(st_ty) = self.env.structs.get(struct_name).cloned() {
                    if let Type::Struct { fields: expected_fields, .. } = &st_ty {
                        for (fname, fexpr) in fields {
                            let fval_ty = self.infer_expr(fexpr);
                            if let Some(expected_ty) = expected_fields.get(fname) {
                                if !fval_ty.is_assignable_to(expected_ty) {
                                    self.diagnostics.push(
                                        Diagnostic::error(format!(
                                            "Field '{}' type mismatch in struct '{}': expected '{}', found '{}'",
                                            fname, struct_name, expected_ty, fval_ty
                                        ))
                                        .with_code("E0206"),
                                    );
                                }
                            } else {
                                self.diagnostics.push(
                                    Diagnostic::error(format!(
                                        "Unknown field '{}' in struct '{}' initialization",
                                        fname, struct_name
                                    ))
                                    .with_code("E0207"),
                                );
                            }
                        }
                    }
                    st_ty
                } else {
                    self.diagnostics.push(
                        Diagnostic::error(format!("Unknown struct type '{}'", struct_name))
                            .with_code("E0208"),
                    );
                    Type::Unknown
                }
            }
            HirExpr::If { cond, then_branch, else_branch } => {
                let cond_ty = self.infer_expr(cond);
                if !cond_ty.is_assignable_to(&Type::Primitive(PrimitiveType::Bool)) {
                    self.diagnostics.push(
                        Diagnostic::error(format!("If condition must be of type 'bool', found '{}'", cond_ty))
                            .with_code("E0209"),
                    );
                }
                let mut then_ty = self.check_nested_block(then_branch);
                if let Some(else_expr) = else_branch {
                    let else_ty = match &**else_expr {
                        HirExpr::Block(b) => self.check_nested_block(b),
                        other => self.infer_expr(other),
                    };
                    let then_diverges = Self::diverges(&HirExpr::Block(then_branch.clone()));
                    let else_diverges = match &**else_expr {
                        HirExpr::Block(b) => Self::diverges(&HirExpr::Block(b.clone())),
                        other => Self::diverges(other),
                    };
                    if !then_diverges && !else_diverges
                        && !then_ty.is_assignable_to(&else_ty) && !else_ty.is_assignable_to(&then_ty)
                    {
                        self.diagnostics.push(
                            Diagnostic::error(format!(
                                "If/else branch type mismatch: 'then' has type '{}', 'else' has type '{}'",
                                then_ty, else_ty
                            ))
                            .with_code("E0210"),
                        );
                    }
                    if then_diverges { then_ty = else_ty; }
                }
                then_ty
            }
            HirExpr::Match { value, arms } => {
                let val_ty = self.infer_expr(value);
                self.check_match_exhaustiveness(&val_ty, arms);
                let mut first_arm_ty = Type::Unknown;
                for (idx, arm) in arms.iter().enumerate() {
                    self.env.push_scope();
                    self.bind_pattern_vars(&arm.pattern, &val_ty);
                    let arm_body_ty = self.infer_expr(&arm.body);
                    if idx == 0 {
                        first_arm_ty = arm_body_ty;
                    } else if !arm_body_ty.is_assignable_to(&first_arm_ty) {
                        if matches!(first_arm_ty, Type::UntypedInt(_) | Type::UntypedFloat(_))
                            && first_arm_ty.is_assignable_to(&arm_body_ty)
                        {
                            first_arm_ty = arm_body_ty;
                        } else {
                            self.diagnostics.push(
                                Diagnostic::error(format!(
                                    "Match arm type mismatch: expected '{}', found '{}'",
                                    first_arm_ty, arm_body_ty
                                ))
                                .with_code("E0210"),
                            );
                        }
                    }
                    self.env.pop_scope();
                }
                first_arm_ty
            }
            HirExpr::Block(b) | HirExpr::Comptime(b) | HirExpr::GroupBlock(b) | HirExpr::Provide { body: b, .. }
            | HirExpr::Spawn(b) | HirExpr::Loop(b) => self.check_nested_block(b),
            HirExpr::Borrow(inner) => Type::Reference { is_mut: false, inner: Box::new(self.infer_expr(inner)) },
            HirExpr::Move(inner) => self.infer_expr(inner),
            HirExpr::Closure { params, body } => {
                self.env.push_scope();
                let param_types: Vec<Type> = params
                    .iter()
                    .map(|p| {
                        let pty = self.resolve_ast_type(&p.type_ann);
                        self.env.insert_var(p.name.clone(), pty.clone());
                        pty
                    })
                    .collect();
                let saved_ret = std::mem::replace(&mut self.current_return, Type::Unknown);
                let saved_closure_ret = self.inferred_closure_ret.take();
                let body_ty = self.infer_expr(body);
                let ret_ty = match self.inferred_closure_ret.take() {
                    Some(rt) if matches!(body_ty, Type::Primitive(PrimitiveType::Void) | Type::Unknown) => rt,
                    _ => body_ty,
                };
                self.current_return = saved_ret;
                self.inferred_closure_ret = saved_closure_ret;
                self.env.pop_scope();
                Type::Fn(FnType {
                    params: param_types,
                    return_type: Box::new(ret_ty),
                })
            }
            HirExpr::TryBlock { body, catch_var, catch_body } => {
                let body_ty = self.check_nested_block(body);
                let mut ty = body_ty.clone();
                let void = Type::Primitive(PrimitiveType::Void);
                if let Some(cb) = catch_body {
                    self.env.push_scope();
                    if let Some(v) = catch_var {
                        self.env.insert_var(v.clone(), Type::Unknown);
                    }
                    for stmt in &cb.statements {
                        self.check_stmt(stmt, &self.current_return.clone());
                    }
                    let catch_ty = cb.final_expr.as_ref().map(|fe| self.infer_expr(fe)).unwrap_or(void.clone());
                    self.env.pop_scope();
                    if (Self::block_diverges(body) || body_ty == void) && catch_ty != void {
                        ty = catch_ty;
                    }
                }
                ty
            }
            HirExpr::TryPropagate(inner) => self.infer_try_propagate(inner),
            HirExpr::ForLoop { init, cond, update, body } => {
                if let Some(s) = init { self.check_stmt(s, &self.current_return.clone()); }
                if let Some(c) = cond { self.infer_expr(c); }
                if let Some(u) = update { self.check_stmt(u, &self.current_return.clone()); }
                self.env.push_scope();
                let result = self.check_nested_block(body);
                self.env.pop_scope();
                result
            }
            HirExpr::ForIn { index_var: _, item_var, iterable, body } => {
                let _iter_ty = self.infer_expr(iterable);
                self.env.push_scope();
                self.env.insert_var(item_var.clone(), Type::Unknown);
                let result = self.check_nested_block(body);
                self.env.pop_scope();
                result
            }
            HirExpr::Throw(value) => {
                let _inner = self.infer_expr(value);
                Type::Primitive(PrimitiveType::Void)
            }
            HirExpr::Array(elements) => {
                let mut elem_type = Type::Primitive(PrimitiveType::I64);
                for e in elements {
                    let t = self.infer_expr(e);
                    if matches!(&elem_type, Type::Primitive(PrimitiveType::I64)) {
                        elem_type = t;
                    }
                }
                Type::Primitive(PrimitiveType::I64)
            }
            HirExpr::Template(parts) => {
                for p in parts {
                    if let arca_hir::HirTemplatePart::Expr(e) = p {
                        self.infer_expr(e);
                    }
                }
                Type::Primitive(PrimitiveType::String)
            }
        }
    }

    fn infer_call(&mut self, callee: &HirExpr, args: &[HirExpr]) -> Type {
        if let Some(ty) = self.infer_enum_call(callee, args) {
            return ty;
        }
        let callee_ty = self.infer_expr(callee);
        let arg_types: Vec<Type> = args.iter().map(|a| self.infer_expr(a)).collect();
        match callee_ty {
            Type::Fn(fnt) => {
                let is_namespaced_fn = match callee {
                    HirExpr::Member { object, property, .. } => {
                        if let HirExpr::VarRef(ns) = object.as_ref() {
                            self.env.lookup_var(ns).is_none()
                                && self.env.functions.contains_key(&format!("{}.{}", ns, property))
                        } else {
                            false
                        }
                    }
                    _ => false,
                };
                let is_method_call = matches!(callee, HirExpr::Member { .. }) && !is_namespaced_fn;
                let total_args = if is_method_call { arg_types.len() + 1 } else { arg_types.len() };
                let skip_self = if is_method_call && fnt.params.len() == arg_types.len() + 1 { 1 } else { 0 };
                if !fnt.params.is_empty() {
                    if total_args != fnt.params.len() && arg_types.len() != fnt.params.len() {
                        self.diagnostics.push(
                            Diagnostic::error(format!(
                                "Function call argument count mismatch: expected {}, found {}",
                                fnt.params.len(),
                                arg_types.len()
                            ))
                            .with_code("E0211"),
                        );
                    } else {
                        for (idx, (arg_ty, param_ty)) in
                            arg_types.iter().zip(fnt.params.iter().skip(skip_self)).enumerate()
                        {
                            if !arg_ty.is_assignable_to(param_ty) {
                                self.diagnostics.push(
                                    Diagnostic::error(format!(
                                        "Argument {} type mismatch: expected '{}', found '{}'",
                                        idx + 1,
                                        param_ty,
                                        arg_ty
                                    ))
                                    .with_code("E0212"),
                                );
                            }
                        }
                    }
                }
                self.registered(*fnt.return_type)
            }
            Type::Struct { name, methods, .. } => {
                if let Some(new_m) = methods.get("new") {
                    self.registered(*new_m.return_type.clone())
                } else {
                    Type::Struct { name, fields: HashMap::new(), methods: HashMap::new() }
                }
            }
            _ => Type::Unknown,
        }
    }

    fn infer_try_propagate(&mut self, inner: &HirExpr) -> Type {
        let inner_ty = self.infer_expr(inner);
        match inner_ty {
            Type::ErrorUnion(variants) if !variants.is_empty() => {
                let err_ty = variants.get(1).cloned().unwrap_or(Type::Unknown);
                match &self.current_return {
                    Type::ErrorUnion(enclosing) if !enclosing.is_empty() => {
                        let enclosing_err = enclosing.get(1).cloned().unwrap_or(Type::Unknown);
                        if !err_ty.is_assignable_to(&enclosing_err) {
                            self.diagnostics.push(
                                Diagnostic::error(format!(
                                    "`?` propagates a '{}' error but this function returns '{}' errors",
                                    err_ty, enclosing_err
                                ))
                                .with_code("E0213"),
                            );
                        }
                    }
                    _ => self.diagnostics.push(
                        Diagnostic::error(
                            "`?` can only be used in a function whose return type is an error union (`T ! E`)",
                        )
                        .with_code("E0214")
                        .with_hint("Update the function signature to return `ReturnType ! ErrorType`"),
                    ),
                }
                variants[0].clone()
            }
            Type::Result(ok, _) => *ok,
            Type::Unknown => Type::Unknown,
            other => {
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "`?` applied to a value of type '{}', which is not an error union",
                        other
                    ))
                    .with_code("E0215"),
                );
                other
            }
        }
    }
}
