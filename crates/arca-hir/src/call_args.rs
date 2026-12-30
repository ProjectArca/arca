//! Named-argument reordering and default-parameter expansion pass (Arca v2).
//!
//! Runs on a merged `HirProgram` right before monomorphization so every downstream
//! pass (typechecker, borrowck, AIR, C99, Cranelift) sees canonical positional args
//! with zero runtime overhead!

use crate::*;
use std::collections::HashMap;

#[derive(Clone)]
struct ParamSpec {
    params: Vec<String>,
    defaults: HashMap<String, HirExpr>,
}

/// Resolve named call arguments (`foo(b: 2, a: 1)`) and fill omitted default parameters
/// across all functions and struct methods in `hir`. Also runs post-merge JSX desugaring
/// (AOT Tailwind `TwStyle` synthesis, children list building, and props-struct packing).
pub fn resolve_call_args(hir: &mut HirProgram) {
    crate::jsx_resolve::resolve_jsx_in_program(hir);
    let mut fn_specs: HashMap<String, ParamSpec> = HashMap::new();
    let mut fn_ret_structs: HashMap<String, String> = HashMap::new();
    for (name, f) in &hir.functions {
        fn_specs.insert(name.clone(), build_spec(f, false));
        if let Some(TypeAnnotation::Named(sn)) = &f.return_type {
            fn_ret_structs.insert(name.clone(), sn.clone());
        }
    }
    let mut method_specs: HashMap<String, ParamSpec> = HashMap::new();
    for (sname, s) in &hir.structs {
        for (mname, m) in &s.methods {
            let has_self = m.params.first().map_or(false, |p| p.name == "self");
            let full = format!("{}.{}", sname, mname);
            method_specs.insert(full.clone(), build_spec(m, has_self));
            if let Some(TypeAnnotation::Named(rn)) = &m.return_type {
                fn_ret_structs.insert(full, rn.clone());
            }
        }
    }

    for f in hir.functions.values_mut() {
        let mut var_structs: HashMap<String, String> = HashMap::new();
        for p in &f.params {
            if let TypeAnnotation::Named(sn) = &p.type_ann {
                var_structs.insert(p.name.clone(), sn.clone());
            }
        }
        resolve_block(&mut f.body, &fn_specs, &method_specs, &fn_ret_structs, &mut var_structs);
    }
    for (sname, s) in hir.structs.iter_mut() {
        for m in s.methods.values_mut() {
            let mut var_structs: HashMap<String, String> = HashMap::new();
            var_structs.insert("self".to_string(), sname.clone());
            for p in &m.params {
                if let TypeAnnotation::Named(sn) = &p.type_ann {
                    var_structs.insert(p.name.clone(), sn.clone());
                }
            }
            resolve_block(&mut m.body, &fn_specs, &method_specs, &fn_ret_structs, &mut var_structs);
        }
    }
}

fn build_spec(f: &HirFn, skip_self: bool) -> ParamSpec {
    let params: Vec<String> = f
        .params
        .iter()
        .skip(if skip_self { 1 } else { 0 })
        .map(|p| p.name.clone())
        .collect();
    let defaults: HashMap<String, HirExpr> = f.param_defaults.iter().cloned().collect();
    ParamSpec { params, defaults }
}

fn infer_struct_of_expr(
    e: &HirExpr,
    fn_ret_structs: &HashMap<String, String>,
    var_structs: &HashMap<String, String>,
) -> Option<String> {
    match e {
        HirExpr::VarRef(v) => var_structs.get(v).cloned(),
        HirExpr::StructInit { struct_name, .. } if !struct_name.is_empty() => Some(struct_name.clone()),
        HirExpr::Call { callee, .. } => match callee.as_ref() {
            HirExpr::VarRef(n) => fn_ret_structs.get(n).cloned(),
            HirExpr::Member { object, property, .. } => {
                if let HirExpr::VarRef(n) = object.as_ref() {
                    if let Some(st) = var_structs.get(n) {
                        fn_ret_structs.get(&format!("{}.{}", st, property)).cloned()
                    } else {
                        fn_ret_structs.get(&format!("{}.{}", n, property)).cloned()
                    }
                } else {
                    None
                }
            }
            _ => None,
        },
        _ => None,
    }
}

