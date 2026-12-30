//! Post-merge JSX resolution pass (runs inside `resolve_call_args`).
//!
//! With the full merged `HirProgram` visible, this pass:
//! 1. Compiles static `className="..."` strings AOT into `TwStyle` `StructInit` literals.
//! 2. Lowers `__jsx_children(...)` into either `Template` text (for `text`/`label` components)
//!    or `el_list_new()` + `el_list_push` / `el_list_extend` / `el_text` blocks.
//! 3. Packs named JSX attributes into props structs for `fn Card({ ... }: CardProps)` components.
//! 4. Resolves `__arca_jsx_empty()` to `pkg/react`'s `el_empty()`.

use crate::tw_compile::compile_tw_classes;
use crate::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Default)]
pub(crate) struct ReactRuntimeSyms {
    pub(crate) el_empty: Option<String>,
    pub(crate) el_text: Option<String>,
    pub(crate) el_list_new: Option<String>,
    pub(crate) el_list_push: Option<String>,
    pub(crate) el_list_extend: Option<String>,
    pub(crate) el_list_extend_handle: Option<String>,
    pub(crate) tw_struct: Option<String>,
    pub(crate) fragment_fn: Option<String>,
}

fn find_symbol<'a>(names: impl Iterator<Item = &'a String>, base: &str) -> Option<String> {
    let suffix = format!("_{}", base);
    let mut exact = None;
    let mut mangled = None;
    for n in names {
        if n == base {
            exact = Some(n.clone());
        } else if n.ends_with(&suffix) && (n.starts_with("arca_m") || n.starts_with('m')) {
            mangled = Some(n.clone());
        }
    }
    exact.or(mangled)
}

pub(crate) fn discover_react_syms(hir: &HirProgram) -> ReactRuntimeSyms {
    ReactRuntimeSyms {
        el_empty: find_symbol(hir.functions.keys(), "el_empty"),
        el_text: find_symbol(hir.functions.keys(), "el_text"),
        el_list_new: find_symbol(hir.functions.keys(), "el_list_new"),
        el_list_push: find_symbol(hir.functions.keys(), "el_list_push"),
        el_list_extend: find_symbol(hir.functions.keys(), "el_list_extend"),
        el_list_extend_handle: find_symbol(hir.functions.keys(), "el_list_extend_handle"),
        tw_struct: find_symbol(hir.structs.keys(), "TwStyle"),
        fragment_fn: find_symbol(hir.functions.keys(), "Fragment"),
    }
}

/// Information about a callable's parameter names & types (for JSX desugaring).
#[derive(Clone)]
pub(crate) struct JsxCallTarget {
    pub(crate) params: Vec<(String, TypeAnnotation)>,
    pub(crate) single_props_struct: Option<String>,
}

pub(crate) fn collect_jsx_targets(hir: &HirProgram) -> HashMap<String, JsxCallTarget> {
    let mut map = HashMap::new();
    for (name, f) in &hir.functions {
        let params: Vec<(String, TypeAnnotation)> = f
            .params
            .iter()
            .map(|p| (p.name.clone(), p.type_ann.clone()))
            .collect();
        let single_props_struct = if params.len() == 1 {
            match &params[0].1 {
                TypeAnnotation::Named(sn) if hir.structs.contains_key(sn) => Some(sn.clone()),
                _ => None,
            }
        } else {
            None
        };
        map.insert(name.clone(), JsxCallTarget { params, single_props_struct });
    }
    for (sname, s) in &hir.structs {
        for (mname, m) in &s.methods {
            let skip = if m.params.first().map_or(false, |p| p.name == "self") { 1 } else { 0 };
            let params: Vec<(String, TypeAnnotation)> = m
                .params
                .iter()
                .skip(skip)
                .map(|p| (p.name.clone(), p.type_ann.clone()))
                .collect();
            let single_props_struct = if params.len() == 1 {
                match &params[0].1 {
                    TypeAnnotation::Named(sn) if hir.structs.contains_key(sn) => Some(sn.clone()),
                    _ => None,
                }
            } else {
                None
            };
            map.insert(format!("{}.{}", sname, mname), JsxCallTarget { params, single_props_struct });
        }
    }
    map
}

