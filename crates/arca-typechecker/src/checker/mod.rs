//! Type Checker pass operating on HIR.

mod enums;
mod expr;
mod stmt;

use crate::env::TypeEnv;
use crate::types::{FnType, PrimitiveType, Type};
use arca_ast::TypeAnnotation;
use arca_diagnostics::Diagnostic;
use arca_hir::*;
use std::collections::HashMap;

pub struct TypeChecker {
    pub(crate) env: TypeEnv,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) current_return: Type,
    pub(crate) inferred_closure_ret: Option<Type>,
}

impl TypeChecker {
    pub fn new() -> Self {
        Self {
            env: TypeEnv::new(),
            diagnostics: Vec::new(),
            current_return: Type::Primitive(PrimitiveType::Void),
            inferred_closure_ret: None,
        }
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn check_program(&mut self, hir: &HirProgram) -> Vec<Diagnostic> {
        for name in hir.structs.keys() {
            self.env.structs.insert(
                name.clone(),
                Type::Struct { name: name.clone(), fields: HashMap::new(), methods: HashMap::new() },
            );
        }
        for (name, variants) in &hir.enums {
            self.env.enums.insert(name.clone(), variants.clone());
            self.env.structs.insert(
                name.clone(),
                Type::Struct { name: name.clone(), fields: HashMap::new(), methods: HashMap::new() },
            );
        }
        for (name, payloads) in &hir.enum_payloads {
            let resolved = payloads
                .iter()
                .map(|(v, ann)| (v.clone(), self.resolve_ast_type(ann)))
                .collect();
            self.env.enum_payloads.insert(name.clone(), resolved);
        }

        for (name, hir_struct) in &hir.structs {
            let mut field_types = HashMap::new();
            for f in &hir_struct.fields {
                let ty = self.resolve_ast_type(&f.type_ann);
                field_types.insert(f.name.clone(), ty);
            }
            let mut method_types = HashMap::new();
            self.env.current_struct = Some(name.clone());
            for (mname, mfn) in &hir_struct.methods {
                let param_types = mfn.params.iter().map(|p| self.resolve_ast_type(&p.type_ann)).collect();
                let ret_type = mfn.return_type.as_ref()
                    .map(|r| self.resolve_ast_type(r))
                    .unwrap_or(Type::Primitive(PrimitiveType::Void));
                method_types.insert(mname.clone(), FnType { params: param_types, return_type: Box::new(ret_type) });
            }
            self.env.current_struct = None;
            self.env.structs.insert(
                name.clone(),
                Type::Struct { name: name.clone(), fields: field_types, methods: method_types },
            );
        }

        // Refresh field types so nested struct fields see populated methods on other structs.
        for (name, hir_struct) in &hir.structs {
            let mut field_types = HashMap::new();
            for f in &hir_struct.fields {
                let ty = self.resolve_ast_type(&f.type_ann);
                field_types.insert(f.name.clone(), ty);
            }
            if let Some(Type::Struct { methods, .. }) = self.env.structs.get(name).cloned() {
                self.env.structs.insert(
                    name.clone(),
                    Type::Struct { name: name.clone(), fields: field_types, methods },
                );
            }
        }

        for (name, hir_fn) in &hir.functions {
            let param_types = hir_fn.params.iter().map(|p| self.resolve_ast_type(&p.type_ann)).collect();
            let ret_type = hir_fn.return_type.as_ref()
                .map(|r| self.resolve_ast_type(r))
                .unwrap_or(Type::Primitive(PrimitiveType::Void));
            let ret_type = if let Some(throws) = &hir_fn.throws_type {
                Type::Result(Box::new(ret_type), Box::new(self.resolve_ast_type(throws)))
            } else {
                ret_type
            };
            self.env.functions.insert(name.clone(), FnType { params: param_types, return_type: Box::new(ret_type) });
        }

        for ext in &hir.externs {
            let param_types = ext.params.iter().map(|p| self.resolve_ast_type(&p.type_ann)).collect();
            let ret_type = ext.return_type.as_ref()
                .map(|r| self.resolve_ast_type(r))
                .unwrap_or(Type::Primitive(PrimitiveType::Void));
            self.env.functions.insert(ext.name.clone(), FnType { params: param_types, return_type: Box::new(ret_type) });
        }

        // Register top-level `const` bindings as immutable global values (true value semantics).
        for (name, c) in &hir.consts {
            let declared = c.type_ann.as_ref().map(|ann| self.resolve_ast_type(ann));
            let val_ty = self.infer_expr(&c.value);
            let final_ty = if let Some(decl_ty) = declared {
                if !val_ty.is_assignable_to(&decl_ty) {
                    self.diagnostics.push(
                        Diagnostic::error(format!(
                            "Cannot assign type '{}' to const '{}' of type '{}'",
                            val_ty, name, decl_ty
                        ))
                        .with_code("E0202"),
                    );
                }
                decl_ty
            } else {
                match val_ty {
                    Type::UntypedInt(_) => Type::Primitive(PrimitiveType::I32),
                    Type::UntypedFloat(_) => Type::Primitive(PrimitiveType::F64),
                    other => other,
                }
            };
            self.env.insert_var_mut(name.clone(), final_ty, false);
        }

        for hir_struct in hir.structs.values() {
            self.env.current_struct = Some(hir_struct.name.clone());
            let st_ty = self.env.structs.get(&hir_struct.name).cloned();
            for mfn in hir_struct.methods.values() {
                self.env.push_scope();
                if let Some(st) = &st_ty {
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

        for hir_fn in hir.functions.values() {
            self.check_fn(hir_fn);
        }

        std::mem::take(&mut self.diagnostics)
    }

    pub(crate) fn resolve_ast_type(&self, ann: &TypeAnnotation) -> Type {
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
            TypeAnnotation::Ref { inner } => Type::Reference { is_mut: false, inner: Box::new(self.resolve_ast_type(inner)) },
            TypeAnnotation::Ptr { inner } => Type::Reference { is_mut: true, inner: Box::new(self.resolve_ast_type(inner)) },
            TypeAnnotation::Fn { params, return_type } => Type::Fn(FnType {
                params: params.iter().map(|p| self.resolve_ast_type(p)).collect(),
                return_type: Box::new(self.resolve_ast_type(return_type)),
            }),
            TypeAnnotation::Union(variants) => {
                if variants.len() == 2
                    && variants.iter().any(|v| matches!(v, TypeAnnotation::Named(n) if n == "null"))
                {
                    let inner = variants
                        .iter()
                        .find(|v| !matches!(v, TypeAnnotation::Named(n) if n == "null"))
                        .unwrap();
                    Type::Option(Box::new(self.resolve_ast_type(inner)))
                } else {
                    Type::ErrorUnion(variants.iter().map(|v| self.resolve_ast_type(v)).collect())
                }
            }
            TypeAnnotation::ErrorUnion { ok, err } => Type::ErrorUnion(vec![
                self.resolve_ast_type(ok),
                self.resolve_ast_type(err),
            ]),
            TypeAnnotation::Dyn(inner) => Type::Reference { is_mut: false, inner: Box::new(self.resolve_ast_type(inner)) },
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
        let expected_ret = hir_fn.return_type.as_ref()
            .map(|r| self.resolve_ast_type(r))
            .unwrap_or(Type::Primitive(PrimitiveType::Void));
        self.current_return = expected_ret.clone();
        self.check_block(&hir_fn.body, &expected_ret);
    }

    pub(crate) fn check_nested_block(&mut self, block: &HirBlock) -> Type {
        self.env.push_scope();
        for stmt in &block.statements {
            self.check_stmt(stmt, &self.current_return.clone());
        }
        let ty = block.final_expr.as_ref().map(|e| self.infer_expr(e)).unwrap_or(Type::Primitive(PrimitiveType::Void));
        self.env.pop_scope();
        ty
    }

    pub(crate) fn diverges(expr: &HirExpr) -> bool {
        match expr {
            HirExpr::Throw(_) => true,
            HirExpr::Block(b) | HirExpr::TryBlock { body: b, .. } => Self::block_diverges(b),
            HirExpr::If { then_branch, else_branch, .. } => {
                let then_diverges = Self::block_diverges(then_branch);
                let else_diverges = else_branch.as_ref().map_or(false, |e| match &**e {
                    HirExpr::Block(b) => b.final_expr.as_ref().map_or(false, |fe| Self::diverges(fe)),
                    other => Self::diverges(other),
                });
                then_diverges && else_diverges
            }
            _ => false,
        }
    }

    pub(crate) fn block_diverges(block: &HirBlock) -> bool {
        if block.final_expr.as_ref().map_or(false, |fe| Self::diverges(fe)) {
            return true;
        }
        matches!(block.statements.last(), Some(HirStmt::Return(_)))
    }

    pub(crate) fn check_block(&mut self, block: &HirBlock, expected_ret: &Type) {
        self.env.push_scope();
        for stmt in &block.statements {
            self.check_stmt(stmt, expected_ret);
        }
        if let Some(final_expr) = &block.final_expr {
            let returns_nothing = matches!(expected_ret, Type::Primitive(PrimitiveType::Void));
            if returns_nothing {
                self.check_stmt_expr(final_expr, expected_ret);
            } else {
                let final_ty = self.infer_expr(final_expr);
                if !final_ty.is_assignable_to(expected_ret)
                    && !Self::diverges(final_expr)
                    && !matches!(block.statements.last(), Some(HirStmt::Return(_)))
                {
                    self.diagnostics.push(
                        Diagnostic::error(format!("Type mismatch: expected '{}', found '{}'", expected_ret, final_ty))
                            .with_code("E0201")
                            .with_hint(format!("Return a value of type '{}'", expected_ret)),
                    );
                }
            }
        }
        self.env.pop_scope();
    }

    pub(crate) fn registered(&self, ty: Type) -> Type {
        match ty {
            Type::Struct { name, .. } => self.env.structs.get(&name).cloned().unwrap_or(Type::Struct {
                name,
                fields: HashMap::new(),
                methods: HashMap::new(),
            }),
            other => other,
        }
    }
}
