//! Type Checker pass operating on HIR.

use crate::env::TypeEnv;
use crate::types::{FnType, PrimitiveType, Type};
use arca_ast::{BinaryOp, LiteralKind, Pattern, TypeAnnotation, UnaryOp};
use arca_diagnostics::Diagnostic;
use arca_hir::*;
use std::collections::HashMap;

pub struct TypeChecker {
    env: TypeEnv,
    diagnostics: Vec<Diagnostic>,
    /// Return type of the function whose body is being checked. `return`
    /// statements inside nested blocks are checked against it.
    current_return: Type,
}

impl TypeChecker {
    pub fn new() -> Self {
        Self {
            env: TypeEnv::new(),
            diagnostics: Vec::new(),
            current_return: Type::Primitive(PrimitiveType::Void),
        }
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn check_program(&mut self, hir: &HirProgram) -> Vec<Diagnostic> {
        // Register struct types
        for (name, hir_struct) in &hir.structs {
            let mut field_types = HashMap::new();
            for f in &hir_struct.fields {
                let ty = self.resolve_ast_type(&f.type_ann);
                field_types.insert(f.name.clone(), ty);
            }

            let mut method_types = HashMap::new();
            // `Self` in a method signature resolves to the struct being registered.
            self.env.current_struct = Some(name.clone());
            for (mname, mfn) in &hir_struct.methods {
                let param_types = mfn
                    .params
                    .iter()
                    .map(|p| self.resolve_ast_type(&p.type_ann))
                    .collect();
                let ret_type = mfn
                    .return_type
                    .as_ref()
                    .map(|r| self.resolve_ast_type(r))
                    .unwrap_or(Type::Primitive(PrimitiveType::Void));

                method_types.insert(
                    mname.clone(),
                    FnType {
                        params: param_types,
                        return_type: Box::new(ret_type),
                    },
                );
            }
            self.env.current_struct = None;

            let st_type = Type::Struct {
                name: name.clone(),
                fields: field_types,
                methods: method_types,
            };

            self.env.structs.insert(name.clone(), st_type);
        }

        // Register top-level functions
        for (name, hir_fn) in &hir.functions {
            let param_types = hir_fn
                .params
                .iter()
                .map(|p| self.resolve_ast_type(&p.type_ann))
                .collect();
            let ret_type = hir_fn
                .return_type
                .as_ref()
                .map(|r| self.resolve_ast_type(r))
                .unwrap_or(Type::Primitive(PrimitiveType::Void));

            let ret_type = if let Some(throws) = &hir_fn.throws_type {
                let throws_ty = self.resolve_ast_type(throws);
                Type::Result(Box::new(ret_type), Box::new(throws_ty))
            } else {
                ret_type
            };

            self.env.functions.insert(
                name.clone(),
                FnType {
                    params: param_types,
                    return_type: Box::new(ret_type),
                },
            );
        }

        // Register extern functions
        for ext in &hir.externs {
            let param_types = ext.params.iter()
                .map(|p| self.resolve_ast_type(&p.type_ann))
                .collect();
            let ret_type = ext.return_type.as_ref()
                .map(|r| self.resolve_ast_type(r))
                .unwrap_or(Type::Primitive(PrimitiveType::Void));
            self.env.functions.insert(
                ext.name.clone(),
                FnType {
                    params: param_types,
                    return_type: Box::new(ret_type),
                },
            );
        }

        // Check struct methods
        for hir_struct in hir.structs.values() {
            self.env.current_struct = Some(hir_struct.name.clone());
            let st_ty = &self.env.structs.get(&hir_struct.name).cloned();
            for mfn in hir_struct.methods.values() {
                self.env.push_scope();

                // Bind self and struct fields in method scope
                if let Some(st) = st_ty {
                    self.env.insert_var("self".to_string(), st.clone());
                    if let Type::Struct { fields, .. } = st {
                        for (fname, fty) in fields {
                            self.env.insert_var(fname.clone(), fty.clone());
                        }
                    }
                }

                self.check_fn_body(mfn);
                self.env.pop_scope();
            }
            self.env.current_struct = None;
        }

        // Check top-level functions
        for hir_fn in hir.functions.values() {
            self.check_fn(hir_fn);
        }

        std::mem::take(&mut self.diagnostics)
    }

    fn resolve_ast_type(&self, ann: &TypeAnnotation) -> Type {
        match ann {
            TypeAnnotation::Named(name) => self.env.lookup_type_annotation(name),
            TypeAnnotation::Generic { name, args } => {
                if name == "Option" && args.len() == 1 {
                    Type::Option(Box::new(self.resolve_ast_type(&args[0])))
                } else if name == "Result" && args.len() == 2 {
                    Type::Result(Box::new(self.resolve_ast_type(&args[0])), Box::new(self.resolve_ast_type(&args[1])))
                } else {
                    self.env.lookup_type_annotation(name)
                }
            }
            TypeAnnotation::Ref { inner } => Type::Reference {
                is_mut: false,
                inner: Box::new(self.resolve_ast_type(inner)),
            },
            TypeAnnotation::Ptr { inner } => Type::Reference {
                is_mut: true,
                inner: Box::new(self.resolve_ast_type(inner)),
            },
            TypeAnnotation::Fn { params, return_type } => Type::Fn(FnType {
                params: params.iter().map(|p| self.resolve_ast_type(p)).collect(),
                return_type: Box::new(self.resolve_ast_type(return_type)),
            }),
            TypeAnnotation::Union(variants) => Type::ErrorUnion(
                variants.iter().map(|v| self.resolve_ast_type(v)).collect(),
            ),
            TypeAnnotation::ErrorUnion { ok, err } => Type::ErrorUnion(vec![
                self.resolve_ast_type(ok),
                self.resolve_ast_type(err),
            ]),
            TypeAnnotation::Dyn(inner) => Type::Reference {
                is_mut: false,
                inner: Box::new(self.resolve_ast_type(inner)),
            },
        }
    }

    fn check_fn(&mut self, hir_fn: &HirFn) {
        self.env.push_scope();
        self.check_fn_body(hir_fn);
        self.env.pop_scope();
    }

    fn check_fn_body(&mut self, hir_fn: &HirFn) {
        for param in &hir_fn.params {
            let ptype = self.resolve_ast_type(&param.type_ann);
            self.env.insert_var(param.name.clone(), ptype);
        }

        let expected_ret = hir_fn
            .return_type
            .as_ref()
            .map(|r| self.resolve_ast_type(r))
            .unwrap_or(Type::Primitive(PrimitiveType::Void));

        self.current_return = expected_ret.clone();
        self.check_block(&hir_fn.body, &expected_ret);
    }

    /// Check the statements of a nested block (an `if`/`loop` body used as an
    /// expression) in their own scope and return the type of its value. These
    /// statements used to be skipped entirely, so a `let` inside an `if` body
    /// was never registered and later uses of the variable were "unknown".
    fn check_nested_block(&mut self, block: &HirBlock) -> Type {
        self.env.push_scope();
        for stmt in &block.statements {
            self.check_stmt(stmt, &self.current_return.clone());
        }
        let ty = block.final_expr
            .as_ref()
            .map(|e| self.infer_expr(e))
            .unwrap_or(Type::Primitive(PrimitiveType::Void));
        self.env.pop_scope();
        ty
    }

    /// Whether evaluating `expr` can never produce a value because it throws.
    /// A diverging expression satisfies any expected type.
    fn diverges(expr: &HirExpr) -> bool {
        match expr {
            HirExpr::Throw(_) => true,
            HirExpr::Block(b) | HirExpr::TryBlock { body: b, .. } => Self::block_diverges(b),
            HirExpr::If { then_branch, else_branch, .. } => {
                let then_diverges = Self::block_diverges(then_branch);
                let else_diverges = else_branch
                    .as_ref()
                    .map_or(false, |e| match &**e {
                        HirExpr::Block(b) => b.final_expr.as_ref().map_or(false, |fe| Self::diverges(fe)),
                        other => Self::diverges(other),
                    });
                then_diverges && else_diverges
            }
            _ => false,
        }
    }

    /// Whether a block can never produce a value: its final expression throws,
    /// or it ends by leaving with `return`.
    fn block_diverges(block: &HirBlock) -> bool {
        if block.final_expr.as_ref().map_or(false, |fe| Self::diverges(fe)) {
            return true;
        }
        matches!(block.statements.last(), Some(HirStmt::Return(_)))
    }

    fn check_block(&mut self, block: &HirBlock, expected_ret: &Type) {
        self.env.push_scope();

        for stmt in &block.statements {
            self.check_stmt(stmt, expected_ret);
        }

        if let Some(final_expr) = &block.final_expr {
            let final_ty = self.infer_expr(final_expr);
            if !final_ty.is_assignable_to(expected_ret)
                && !Self::diverges(final_expr)
                && !matches!(block.statements.last(), Some(HirStmt::Return(_)))
            {
                self.diagnostics.push(Diagnostic::error(format!(
                    "Type mismatch: expected '{}', found '{}'",
                    expected_ret, final_ty
                )));
            }
        }

        self.env.pop_scope();
    }

    fn bind_pattern_vars(&mut self, pattern: &Pattern, matched_type: &Type) {
        match pattern {
            Pattern::Identifier(name) => {
                self.env.insert_var(name.clone(), matched_type.clone());
            }
            Pattern::Variant { variant, inner, .. } => {
                for (i, subpat) in inner.iter().enumerate() {
                    let sub_ty = match matched_type {
                        Type::Result(ok_ty, _) if variant == "Ok" => {
                            if i == 0 { *ok_ty.clone() } else { Type::Unknown }
                        }
                        Type::Result(_, err_ty) if variant == "Err" => {
                            if i == 0 { *err_ty.clone() } else { Type::Unknown }
                        }
                        Type::Enum { variants, .. } => {
                            if let Some(payloads) = variants.get(variant) {
                                payloads.get(i).cloned().unwrap_or(Type::Unknown)
                            } else {
                                Type::Unknown
                            }
                        }
                        _ => Type::Unknown,
                    };
                    self.bind_pattern_vars(subpat, &sub_ty);
                }
            }
            _ => {}
        }
    }

    fn check_stmt(&mut self, stmt: &HirStmt, expected_ret: &Type) {
        match stmt {
            HirStmt::VarDecl {
                is_const: _,
                name,
                type_ann,
                init,
            } => {
                let declared_type = type_ann.as_ref().map(|ann| self.resolve_ast_type(ann));

                let inferred_type = if let Some(init_expr) = init {
                    let init_ty = self.infer_expr(init_expr);
                    if let Some(ref decl_ty) = declared_type {
                        if !init_ty.is_assignable_to(decl_ty) {
                            self.diagnostics.push(Diagnostic::error(format!(
                                "Cannot assign type '{}' to variable '{}' of type '{}'",
                                init_ty, name, decl_ty
                            )));
                        }
                        decl_ty.clone()
                    } else {
                        match init_ty {
                            Type::UntypedInt(_) => Type::Primitive(PrimitiveType::I32),
                            Type::UntypedFloat(_) => Type::Primitive(PrimitiveType::F64),
                            other => other,
                        }
                    }
                } else {
                    declared_type.unwrap_or(Type::Unknown)
                };

                self.env.insert_var(name.clone(), inferred_type);
            }
            HirStmt::Return(opt_expr) => {
                let actual_ret = if let Some(expr) = opt_expr {
                    self.infer_expr(expr)
                } else {
                    Type::Primitive(PrimitiveType::Void)
                };

                if !actual_ret.is_assignable_to(expected_ret) {
                    self.diagnostics.push(Diagnostic::error(format!(
                        "Return type mismatch: expected '{}', found '{}'",
                        expected_ret, actual_ret
                    )));
                }
            }
            HirStmt::Defer(expr) => {
                self.infer_expr(expr);
            }
            HirStmt::Break | HirStmt::Continue => {}
            HirStmt::Expr(expr) => {
                self.infer_expr(expr);
            }
            HirStmt::Assign { target, value } => {
                let val_ty = self.infer_expr(value);
                if let Some(prev) = self.env.lookup_var(target) {
                    if !val_ty.is_assignable_to(&prev) && !prev.is_assignable_to(&val_ty) {
                        self.diagnostics.push(Diagnostic::error(format!(
                            "Cannot assign type '{}' to variable '{}' of type '{}'",
                            val_ty, target, prev
                        )));
                    }
                }
                self.env.insert_var(target.clone(), val_ty);
            }
            HirStmt::Destructure { struct_name: _, fields, init } => {
                let init_ty = self.infer_expr(init);
                let _field_names = if let Type::Struct { fields: fmap, .. } = &init_ty {
                    fmap.keys().cloned().collect()
                } else {
                    fields.clone()
                };
                for fname in fields {
                    let fty = match &init_ty {
                        Type::Struct { fields: fmap, .. } => {
                            fmap.get(fname).cloned().unwrap_or(Type::Unknown)
                        }
                        _ => Type::Unknown,
                    };
                    self.env.insert_var(fname.clone(), fty);
                }
            }
        }
    }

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
                    ty
                } else if let Some(st) = self.env.structs.get(name) {
                    st.clone()
                } else if let Some(fnt) = self.env.functions.get(name) {
                    Type::Fn(fnt.clone())
                } else {
                    self.diagnostics.push(Diagnostic::error(format!(
                        "Unknown variable or identifier '{}'",
                        name
                    )));
                    Type::Unknown
                }
            }
            HirExpr::Binary { left, op, right } => {
                let lty = self.infer_expr(left);
                let rty = self.infer_expr(right);

                match op {
                    BinaryOp::Equal
                    | BinaryOp::NotEqual
                    | BinaryOp::Less
                    | BinaryOp::LessEqual
                    | BinaryOp::Greater
                    | BinaryOp::GreaterEqual
                    | BinaryOp::And
                    | BinaryOp::Or => Type::Primitive(PrimitiveType::Bool),

                    BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
                        if lty.is_numeric() {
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
            HirExpr::Call { callee, args } => {
                let callee_ty = self.infer_expr(callee);
                let arg_types: Vec<Type> = args.iter().map(|a| self.infer_expr(a)).collect();

                match callee_ty {
                    Type::Fn(fnt) => {
                        let is_method_call = matches!(**callee, HirExpr::Member { .. });
                        let total_args = if is_method_call { arg_types.len() + 1 } else { arg_types.len() };
                        // `obj.method(a)` passes `obj` implicitly: the declared
                        // parameters are `[self, a]`, so compare against the tail.
                        // `Type.method(a)` (associated call) passes no receiver.
                        let skip_self = if is_method_call && fnt.params.len() == arg_types.len() + 1 { 1 } else { 0 };

                        // Allow variadic/built-in functions like println, print, etc.
                        if fnt.params.is_empty() {
                            // Built-in variadic function
                        } else if total_args != fnt.params.len() && arg_types.len() != fnt.params.len() {
                            self.diagnostics.push(Diagnostic::error(format!(
                                "Function call argument count mismatch: expected {}, found {}",
                                fnt.params.len(),
                                arg_types.len()
                            )));
                        } else {
                            for (idx, (arg_ty, param_ty)) in
                                arg_types.iter().zip(fnt.params.iter().skip(skip_self)).enumerate()
                            {
                                if !arg_ty.is_assignable_to(param_ty) {
                                    self.diagnostics.push(Diagnostic::error(format!(
                                        "Argument {} type mismatch: expected '{}', found '{}'",
                                        idx + 1,
                                        param_ty,
                                        arg_ty
                                    )));
                                }
                            }
                        }
                        *fnt.return_type
                    }
                    Type::Struct { name, methods, .. } => {
                        if let Some(new_m) = methods.get("new") {
                            *new_m.return_type.clone()
                        } else {
                            Type::Struct {
                                name,
                                fields: HashMap::new(),
                                methods: HashMap::new(),
                            }
                        }
                    }
                    _ => Type::Unknown,
                }
            }
            HirExpr::Member { object, property, .. } => {
                let obj_ty = self.infer_expr(object);
                match obj_ty {
                    Type::Struct { fields, methods, .. } => {
                        if let Some(fty) = fields.get(property) {
                            fty.clone()
                        } else if let Some(mty) = methods.get(property) {
                            Type::Fn(mty.clone())
                        } else {
                            self.diagnostics.push(Diagnostic::error(format!(
                                "Member property '{}' does not exist on struct",
                                property
                            )));
                            Type::Unknown
                        }
                    }
                    _ => Type::Unknown,
                }
            }
            HirExpr::StructInit {
                struct_name,
                fields,
            } => {
                if let Some(st_ty) = self.env.structs.get(struct_name).cloned() {
                    if let Type::Struct {
                        fields: expected_fields,
                        ..
                    } = &st_ty
                    {
                        for (fname, fexpr) in fields {
                            let fval_ty = self.infer_expr(fexpr);
                            if let Some(expected_ty) = expected_fields.get(fname) {
                                if !fval_ty.is_assignable_to(expected_ty) {
                                    self.diagnostics.push(Diagnostic::error(format!(
                                        "Field '{}' type mismatch in struct '{}': expected '{}', found '{}'",
                                        fname, struct_name, expected_ty, fval_ty
                                    )));
                                }
                            } else {
                                self.diagnostics.push(Diagnostic::error(format!(
                                    "Unknown field '{}' in struct '{}' initialization",
                                    fname, struct_name
                                )));
                            }
                        }
                    }
                    st_ty
                } else {
                    self.diagnostics.push(Diagnostic::error(format!(
                        "Unknown struct type '{}'",
                        struct_name
                    )));
                    Type::Unknown
                }
            }
            HirExpr::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let cond_ty = self.infer_expr(cond);
                if !cond_ty.is_assignable_to(&Type::Primitive(PrimitiveType::Bool)) {
                    self.diagnostics.push(Diagnostic::error(format!(
                        "If condition must be of type 'bool', found '{}'",
                        cond_ty
                    )));
                }

                let mut then_ty = self.check_nested_block(then_branch);

                if let Some(else_expr) = else_branch {
                    let else_ty = match &**else_expr {
                        HirExpr::Block(b) => self.check_nested_block(b),
                        other => self.infer_expr(other),
                    };
                    // A branch that throws has no value: the expression takes the type of the other one.
                    let then_diverges = Self::diverges(&HirExpr::Block(then_branch.clone()));
                    let else_diverges = match &**else_expr {
                        HirExpr::Block(b) => Self::diverges(&HirExpr::Block(b.clone())),
                        other => Self::diverges(other),
                    };
                    if !then_diverges && !else_diverges
                        && !then_ty.is_assignable_to(&else_ty) && !else_ty.is_assignable_to(&then_ty)
                    {
                        self.diagnostics.push(Diagnostic::error(format!(
                            "If/else branch type mismatch: 'then' has type '{}', 'else' has type '{}'",
                            then_ty, else_ty
                        )));
                    }
                    if then_diverges {
                        then_ty = else_ty;
                    }
                }

                then_ty
            }
            HirExpr::Match { value, arms } => {
                let val_ty = self.infer_expr(value);
                let mut first_arm_ty = Type::Unknown;

                for (idx, arm) in arms.iter().enumerate() {
                    self.env.push_scope();
                    self.bind_pattern_vars(&arm.pattern, &val_ty);
                    let arm_body_ty = self.infer_expr(&arm.body);
                    if idx == 0 {
                        first_arm_ty = arm_body_ty;
                    } else if !arm_body_ty.is_assignable_to(&first_arm_ty) {
                        self.diagnostics.push(Diagnostic::error(format!(
                            "Match arm type mismatch: expected '{}', found '{}'",
                            first_arm_ty, arm_body_ty
                        )));
                    }
                    self.env.pop_scope();
                }

                let _ = val_ty;
                first_arm_ty
            }
            HirExpr::Block(b) => self.check_nested_block(b),
            HirExpr::Borrow(inner) => {
                let inner_ty = self.infer_expr(inner);
                Type::Reference {
                    is_mut: false,
                    inner: Box::new(inner_ty),
                }
            }
            HirExpr::Move(inner) => self.infer_expr(inner),
            HirExpr::Comptime(b) => self.check_nested_block(b),
            HirExpr::GroupBlock(b) => self.check_nested_block(b),
            HirExpr::Closure { params, body } => {
                self.env.push_scope();
                for p in params {
                    let pty = self.resolve_ast_type(&p.type_ann);
                    self.env.insert_var(p.name.clone(), pty);
                }
                let ret_ty = self.infer_expr(body);
                self.env.pop_scope();
                Type::Fn(FnType {
                    params: params.iter().map(|p| self.resolve_ast_type(&p.type_ann)).collect(),
                    return_type: Box::new(ret_ty),
                })
            }
            HirExpr::TryBlock { body, catch_var, catch_body } => {
                let body_ty = self.check_nested_block(body);
                // The value of a `try` is whichever block can produce one: a
                // body that ends in `throw`/`return` leaves the handler's value.
                let mut ty = body_ty.clone();
                let void = Type::Primitive(PrimitiveType::Void);
                if let Some(cb) = catch_body {
                    self.env.push_scope();
                    if let Some(v) = catch_var {
                        // The thrown value has no static type yet.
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
            HirExpr::TryPropagate(inner) => {
                let inner_ty = self.infer_expr(inner);
                match inner_ty {
                    Type::ErrorUnion(variants) if !variants.is_empty() => {
                        let err_ty = variants.get(1).cloned().unwrap_or(Type::Unknown);
                        match &self.current_return {
                            Type::ErrorUnion(enclosing) if !enclosing.is_empty() => {
                                let enclosing_err = enclosing.get(1).cloned().unwrap_or(Type::Unknown);
                                if !err_ty.is_assignable_to(&enclosing_err) {
                                    self.diagnostics.push(Diagnostic::error(format!(
                                        "`?` propagates a '{}' error but this function returns '{}' errors",
                                        err_ty, enclosing_err
                                    )));
                                }
                            }
                            _ => self.diagnostics.push(Diagnostic::error(
                                "`?` can only be used in a function whose return type is an error union (`T ! E`)",
                            )),
                        }
                        variants[0].clone()
                    }
                    Type::Result(ok, _) => *ok,
                    Type::Unknown => Type::Unknown,
                    other => {
                        self.diagnostics.push(Diagnostic::error(format!(
                            "`?` applied to a value of type '{}', which is not an error union",
                            other
                        )));
                        other
                    }
                }
            }
            HirExpr::Spawn(b) => self.check_nested_block(b),
            HirExpr::Loop(b) => self.check_nested_block(b),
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
        }
    }
}