fn collect_el_list_fns(hir: &HirProgram) -> HashSet<String> {
    let mut fns = HashSet::new();
    for (name, f) in &hir.functions {
        if name == "el_list_new" || name.ends_with("_el_list_new") {
            fns.insert(name.clone());
            continue;
        }
        let returns_i64 = matches!(
            &f.return_type,
            Some(TypeAnnotation::Named(tn)) if tn == "i64"
        );
        if !returns_i64 {
            continue;
        }
        let mut local_lists = HashSet::new();
        for p in &f.params {
            if p.name == "children" {
                local_lists.insert(p.name.clone());
            }
        }
        for stmt in &f.body.statements {
            if let HirStmt::VarDecl { name: vn, init: Some(HirExpr::Call { callee, .. }), .. } = stmt {
                if let HirExpr::VarRef(cn) = callee.as_ref() {
                    if cn == "el_list_new" || cn.ends_with("_el_list_new") {
                        local_lists.insert(vn.clone());
                    }
                }
            }
        }
        let returns_local = |e: &HirExpr| -> bool {
            match e {
                HirExpr::VarRef(vn) => local_lists.contains(vn),
                HirExpr::Call { callee, .. } => matches!(
                    callee.as_ref(),
                    HirExpr::VarRef(cn) if cn == "el_list_new" || cn.ends_with("_el_list_new")
                ),
                _ => false,
            }
        };
        let mut is_list_fn = f.body.final_expr.as_deref().map_or(false, returns_local);
        if !is_list_fn {
            for stmt in &f.body.statements {
                if let HirStmt::Return(Some(re)) = stmt {
                    if returns_local(re) {
                        is_list_fn = true;
                        break;
                    }
                }
            }
        }
        if is_list_fn {
            fns.insert(name.clone());
        }
    }
    fns
}

pub(crate) fn resolve_jsx_in_program(hir: &mut HirProgram) {
    let syms = discover_react_syms(hir);
    let targets = collect_jsx_targets(hir);
    let el_list_fns = collect_el_list_fns(hir);
    let struct_defs: HashMap<String, Vec<(String, TypeAnnotation)>> = hir
        .structs
        .iter()
        .map(|(k, s)| (k.clone(), s.fields.iter().map(|f| (f.name.clone(), f.type_ann.clone())).collect()))
        .collect();
    let fn_ret_types: HashMap<String, Option<TypeAnnotation>> = hir
        .functions
        .iter()
        .map(|(k, f)| (k.clone(), f.return_type.clone()))
        .collect();

    let mut counter = 0usize;
    for f in hir.functions.values_mut() {
        let mut var_types: HashMap<String, TypeAnnotation> = HashMap::new();
        let mut el_list_vars: HashSet<String> = HashSet::new();
        for p in &f.params {
            if p.name == "children" && matches!(&p.type_ann, TypeAnnotation::Named(tn) if tn == "i64") {
                el_list_vars.insert(p.name.clone());
            }
            var_types.insert(p.name.clone(), p.type_ann.clone());
        }
        jsx_block(&mut f.body, &syms, &targets, &struct_defs, &fn_ret_types, &el_list_fns, &mut var_types, &mut el_list_vars, &mut counter);
    }
    for (sname, s) in hir.structs.iter_mut() {
        for m in s.methods.values_mut() {
            let mut var_types: HashMap<String, TypeAnnotation> = HashMap::new();
            let mut el_list_vars: HashSet<String> = HashSet::new();
            var_types.insert("self".into(), TypeAnnotation::Named(sname.clone()));
            for p in &m.params {
                if p.name == "children" && matches!(&p.type_ann, TypeAnnotation::Named(tn) if tn == "i64") {
                    el_list_vars.insert(p.name.clone());
                }
                var_types.insert(p.name.clone(), p.type_ann.clone());
            }
            jsx_block(&mut m.body, &syms, &targets, &struct_defs, &fn_ret_types, &el_list_fns, &mut var_types, &mut el_list_vars, &mut counter);
        }
    }
}

