//! HIR statement and expression rewriting during monomorphization.

use super::MonoCtx;
use crate::*;
use arca_ast::{Pattern, TypeAnnotation};
use std::collections::HashMap;

impl MonoCtx {
    pub(super) fn rewrite_fn(&mut self, f: &mut HirFn, subs: &HashMap<String, TypeAnnotation>) {
        let mut env = vec![HashMap::new()];
        for p in &f.params {
            env[0].insert(p.name.clone(), p.type_ann.clone());
        }
        self.rewrite_block(&mut f.body, subs, &mut env);
    }

    fn rewrite_block(
        &mut self,
        block: &mut HirBlock,
        subs: &HashMap<String, TypeAnnotation>,
        env: &mut Vec<HashMap<String, TypeAnnotation>>,
    ) {
        env.push(HashMap::new());
        for stmt in &mut block.statements {
            self.rewrite_stmt(stmt, subs, env);
        }
        if let Some(fe) = &mut block.final_expr {
            self.rewrite_expr(fe, subs, env);
        }
        env.pop();
    }

    fn rewrite_stmt(
        &mut self,
        stmt: &mut HirStmt,
        subs: &HashMap<String, TypeAnnotation>,
        env: &mut Vec<HashMap<String, TypeAnnotation>>,
    ) {
        match stmt {
            HirStmt::VarDecl { name, type_ann, init, .. } => {
                if let Some(t) = type_ann {
                    self.resolve_type(t, subs);
                }
                if let Some(e) = init {
                    self.rewrite_expr(e, subs, env);
                }
                let var_ty = type_ann
                    .clone()
                    .or_else(|| init.as_ref().and_then(|e| self.infer_type(e, env)));
                if let (Some(ty), Some(scope)) = (var_ty, env.last_mut()) {
                    scope.insert(name.clone(), ty);
                }
            }
            HirStmt::Destructure { init, .. }
            | HirStmt::ArrayDestructure { init, .. }
            | HirStmt::Assign { value: init, .. } => {
                self.rewrite_expr(init, subs, env);
            }
            HirStmt::Return(Some(e)) | HirStmt::Defer(e) | HirStmt::Expr(e) => {
                self.rewrite_expr(e, subs, env);
            }
            HirStmt::Return(None) | HirStmt::Break | HirStmt::Continue => {}
        }
    }

