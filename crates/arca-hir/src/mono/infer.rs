//! Type argument inference, unification, and name mangling for monomorphization.

use super::MonoCtx;
use crate::*;
use arca_ast::{BinaryOp, LiteralKind, ParamDef, TypeAnnotation, UnaryOp};
use std::collections::HashMap;

impl MonoCtx {
    pub(super) fn infer_struct_type_args(
        &self,
        tpl: &HirStruct,
        fields: &[(String, HirExpr)],
        env: &[HashMap<String, TypeAnnotation>],
    ) -> Vec<TypeAnnotation> {
        let mut inferred = HashMap::new();
        for (fname, fexpr) in fields {
            if let Some(fdef) = tpl.fields.iter().find(|f| &f.name == fname) {
                if let Some(actual) = self.infer_type(fexpr, env) {
                    unify_type(&tpl.type_params, &fdef.type_ann, &actual, &mut inferred);
                }
            }
        }
        tpl.type_params.iter().filter_map(|p| inferred.get(p).cloned()).collect()
    }

    pub(super) fn infer_param_type_args(
        &self,
        type_params: &[String],
        params: &[ParamDef],
        args: &[HirExpr],
        env: &[HashMap<String, TypeAnnotation>],
    ) -> Vec<TypeAnnotation> {
        let mut inferred = HashMap::new();
        for (param, arg) in params.iter().zip(args.iter()) {
            if let Some(actual) = self.infer_type(arg, env) {
                unify_type(type_params, &param.type_ann, &actual, &mut inferred);
            }
        }
        type_params.iter().filter_map(|p| inferred.get(p).cloned()).collect()
    }

    pub(super) fn infer_type(
        &self,
        expr: &HirExpr,
        env: &[HashMap<String, TypeAnnotation>],
    ) -> Option<TypeAnnotation> {
        match expr {
            HirExpr::Literal(lit) => match lit {
                LiteralKind::Int(_) => Some(TypeAnnotation::Named("i64".into())),
                LiteralKind::Float(_) => Some(TypeAnnotation::Named("f64".into())),
                LiteralKind::String(_) => Some(TypeAnnotation::Named("string".into())),
                LiteralKind::Bool(_) => Some(TypeAnnotation::Named("bool".into())),
                LiteralKind::Char(_) => Some(TypeAnnotation::Named("char".into())),
                LiteralKind::None => None,
            },
            HirExpr::Template(_) => Some(TypeAnnotation::Named("string".into())),
            HirExpr::VarRef(name) => env.iter().rev().find_map(|s| s.get(name)).cloned(),
            HirExpr::StructInit { struct_name, .. } => Some(TypeAnnotation::Named(struct_name.clone())),
            HirExpr::Borrow(inner) | HirExpr::Move(inner) => self.infer_type(inner, env),
            HirExpr::TryPropagate(inner) => match self.infer_type(inner, env)? {
                TypeAnnotation::ErrorUnion { ok, .. } => Some(*ok),
                other => Some(other),
            },
            HirExpr::Unary { op: UnaryOp::Not, .. } => Some(TypeAnnotation::Named("bool".into())),
            HirExpr::Unary { expr: inner, .. } => self.infer_type(inner, env),
            HirExpr::Cast { to_type, .. } => Some(to_type.clone()),
            HirExpr::Binary { op, left, .. } => match op {
                BinaryOp::Equal
                | BinaryOp::NotEqual
                | BinaryOp::Less
                | BinaryOp::LessEqual
                | BinaryOp::Greater
                | BinaryOp::GreaterEqual
                | BinaryOp::And
                | BinaryOp::Or => Some(TypeAnnotation::Named("bool".into())),
                _ => self.infer_type(left, env),
            },
            HirExpr::Member { object, property, .. } => {
                if let TypeAnnotation::Named(sname) = self.infer_type(object, env)? {
                    self.lookup_struct(&sname)?
                        .fields
                        .iter()
                        .find(|f| &f.name == property)
                        .map(|f| f.type_ann.clone())
                } else {
                    None
                }
            }
            HirExpr::Call { callee, .. } => match &**callee {
                HirExpr::VarRef(fname) => self.lookup_fn(fname).and_then(|f| f.return_type.clone()),
                HirExpr::Member { object, property, .. } => {
                    if let HirExpr::VarRef(sname) = &**object {
                        if let Some(st) = self.lookup_struct(sname) {
                            return st.methods.get(property).and_then(|m| m.return_type.clone());
                        }
                    }
                    if let TypeAnnotation::Named(sname) = self.infer_type(object, env)? {
                        self.lookup_struct(&sname)?
                            .methods
                            .get(property)
                            .and_then(|m| m.return_type.clone())
                    } else {
                        None
                    }
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn lookup_struct(&self, name: &str) -> Option<&HirStruct> {
        self.concrete_structs.get(name).or_else(|| self.inst_structs.get(name))
    }

    fn lookup_fn(&self, name: &str) -> Option<&HirFn> {
        self.concrete_fns.get(name).or_else(|| self.inst_fns.get(name))
    }
}

fn unify_type(
    type_params: &[String],
    pat: &TypeAnnotation,
    actual: &TypeAnnotation,
    out: &mut HashMap<String, TypeAnnotation>,
) {
    match (pat, actual) {
        (TypeAnnotation::Named(p), _) => {
            if type_params.iter().any(|tp| tp == p) {
                out.entry(p.clone()).or_insert_with(|| actual.clone());
            }
        }
        (TypeAnnotation::Generic { name: n1, args: a1 }, TypeAnnotation::Generic { name: n2, args: a2 })
            if n1 == n2 =>
        {
            for (x, y) in a1.iter().zip(a2.iter()) {
                unify_type(type_params, x, y, out);
            }
        }
        (TypeAnnotation::Ref { inner: i1 }, TypeAnnotation::Ref { inner: i2 })
        | (TypeAnnotation::Ptr { inner: i1 }, TypeAnnotation::Ptr { inner: i2 }) => {
            unify_type(type_params, i1, i2, out);
        }
        _ => {}
    }
}

pub(super) fn mangle_name(base: &str, args: &[TypeAnnotation]) -> String {
    let parts: Vec<String> = args.iter().map(type_key).collect();
    format!("{}__{}", base, parts.join("__"))
}

fn type_key(t: &TypeAnnotation) -> String {
    match t {
        TypeAnnotation::Named(s) => sanitize_ident(s),
        TypeAnnotation::Generic { name, args } if args.is_empty() => sanitize_ident(name),
        TypeAnnotation::Generic { name, args } => mangle_name(&sanitize_ident(name), args),
        TypeAnnotation::Ref { inner } => format!("ref_{}", type_key(inner)),
        TypeAnnotation::Ptr { inner } => format!("ptr_{}", type_key(inner)),
        TypeAnnotation::Dyn(inner) => format!("dyn_{}", type_key(inner)),
        _ => "anon".to_string(),
    }
}

fn sanitize_ident(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}