fn jsx_block(
    b: &mut HirBlock,
    syms: &ReactRuntimeSyms,
    targets: &HashMap<String, JsxCallTarget>,
    struct_defs: &HashMap<String, Vec<(String, TypeAnnotation)>>,
    fn_ret_types: &HashMap<String, Option<TypeAnnotation>>,
    el_list_fns: &HashSet<String>,
    var_types: &mut HashMap<String, TypeAnnotation>,
    el_list_vars: &mut HashSet<String>,
    counter: &mut usize,
) {
    for stmt in &mut b.statements {
        match stmt {
            HirStmt::VarDecl { name, type_ann, init, .. } => {
                if let Some(e) = init {
                    jsx_expr(e, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
                    if is_el_list_handle_expr(e, el_list_vars, el_list_fns) {
                        el_list_vars.insert(name.clone());
                    }
                }
                if let Some(ta) = type_ann {
                    var_types.insert(name.clone(), ta.clone());
                }
            }
            HirStmt::Destructure { init, .. }
            | HirStmt::ArrayDestructure { init, .. }
            | HirStmt::Assign { value: init, .. } => {
                jsx_expr(init, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            }
            HirStmt::Return(Some(e)) | HirStmt::Defer(e) | HirStmt::Expr(e) => {
                jsx_expr(e, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            }
            _ => {}
        }
    }
    if let Some(fe) = &mut b.final_expr {
        jsx_expr(fe, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
    }
}

fn jsx_expr(
    expr: &mut HirExpr,
    syms: &ReactRuntimeSyms,
    targets: &HashMap<String, JsxCallTarget>,
    struct_defs: &HashMap<String, Vec<(String, TypeAnnotation)>>,
    fn_ret_types: &HashMap<String, Option<TypeAnnotation>>,
    el_list_fns: &HashSet<String>,
    var_types: &mut HashMap<String, TypeAnnotation>,
    el_list_vars: &mut HashSet<String>,
    counter: &mut usize,
) {
    match expr {
        HirExpr::Call { callee, args, arg_names, .. } => {
            // 1. Replace `__arca_jsx_empty()` with resolved `el_empty()`
            if let HirExpr::VarRef(n) = callee.as_ref() {
                if n == "__arca_jsx_empty" {
                    if let Some(efn) = &syms.el_empty {
                        *callee = Box::new(HirExpr::VarRef(efn.clone()));
                    } else {
                        *expr = HirExpr::Literal(LiteralKind::Int(0));
                    }
                    return;
                }
                if n == "Fragment" && !targets.contains_key("Fragment") {
                    if let Some(ffn) = &syms.fragment_fn {
                        *callee = Box::new(HirExpr::VarRef(ffn.clone()));
                    }
                }
            }

            // Recurse into callee & args first
            jsx_expr(callee, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            for a in args.iter_mut() {
                jsx_expr(a, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            }

            // Determine target signature
            let target_key = match callee.as_ref() {
                HirExpr::VarRef(n) => Some(n.clone()),
                HirExpr::Member { object, property, .. } => {
                    if let HirExpr::VarRef(obj_name) = object.as_ref() {
                        if let Some(TypeAnnotation::Named(sn)) = var_types.get(obj_name) {
                            Some(format!("{}.{}", sn, property))
                        } else {
                            Some(format!("{}.{}", obj_name, property))
                        }
                    } else {
                        None
                    }
                }
                _ => None,
            };

            let target = target_key.as_ref().and_then(|k| targets.get(k));

            // 2. AOT Tailwind compilation: static `className="..."` -> `tw: TwStyle { ... }`
            let target_accepts_tw = target.map_or(false, |t| {
                t.params.iter().any(|(pn, _)| pn == "tw")
                    || t.single_props_struct.as_ref().map_or(false, |sn| {
                        struct_defs.get(sn).map_or(false, |fs| fs.iter().any(|(fn_, _)| fn_ == "tw"))
                    })
            });
            if target_accepts_tw {
                if let Some(tw_struct) = &syms.tw_struct {
                    let has_explicit_tw = arg_names.iter().any(|n| n.as_deref() == Some("tw"));
                    if !has_explicit_tw {
                        if let Some(ci) = arg_names.iter().position(|n| n.as_deref() == Some("className")) {
                            if let Some(HirExpr::Literal(LiteralKind::String(raw_cls))) = args.get(ci).cloned() {
                                let compiled = compile_tw_classes(&raw_cls);
                                args.push(compiled.to_hir_struct_init(tw_struct));
                                arg_names.push(Some("tw".to_string()));
                                // Clear static className so runtime parser is completely bypassed
                                args[ci] = HirExpr::Literal(LiteralKind::String(String::new()));
                            }
                        }
                    }
                }
            }

            // 3. Lower `__jsx_children(...)`
            if let Some(chi) = arg_names.iter().position(|n| n.as_deref() == Some("__jsx_children")) {
                let raw_ch = args.remove(chi);
                arg_names.remove(chi);
                let child_exprs = match raw_ch {
                    HirExpr::Call { args: ca, .. } => ca,
                    other => vec![other],
                };
                let (has_children, has_text, has_label) = match target {
                    Some(t) => {
                        let check = |field: &str| {
                            t.params.iter().any(|(pn, _)| pn == field)
                                || t.single_props_struct.as_ref().map_or(false, |sn| {
                                    struct_defs.get(sn).map_or(false, |fs| fs.iter().any(|(fn_, _)| fn_ == field))
                                })
                        };
                        (check("children"), check("text"), check("label"))
                    }
                    None => (true, false, false),
                };
                let all_text_like = child_exprs.iter().all(|c| {
                    !is_element_expr(c, fn_ret_types, var_types)
                        && !is_list_expr(c)
                        && !is_el_list_handle_expr(c, el_list_vars, el_list_fns)
                });
                let has_explicit_text = arg_names.iter().any(|n| n.as_deref() == Some("text"));
                let has_explicit_label = arg_names.iter().any(|n| n.as_deref() == Some("label"));

                if (!has_children || all_text_like) && has_text && !has_explicit_text {
                    args.push(children_to_string_expr(child_exprs));
                    arg_names.push(Some("text".to_string()));
                } else if (!has_children || all_text_like) && has_label && !has_explicit_label {
                    args.push(children_to_string_expr(child_exprs));
                    arg_names.push(Some("label".to_string()));
                } else if has_children {
                    let mut ch_expr = children_to_list_expr(child_exprs, syms, fn_ret_types, var_types, el_list_vars, el_list_fns, counter);
                    // For `<Ctx.Provider value={v}>children</Ctx.Provider>`, push `value` onto `Ctx`'s
                    // context stack BEFORE evaluating `children` and pop right after so `useContext(Ctx)`
                    // inside children observes the provided value!
                    if let HirExpr::Member { object, property, .. } = callee.as_ref() {
                        if property == "Provider" {
                            if let Some(vi) = arg_names.iter().position(|n| n.as_deref() == Some("value")) {
                                let val_expr = args[vi].clone();
                                let tmp_ch = format!("__ctx_ch_{}", *counter);
                                *counter += 1;
                                ch_expr = HirExpr::Block(HirBlock {
                                    statements: vec![
                                        HirStmt::Expr(HirExpr::Call {
                                            callee: Box::new(HirExpr::Member {
                                                object: object.clone(),
                                                property: "push_value".to_string(),
                                                is_optional: false,
                                            }),
                                            type_args: Vec::new(),
                                            args: vec![val_expr],
                                            arg_names: Vec::new(),
                                        }),
                                        HirStmt::VarDecl {
                                            is_const: false,
                                            is_mut: false,
                                            name: tmp_ch.clone(),
                                            type_ann: None,
                                            init: Some(ch_expr),
                                        },
                                        HirStmt::Expr(HirExpr::Call {
                                            callee: Box::new(HirExpr::Member {
                                                object: object.clone(),
                                                property: "pop_value".to_string(),
                                                is_optional: false,
                                            }),
                                            type_args: Vec::new(),
                                            args: Vec::new(),
                                            arg_names: Vec::new(),
                                        }),
                                    ],
                                    final_expr: Some(Box::new(HirExpr::VarRef(tmp_ch))),
                                });
                            }
                        }
                    }
                    args.push(ch_expr);
                    arg_names.push(Some("children".to_string()));
                } else if !child_exprs.is_empty() {
                    args.push(children_to_string_expr(child_exprs));
                    arg_names.push(Some("children".to_string()));
                }
            }

            // 4. Props-Struct Packing for `fn Comp({ a, b }: CompProps)` or `fn Comp(props: CompProps)`
            if let Some(t) = target {
                if let Some(props_struct) = &t.single_props_struct {
                    let has_named = arg_names.iter().any(|n| n.is_some());
                    let single_matches_param = arg_names.len() == 1
                        && arg_names[0].as_deref() == Some(t.params[0].0.as_str());
                    if has_named && !single_matches_param {
                        if let Some(sfields) = struct_defs.get(props_struct) {
                            let mut spread_expr: Option<HirExpr> = None;
                            let mut named_map: HashMap<String, HirExpr> = HashMap::new();
                            for (a, nm) in args.drain(..).zip(arg_names.drain(..)) {
                                if let Some(k) = nm {
                                    if k == "__jsx_spread" {
                                        spread_expr = Some(a);
                                    } else {
                                        named_map.insert(k, a);
                                    }
                                }
                            }
                            let mut packed_fields = Vec::with_capacity(sfields.len());
                            for (fname, fty) in sfields {
                                let fval = if let Some(v) = named_map.remove(fname) {
                                    v
                                } else if let Some(sp) = &spread_expr {
                                    HirExpr::Member {
                                        object: Box::new(sp.clone()),
                                        property: fname.clone(),
                                        is_optional: false,
                                    }
                                } else {
                                    default_value_for_type(fty, syms, struct_defs)
                                };
                                packed_fields.push((fname.clone(), fval));
                            }
                            args.push(HirExpr::StructInit {
                                struct_name: props_struct.clone(),
                                type_args: Vec::new(),
                                fields: packed_fields,
                            });
                            arg_names.push(None);
                        }
                    }
                }
            }
        }
        HirExpr::Binary { left, right, .. } => {
            jsx_expr(left, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            jsx_expr(right, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
        }
        HirExpr::Unary { expr: e, .. }
        | HirExpr::Cast { expr: e, .. }
        | HirExpr::Borrow(e)
        | HirExpr::Move(e)
        | HirExpr::TryPropagate(e)
        | HirExpr::Throw(e) => jsx_expr(e, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter),
        HirExpr::Member { object, .. } => {
            jsx_expr(object, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
        }
        HirExpr::StructInit { fields, .. } => {
            for (_, f) in fields {
                jsx_expr(f, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            }
        }
        HirExpr::Array(es) => {
            for e in es {
                jsx_expr(e, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            }
        }
        HirExpr::Template(parts) => {
            for p in parts {
                if let HirTemplatePart::Expr(e) = p {
                    jsx_expr(e, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
                }
            }
        }
        HirExpr::If { cond, then_branch, else_branch } => {
            jsx_expr(cond, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            jsx_block(then_branch, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            if let Some(eb) = else_branch {
                jsx_expr(eb, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            }
        }
        HirExpr::Match { value, arms } => {
            jsx_expr(value, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            for arm in arms {
                if let Some(g) = &mut arm.guard {
                    jsx_expr(g, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
                }
                jsx_expr(&mut arm.body, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            }
        }
        HirExpr::Block(b)
        | HirExpr::Loop(b)
        | HirExpr::Comptime(b)
        | HirExpr::GroupBlock(b)
        | HirExpr::Provide { body: b, .. }
        | HirExpr::Spawn(b) => jsx_block(b, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter),
        HirExpr::TryBlock { body, catch_body, .. } => {
            jsx_block(body, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            if let Some(cb) = catch_body {
                jsx_block(cb, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            }
        }
        HirExpr::Closure { body, .. } => {
            jsx_expr(body, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
        }
        HirExpr::ForLoop { init, cond, update, body } => {
            if let Some(s) = init {
                let mut tmp = HirBlock { statements: vec![(**s).clone()], final_expr: None };
                jsx_block(&mut tmp, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
                if let Some(ns) = tmp.statements.into_iter().next() {
                    **s = ns;
                }
            }
            if let Some(c) = cond {
                jsx_expr(c, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            }
            if let Some(u) = update {
                let mut tmp = HirBlock { statements: vec![(**u).clone()], final_expr: None };
                jsx_block(&mut tmp, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
                if let Some(ns) = tmp.statements.into_iter().next() {
                    **u = ns;
                }
            }
            jsx_block(body, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
        }
        HirExpr::ForIn { iterable, body, .. } => {
            jsx_expr(iterable, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
            jsx_block(body, syms, targets, struct_defs, fn_ret_types, el_list_fns, var_types, el_list_vars, counter);
        }
        HirExpr::Literal(_) | HirExpr::VarRef(_) => {}
    }
}

fn is_el_list_handle_expr(
    e: &HirExpr,
    el_list_vars: &HashSet<String>,
    el_list_fns: &HashSet<String>,
) -> bool {
    match e {
        HirExpr::VarRef(n) => el_list_vars.contains(n),
        HirExpr::Call { callee, .. } => match callee.as_ref() {
            HirExpr::VarRef(n) => {
                n == "el_list_new" || n.ends_with("_el_list_new") || el_list_fns.contains(n)
            }
            _ => false,
        },
        _ => false,
    }
}

fn is_element_expr(
    e: &HirExpr,
    fn_ret_types: &HashMap<String, Option<TypeAnnotation>>,
    var_types: &HashMap<String, TypeAnnotation>,
) -> bool {
    match e {
        HirExpr::VarRef(n) => matches!(
            var_types.get(n),
            Some(TypeAnnotation::Named(tn)) if tn == "Element" || tn.ends_with("_Element")
        ),
        HirExpr::Call { callee, .. } => match callee.as_ref() {
            HirExpr::VarRef(n) => {
                if let Some(Some(TypeAnnotation::Named(rt))) = fn_ret_types.get(n) {
                    rt == "Element" || rt.ends_with("_Element")
                } else {
                    n.chars().next().map_or(false, |c| c.is_uppercase())
                }
            }
            HirExpr::Member { property, .. } => {
                property == "Provider" || property == "map" || property == "map_indexed"
            }
            _ => false,
        },
        HirExpr::If { then_branch, .. } => then_branch
            .final_expr
            .as_deref()
            .map_or(false, |fe| is_element_expr(fe, fn_ret_types, var_types)),
        HirExpr::ForIn { .. } => true,
        _ => false,
    }
}

fn is_list_expr(e: &HirExpr) -> bool {
    match e {
        HirExpr::Call { callee, .. } => match callee.as_ref() {
            HirExpr::Member { property, .. } => matches!(property.as_str(), "map" | "map_indexed" | "filter"),
            HirExpr::VarRef(n) => n.ends_with("el_list_new"),
            _ => false,
        },
        _ => false,
    }
}

fn children_to_string_expr(children: Vec<HirExpr>) -> HirExpr {
    if children.len() == 1 {
        if let HirExpr::Literal(LiteralKind::String(_)) = &children[0] {
            return children.into_iter().next().unwrap();
        }
    }
    let mut parts = Vec::with_capacity(children.len());
    for c in children {
        match c {
            HirExpr::Literal(LiteralKind::String(s)) => parts.push(HirTemplatePart::Lit(s)),
            other => parts.push(HirTemplatePart::Expr(other)),
        }
    }
    HirExpr::Template(parts)
}

fn children_to_list_expr(
    children: Vec<HirExpr>,
    syms: &ReactRuntimeSyms,
    fn_ret_types: &HashMap<String, Option<TypeAnnotation>>,
    var_types: &HashMap<String, TypeAnnotation>,
    el_list_vars: &HashSet<String>,
    el_list_fns: &HashSet<String>,
    counter: &mut usize,
) -> HirExpr {
    let Some(list_new) = &syms.el_list_new else {
        return HirExpr::Array(children);
    };
    let list_push = syms.el_list_push.clone().unwrap_or_else(|| "el_list_push".into());
    let list_extend = syms.el_list_extend.clone().unwrap_or_else(|| "el_list_extend".into());
    let list_extend_handle = syms.el_list_extend_handle.clone().unwrap_or_else(|| "el_list_extend_handle".into());
    let el_text = syms.el_text.clone().unwrap_or_else(|| "el_text".into());

    let var_name = format!("__jsx_ch_{}", *counter);
    *counter += 1;

    let mut stmts = vec![HirStmt::VarDecl {
        is_const: false,
        is_mut: false,
        name: var_name.clone(),
        type_ann: None,
        init: Some(HirExpr::Call {
            callee: Box::new(HirExpr::VarRef(list_new.clone())),
            type_args: Vec::new(),
            args: Vec::new(),
            arg_names: Vec::new(),
        }),
    }];

    for child in children {
        match child {
            HirExpr::ForIn { index_var, item_var, iterable, mut body } => {
                // Convert `{for x in xs { <Tag /> }}` into loop pushing each element into `__jsx_ch`
                if let Some(fe) = body.final_expr.take() {
                    body.statements.push(HirStmt::Expr(HirExpr::Call {
                        callee: Box::new(HirExpr::VarRef(list_push.clone())),
                        type_args: Vec::new(),
                        args: vec![HirExpr::VarRef(var_name.clone()), *fe],
                        arg_names: Vec::new(),
                    }));
                }
                stmts.push(HirStmt::Expr(HirExpr::ForIn {
                    index_var,
                    item_var,
                    iterable,
                    body,
                }));
            }
            HirExpr::Literal(LiteralKind::String(s)) => {
                let text_el = HirExpr::Call {
                    callee: Box::new(HirExpr::VarRef(el_text.clone())),
                    type_args: Vec::new(),
                    args: vec![HirExpr::Literal(LiteralKind::String(s))],
                    arg_names: Vec::new(),
                };
                stmts.push(HirStmt::Expr(HirExpr::Call {
                    callee: Box::new(HirExpr::VarRef(list_push.clone())),
                    type_args: Vec::new(),
                    args: vec![HirExpr::VarRef(var_name.clone()), text_el],
                    arg_names: Vec::new(),
                }));
            }
            other if is_el_list_handle_expr(&other, el_list_vars, el_list_fns) => {
                stmts.push(HirStmt::Expr(HirExpr::Call {
                    callee: Box::new(HirExpr::VarRef(list_extend_handle.clone())),
                    type_args: Vec::new(),
                    args: vec![HirExpr::VarRef(var_name.clone()), other],
                    arg_names: Vec::new(),
                }));
            }
            other if is_list_expr(&other) => {
                stmts.push(HirStmt::Expr(HirExpr::Call {
                    callee: Box::new(HirExpr::VarRef(list_extend.clone())),
                    type_args: Vec::new(),
                    args: vec![HirExpr::VarRef(var_name.clone()), other],
                    arg_names: Vec::new(),
                }));
            }
            other if !is_element_expr(&other, fn_ret_types, var_types) => {
                // Non-Element expression inside container (e.g. `<Row>{count}</Row>`): convert via Template + el_text
                let str_val = HirExpr::Template(vec![HirTemplatePart::Expr(other)]);
                let text_el = HirExpr::Call {
                    callee: Box::new(HirExpr::VarRef(el_text.clone())),
                    type_args: Vec::new(),
                    args: vec![str_val],
                    arg_names: Vec::new(),
                };
                stmts.push(HirStmt::Expr(HirExpr::Call {
                    callee: Box::new(HirExpr::VarRef(list_push.clone())),
                    type_args: Vec::new(),
                    args: vec![HirExpr::VarRef(var_name.clone()), text_el],
                    arg_names: Vec::new(),
                }));
            }
            other => {
                stmts.push(HirStmt::Expr(HirExpr::Call {
                    callee: Box::new(HirExpr::VarRef(list_push.clone())),
                    type_args: Vec::new(),
                    args: vec![HirExpr::VarRef(var_name.clone()), other],
                    arg_names: Vec::new(),
                }));
            }
        }
    }

    HirExpr::Block(HirBlock {
        statements: stmts,
        final_expr: Some(Box::new(HirExpr::VarRef(var_name))),
    })
}

fn default_value_for_type(
    ty: &TypeAnnotation,
    syms: &ReactRuntimeSyms,
    struct_defs: &HashMap<String, Vec<(String, TypeAnnotation)>>,
) -> HirExpr {
    match ty {
        TypeAnnotation::Named(n) => match n.as_str() {
            "string" | "str" => HirExpr::Literal(LiteralKind::String(String::new())),
            "bool" => HirExpr::Literal(LiteralKind::Bool(false)),
            "f32" | "f64" => HirExpr::Literal(LiteralKind::Float(0.0)),
            "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" => {
                HirExpr::Literal(LiteralKind::Int(0))
            }
            _ => {
                if syms.tw_struct.as_deref() == Some(n.as_str()) {
                    return crate::tw_compile::CompiledTw::default().to_hir_struct_init(n);
                }
                if let Some(fields) = struct_defs.get(n) {
                    let inits = fields
                        .iter()
                        .map(|(fn_, ft)| (fn_.clone(), default_value_for_type(ft, syms, struct_defs)))
                        .collect();
                    return HirExpr::StructInit {
                        struct_name: n.clone(),
                        type_args: Vec::new(),
                        fields: inits,
                    };
                }
                HirExpr::Literal(LiteralKind::Int(0))
            }
        },
        _ => HirExpr::Literal(LiteralKind::Int(0)),
    }
}