    fn rewrite_expr(
        &mut self,
        expr: &mut HirExpr,
        subs: &HashMap<String, TypeAnnotation>,
        env: &mut Vec<HashMap<String, TypeAnnotation>>,
    ) {
        match expr {
            HirExpr::Literal(_) | HirExpr::VarRef(_) => {}
            HirExpr::Binary { left, right, .. } => {
                self.rewrite_expr(left, subs, env);
                self.rewrite_expr(right, subs, env);
            }
            HirExpr::Unary { expr: inner, .. }
            | HirExpr::Cast { expr: inner, .. }
            | HirExpr::Borrow(inner)
            | HirExpr::Move(inner)
            | HirExpr::TryPropagate(inner)
            | HirExpr::Throw(inner) => self.rewrite_expr(inner, subs, env),
            HirExpr::Member { object, .. } => self.rewrite_expr(object, subs, env),
            HirExpr::Array(items) => items.iter_mut().for_each(|i| self.rewrite_expr(i, subs, env)),
            HirExpr::Template(parts) => {
                for p in parts {
                    if let HirTemplatePart::Expr(e) = p {
                        self.rewrite_expr(e, subs, env);
                    }
                }
            }
            HirExpr::If { cond, then_branch, else_branch } => {
                self.rewrite_expr(cond, subs, env);
                self.rewrite_block(then_branch, subs, env);
                if let Some(eb) = else_branch {
                    self.rewrite_expr(eb, subs, env);
                }
            }
            HirExpr::Match { value, arms } => {
                self.rewrite_expr(value, subs, env);
                for arm in arms {
                    env.push(HashMap::new());
                    bind_pattern(&arm.pattern, env);
                    if let Some(g) = &mut arm.guard {
                        self.rewrite_expr(g, subs, env);
                    }
                    self.rewrite_expr(&mut arm.body, subs, env);
                    env.pop();
                }
            }
            HirExpr::Block(b) | HirExpr::Comptime(b) | HirExpr::Spawn(b) | HirExpr::GroupBlock(b) | HirExpr::Loop(b) | HirExpr::Provide { body: b, .. } => {
                self.rewrite_block(b, subs, env);
            }
            HirExpr::TryBlock { body, catch_body, .. } => {
                self.rewrite_block(body, subs, env);
                if let Some(cb) = catch_body {
                    self.rewrite_block(cb, subs, env);
                }
            }
            HirExpr::Closure { params, body } => {
                env.push(HashMap::new());
                for p in params.iter_mut() {
                    self.resolve_type(&mut p.type_ann, subs);
                    if let Some(scope) = env.last_mut() {
                        scope.insert(p.name.clone(), p.type_ann.clone());
                    }
                }
                self.rewrite_expr(body, subs, env);
                env.pop();
            }
            HirExpr::ForLoop { init, cond, update, body } => {
                env.push(HashMap::new());
                if let Some(s) = init {
                    self.rewrite_stmt(s, subs, env);
                }
                if let Some(c) = cond {
                    self.rewrite_expr(c, subs, env);
                }
                if let Some(u) = update {
                    self.rewrite_stmt(u, subs, env);
                }
                self.rewrite_block(body, subs, env);
                env.pop();
            }
            HirExpr::ForIn { iterable, body, .. } => {
                self.rewrite_expr(iterable, subs, env);
                self.rewrite_block(body, subs, env);
            }
            HirExpr::StructInit { struct_name, type_args, fields } => {
                for (_, fexpr) in fields.iter_mut() {
                    self.rewrite_expr(fexpr, subs, env);
                }
                for a in type_args.iter_mut() {
                    self.resolve_type(a, subs);
                }
                if let Some(tpl) = self.struct_templates.get(struct_name).cloned() {
                    let resolved = if !type_args.is_empty() {
                        type_args.clone()
                    } else {
                        self.infer_struct_type_args(&tpl, fields, env)
                    };
                    if resolved.len() == tpl.type_params.len() {
                        *struct_name = self.request_struct(&tpl.name, &resolved);
                        type_args.clear();
                    }
                }
            }
            HirExpr::Call { callee, type_args, args, .. } => {
                self.rewrite_expr(callee, subs, env);
                for a in args.iter_mut() {
                    self.rewrite_expr(a, subs, env);
                }
                for ta in type_args.iter_mut() {
                    self.resolve_type(ta, subs);
                }
                if let HirExpr::VarRef(fname) = &mut **callee {
                    if let Some(tpl) = self.fn_templates.get(fname.as_str()).cloned() {
                        let resolved = if !type_args.is_empty() {
                            type_args.clone()
                        } else {
                            self.infer_param_type_args(&tpl.type_params, &tpl.params, args, env)
                        };
                        if resolved.len() == tpl.type_params.len() {
                            *fname = self.request_fn(&tpl.name, &resolved);
                            type_args.clear();
                        }
                    }
                } else if let HirExpr::Member { object, property, .. } = &mut **callee {
                    if let HirExpr::VarRef(sname) = &mut **object {
                        if let Some(tpl) = self.struct_templates.get(sname.as_str()).cloned() {
                            let resolved = if !type_args.is_empty() {
                                type_args.clone()
                            } else if let Some(m) = tpl.methods.get(property.as_str()) {
                                let params: Vec<ParamDef> =
                                    m.params.iter().filter(|p| p.name != "self").cloned().collect();
                                self.infer_param_type_args(&tpl.type_params, &params, args, env)
                            } else {
                                Vec::new()
                            };
                            if resolved.len() == tpl.type_params.len() {
                                *sname = self.request_struct(&tpl.name, &resolved);
                                type_args.clear();
                            }
                        }
                    }
                }
            }
        }
    }
}

fn bind_pattern(pat: &Pattern, _env: &mut [HashMap<String, TypeAnnotation>]) {
    let _ = pat;
}
