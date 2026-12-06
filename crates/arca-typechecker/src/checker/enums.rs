//! Enum variant member access and payload call checking.

use super::TypeChecker;
use crate::types::Type;
use arca_ast::Pattern;
use arca_diagnostics::Diagnostic;
use arca_hir::{HirExpr, HirMatchArm};
use std::collections::{HashMap, HashSet};

impl TypeChecker {
    pub(crate) fn infer_enum_member(&mut self, object: &HirExpr, property: &str) -> Option<Type> {
        let HirExpr::VarRef(n) = object else { return None };
        if self.env.lookup_var(n).is_some() {
            return None;
        }
        let variants = self.env.enums.get(n)?;
        if variants.contains_key(property) {
            Some(self.env.structs.get(n).cloned().unwrap_or(Type::Struct {
                name: n.clone(),
                fields: HashMap::new(),
                methods: HashMap::new(),
            }))
        } else {
            self.diagnostics.push(
                Diagnostic::error(format!("Variant '{}' does not exist on enum '{}'", property, n))
                    .with_code("E0205"),
            );
            Some(Type::Unknown)
        }
    }

    pub(crate) fn infer_enum_call(&mut self, callee: &HirExpr, args: &[HirExpr]) -> Option<Type> {
        let HirExpr::Member { object, property, .. } = callee else { return None };
        let HirExpr::VarRef(n) = &**object else { return None };
        if self.env.lookup_var(n).is_some() {
            return None;
        }
        let variants = self.env.enums.get(n)?.clone();
        if !variants.contains_key(property.as_str()) {
            return None;
        }
        let enum_name = n.clone();
        let arg_types: Vec<Type> = args.iter().map(|a| self.infer_expr(a)).collect();
        let expected = self.env.enum_payloads.get(&enum_name).and_then(|m| m.get(property.as_str())).cloned();
        match expected {
            Some(exp_ty) => {
                if arg_types.len() != 1 {
                    self.diagnostics.push(
                        Diagnostic::error(format!(
                            "Enum variant '{}.{}' expects 1 payload argument, found {}",
                            enum_name, property, arg_types.len()
                        ))
                        .with_code("E0211"),
                    );
                } else if !arg_types[0].is_assignable_to(&exp_ty) {
                    self.diagnostics.push(
                        Diagnostic::error(format!(
                            "Enum variant '{}.{}' payload mismatch: expected '{}', found '{}'",
                            enum_name, property, exp_ty, arg_types[0]
                        ))
                        .with_code("E0212"),
                    );
                }
            }
            None if !arg_types.is_empty() => {
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "Enum variant '{}.{}' takes no payload, found {}",
                        enum_name, property, arg_types.len()
                    ))
                    .with_code("E0211"),
                );
            }
            None => {}
        }
        Some(self.env.structs.get(&enum_name).cloned().unwrap_or(Type::Struct {
            name: enum_name,
            fields: HashMap::new(),
            methods: HashMap::new(),
        }))
    }

    pub(crate) fn check_match_exhaustiveness(&mut self, matched_ty: &Type, arms: &[HirMatchArm]) {
        let enum_name = match matched_ty {
            Type::Struct { name, .. } | Type::Enum { name, .. } => name.as_str(),
            _ => return,
        };
        let Some(variants) = self.env.enums.get(enum_name) else { return };
        let has_wildcard = arms.iter().any(|arm| match &arm.pattern {
            Pattern::Wildcard => true,
            Pattern::Identifier(id) => id == "_" || !variants.contains_key(id.as_str()),
            _ => false,
        });
        if has_wildcard {
            return;
        }
        let mut covered = HashSet::new();
        for arm in arms {
            match &arm.pattern {
                Pattern::Variant { variant, .. } => {
                    covered.insert(variant.as_str());
                }
                Pattern::Identifier(id) if variants.contains_key(id.as_str()) => {
                    covered.insert(id.as_str());
                }
                _ => {}
            }
        }
        let mut missing: Vec<&str> = variants
            .keys()
            .map(|k| k.as_str())
            .filter(|v| !covered.contains(v))
            .collect();
        missing.sort();
        if !missing.is_empty() {
            self.diagnostics.push(
                Diagnostic::error(format!(
                    "Non-exhaustive match on enum '{}': missing variant(s) {}",
                    enum_name,
                    missing.join(", ")
                ))
                .with_code("E0214")
                .with_hint("Add match arms for the missing variants or a `_ => ...` wildcard arm"),
            );
        }
    }
}