fn resolve_block(
    b: &mut HirBlock,
    fn_specs: &HashMap<String, ParamSpec>,
    method_specs: &HashMap<String, ParamSpec>,
    fn_ret_structs: &HashMap<String, String>,
    var_structs: &mut HashMap<String, String>,
) {
    for stmt in &mut b.statements {
        resolve_stmt(stmt, fn_specs, method_specs, fn_ret_structs, var_structs);
    }
    if let Some(fe) = &mut b.final_expr {
        resolve_expr(fe, fn_specs, method_specs, fn_ret_structs, var_structs);
    }
}

fn resolve_stmt(
    stmt: &mut HirStmt,
    fn_specs: &HashMap<String, ParamSpec>,
    method_specs: &HashMap<String, ParamSpec>,
    fn_ret_structs: &HashMap<String, String>,
    var_structs: &mut HashMap<String, String>,
) {
    match stmt {
        HirStmt::VarDecl { name, type_ann, init: Some(e), .. } => {
            resolve_expr(e, fn_specs, method_specs, fn_ret_structs, var_structs);
            if let Some(TypeAnnotation::Named(sn)) = type_ann {
                var_structs.insert(name.clone(), sn.clone());
            } else if let Some(sn) = infer_struct_of_expr(e, fn_ret_structs, var_structs) {
                var_structs.insert(name.clone(), sn);
            }
        }
        HirStmt::VarDecl { name, type_ann: Some(TypeAnnotation::Named(sn)), init: None, .. } => {
            var_structs.insert(name.clone(), sn.clone());
        }
        HirStmt::Return(Some(e))
        | HirStmt::Defer(e)
        | HirStmt::Expr(e) => resolve_expr(e, fn_specs, method_specs, fn_ret_structs, var_structs),
        HirStmt::Destructure { init: e, .. }
        | HirStmt::ArrayDestructure { init: e, .. }
        | HirStmt::Assign { value: e, .. } => resolve_expr(e, fn_specs, method_specs, fn_ret_structs, var_structs),
        _ => {}
    }
}

