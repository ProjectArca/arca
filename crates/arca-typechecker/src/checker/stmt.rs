//! Statement and pattern binding type checking.

use super::TypeChecker;
use crate::types::{PrimitiveType, Type};
use arca_ast::Pattern;
use arca_diagnostics::Diagnostic;
use arca_hir::HirStmt;

impl TypeChecker {
    pub(crate) fn bind_pattern_vars(&mut self, pattern: &Pattern, matched_type: &Type) {
        match pattern {
            Pattern::Identifier(name) => self.env.insert_var(name.clone(), matched_type.clone()),
            Pattern::Variant { variant, inner, .. } => {
                for (i, subpat) in inner.iter().enumerate() {
                    let sub_ty = match matched_type {
                        Type::Result(ok_ty, _) if variant == "Ok" => {
                            if i == 0 { *ok_ty.clone() } else { Type::Unknown }
                        }
                        Type::Result(_, err_ty) if variant == "Err" => {
                            if i == 0 { *err_ty.clone() } else { Type::Unknown }
                        }
                        Type::Enum { variants, .. } => variants
                            .get(variant)
                            .and_then(|p| p.get(i).cloned())
                            .unwrap_or(Type::Unknown),
                        Type::Struct { name, .. } => {
                            if i == 0 {
                                self.env.enum_payloads.get(name)
                                    .and_then(|m| m.get(variant))
                                    .cloned()
                                    .unwrap_or(Type::Unknown)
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

    pub(crate) fn check_stmt(&mut self, stmt: &HirStmt, expected_ret: &Type) {
        match stmt {
            HirStmt::VarDecl { is_const, is_mut, name, type_ann, init } => {
                let declared_type = type_ann.as_ref().map(|ann| self.resolve_ast_type(ann));
                let inferred_type = if let Some(init_expr) = init {
                    let init_ty = self.infer_expr(init_expr);
                    if let Some(ref decl_ty) = declared_type {
                        if !init_ty.is_assignable_to(decl_ty) {
                            self.diagnostics.push(
                                Diagnostic::error(format!(
                                    "Cannot assign type '{}' to variable '{}' of type '{}'",
                                    init_ty, name, decl_ty
                                ))
                                .with_code("E0202")
                                .with_hint(format!("Convert value to '{}' or update type annotation on '{}'", decl_ty, name)),
                            );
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
                self.env.insert_var_mut(name.clone(), inferred_type, *is_mut && !*is_const);
            }
            HirStmt::Return(opt_expr) => {
                let actual_ret = opt_expr.as_ref()
                    .map(|e| self.infer_expr(e))
                    .unwrap_or(Type::Primitive(PrimitiveType::Void));
                if matches!(expected_ret, Type::Unknown) {
                    if self.inferred_closure_ret.is_none()
                        || matches!(self.inferred_closure_ret, Some(Type::Primitive(PrimitiveType::Void)))
                    {
                        self.inferred_closure_ret = Some(actual_ret);
                    }
                } else if !actual_ret.is_assignable_to(expected_ret) {
                    self.diagnostics.push(
                        Diagnostic::error(format!(
                            "Return type mismatch: expected '{}', found '{}'",
                            expected_ret, actual_ret
                        ))
                        .with_code("E0203")
                        .with_hint(format!("Ensure returned expression matches '{}'", expected_ret)),
                    );
                }
            }
            HirStmt::Defer(expr) | HirStmt::Expr(expr) => {
                self.infer_expr(expr);
            }
            HirStmt::Break | HirStmt::Continue => {}
            HirStmt::Assign { target, value } => {
                let val_ty = self.infer_expr(value);
                if let Some((obj_name, field_name)) = target.split_once('.') {
                    if let Some(obj_ty) = self.env.lookup_var(obj_name) {
                        let resolved = self.registered(obj_ty);
                        if let Type::Struct { name, fields, .. } = resolved {
                            let live_fields = match self.env.structs.get(&name) {
                                Some(Type::Struct { fields: f, .. }) => f.clone(),
                                _ => fields,
                            };
                            if let Some(fty) = live_fields.get(field_name) {
                                if !val_ty.is_assignable_to(fty) && !fty.is_assignable_to(&val_ty) {
                                    self.diagnostics.push(
                                        Diagnostic::error(format!(
                                            "Cannot assign type '{}' to field '{}.{}' of type '{}'",
                                            val_ty, name, field_name, fty
                                        ))
                                        .with_code("E0202"),
                                    );
                                }
                            }
                        }
                    }
                } else if let Some(prev) = self.env.lookup_var(target) {
                    if !self.env.is_var_mut(target) {
                        self.diagnostics.push(
                            Diagnostic::error(format!("Cannot assign to immutable variable '{}'", target))
                                .with_code("E0213")
                                .with_hint(format!("Declare '{}' with `let {} = ...` instead of `const`", target, target)),
                        );
                    }
                    if !val_ty.is_assignable_to(&prev) && !prev.is_assignable_to(&val_ty) {
                        self.diagnostics.push(
                            Diagnostic::error(format!(
                                "Cannot assign type '{}' to variable '{}' of type '{}'",
                                val_ty, target, prev
                            ))
                            .with_code("E0202"),
                        );
                    }
                    self.env.insert_var_mut(target.clone(), val_ty, self.env.is_var_mut(target));
                } else {
                    self.env.insert_var(target.clone(), val_ty);
                }
            }
            HirStmt::Destructure { struct_name: _, fields, init } => {
                let init_ty = self.infer_expr(init);
                for fname in fields {
                    let fty = match &init_ty {
                        Type::Struct { fields: fmap, .. } => fmap.get(fname).cloned().unwrap_or(Type::Unknown),
                        _ => Type::Unknown,
                    };
                    self.env.insert_var(fname.clone(), fty);
                }
            }
            HirStmt::ArrayDestructure { names, init } => {
                let init_ty = self.infer_expr(init);
                for (idx, vname) in names.iter().enumerate() {
                    let vty = match &init_ty {
                        Type::Struct { fields: fmap, .. } => {
                            let key = if fmap.contains_key("value") && fmap.contains_key("set") {
                                if idx == 0 { Some("value") } else if idx == 1 { Some("set") } else { None }
                            } else if fmap.contains_key("state") && fmap.contains_key("dispatch") {
                                if idx == 0 { Some("state") } else if idx == 1 { Some("dispatch") } else { None }
                            } else if fmap.contains_key("first") && fmap.contains_key("second") {
                                if idx == 0 { Some("first") } else if idx == 1 { Some("second") } else { None }
                            } else {
                                None
                            };
                            if let Some(k) = key {
                                fmap.get(k).cloned().unwrap_or(Type::Unknown)
                            } else {
                                let num_key = format!("_{}", idx);
                                fmap.get(&num_key).cloned().unwrap_or(Type::Unknown)
                            }
                        }
                        _ => Type::Unknown,
                    };
                    self.env.insert_var(vname.clone(), vty);
                }
            }
        }
    }
}