fn resolve_expr(
    expr: &mut HirExpr,
    fn_specs: &HashMap<String, ParamSpec>,
    method_specs: &HashMap<String, ParamSpec>,
    fn_ret_structs: &HashMap<String, String>,
    var_structs: &mut HashMap<String, String>,
) {
    match expr {
        HirExpr::Call { callee, args, arg_names, .. } => {
            resolve_expr(callee, fn_specs, method_specs, fn_ret_structs, var_structs);
            for a in args.iter_mut() {
                resolve_expr(a, fn_specs, method_specs, fn_ret_structs, var_structs);
            }
            let spec = match callee.as_ref() {
                HirExpr::VarRef(name) => fn_specs.get(name),
                HirExpr::Member { object, property, .. } => {
                    let direct = if let HirExpr::VarRef(n) = object.as_ref() {
                        var_structs
                            .get(n)
                            .and_then(|st| method_specs.get(&format!("{}.{}", st, property)))
                            .or_else(|| method_specs.get(&format!("{}.{}", n, property)))
                    } else {
                        infer_struct_of_expr(object, fn_ret_structs, var_structs)
                            .and_then(|st| method_specs.get(&format!("{}.{}", st, property)))
                    };
                    direct.or_else(|| {
                        // Fallback: match unique method suffix `.property` across structs
                        let suffix = format!(".{}", property);
                        let mut found: Option<&ParamSpec> = None;
                        for (k, v) in method_specs {
                            if k.ends_with(&suffix) {
                                if found.is_some() {
                                    return None;
                                }
                                found = Some(v);
                            }
                        }
                        found
                    })
                }
                _ => None,
            };
            if let Some(spec) = spec {
                let has_named = arg_names.iter().any(|n| n.is_some());
                let needs_defaults = args.len() < spec.params.len() && !spec.defaults.is_empty();
                if has_named || needs_defaults {
                    let mut slots: Vec<Option<HirExpr>> = vec![None; spec.params.len()];
                    let mut pos = 0usize;
                    let mut ok = true;
                    for (idx, val) in args.iter().enumerate() {
                        let name_opt = arg_names.get(idx).and_then(|o| o.as_ref());
                        if let Some(aname) = name_opt {
                            if let Some(pidx) = spec.params.iter().position(|p| p == aname) {
                                slots[pidx] = Some(val.clone());
                            } else if aname == "key" {
                                // React `key` prop is consumed by reconciliation if the component doesn't take `key`.
                            } else {
                                ok = false;
                            }
                        } else if pos < slots.len() {
                            slots[pos] = Some(val.clone());
                            pos += 1;
                        } else {
                            ok = false;
                        }
                    }
                    if ok {
                        let mut final_args = Vec::with_capacity(spec.params.len());
                        let mut complete = true;
                        for (i, slot) in slots.into_iter().enumerate() {
                            if let Some(v) = slot {
                                final_args.push(v);
                            } else if let Some(def) = spec.defaults.get(&spec.params[i]) {
                                final_args.push(def.clone());
                            } else {
                                complete = false;
                                break;
                            }
                        }
                        if complete {
                            *args = final_args;
                            arg_names.clear();
                        }
                    }
                }
            }
        }
        HirExpr::Binary { left, right, .. } => {
            resolve_expr(left, fn_specs, method_specs, fn_ret_structs, var_structs);
            resolve_expr(right, fn_specs, method_specs, fn_ret_structs, var_structs);
        }
        HirExpr::Unary { expr: e, .. }
        | HirExpr::Cast { expr: e, .. }
        | HirExpr::Member { object: e, .. }
        | HirExpr::Borrow(e)
        | HirExpr::Move(e)
        | HirExpr::TryPropagate(e)
        | HirExpr::Throw(e) => resolve_expr(e, fn_specs, method_specs, fn_ret_structs, var_structs),
        HirExpr::Closure { body, .. } => resolve_expr(body, fn_specs, method_specs, fn_ret_structs, var_structs),
        HirExpr::Block(b)
        | HirExpr::Comptime(b)
        | HirExpr::Spawn(b)
        | HirExpr::GroupBlock(b)
        | HirExpr::Loop(b)
        | HirExpr::Provide { body: b, .. } => resolve_block(b, fn_specs, method_specs, fn_ret_structs, var_structs),
        HirExpr::TryBlock { body, catch_body, .. } => {
            resolve_block(body, fn_specs, method_specs, fn_ret_structs, var_structs);
            if let Some(cb) = catch_body {
                resolve_block(cb, fn_specs, method_specs, fn_ret_structs, var_structs);
            }
        }
        HirExpr::If { cond, then_branch, else_branch } => {
            resolve_expr(cond, fn_specs, method_specs, fn_ret_structs, var_structs);
            resolve_block(then_branch, fn_specs, method_specs, fn_ret_structs, var_structs);
            if let Some(eb) = else_branch {
                resolve_expr(eb, fn_specs, method_specs, fn_ret_structs, var_structs);
            }
        }
        HirExpr::Match { value, arms } => {
            resolve_expr(value, fn_specs, method_specs, fn_ret_structs, var_structs);
            for arm in arms {
                if let Some(g) = &mut arm.guard {
                    resolve_expr(g, fn_specs, method_specs, fn_ret_structs, var_structs);
                }
                resolve_expr(&mut arm.body, fn_specs, method_specs, fn_ret_structs, var_structs);
            }
        }
        HirExpr::Array(items) => {
            for i in items { resolve_expr(i, fn_specs, method_specs, fn_ret_structs, var_structs); }
        }
        HirExpr::StructInit { fields, .. } => {
            for (_, v) in fields { resolve_expr(v, fn_specs, method_specs, fn_ret_structs, var_structs); }
        }
        HirExpr::Template(parts) => {
            for p in parts {
                if let HirTemplatePart::Expr(e) = p { resolve_expr(e, fn_specs, method_specs, fn_ret_structs, var_structs); }
            }
        }
        HirExpr::ForLoop { init, cond, update, body } => {
            if let Some(s) = init { resolve_stmt(s, fn_specs, method_specs, fn_ret_structs, var_structs); }
            if let Some(c) = cond { resolve_expr(c, fn_specs, method_specs, fn_ret_structs, var_structs); }
            if let Some(u) = update { resolve_stmt(u, fn_specs, method_specs, fn_ret_structs, var_structs); }
            resolve_block(body, fn_specs, method_specs, fn_ret_structs, var_structs);
        }
        HirExpr::ForIn { iterable, body, .. } => {
            resolve_expr(iterable, fn_specs, method_specs, fn_ret_structs, var_structs);
            resolve_block(body, fn_specs, method_specs, fn_ret_structs, var_structs);
        }
        HirExpr::Literal(_) | HirExpr::VarRef(_) => {}
    }
}
