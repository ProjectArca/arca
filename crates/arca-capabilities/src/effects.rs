//! Compile-time effect propagation and `provide` service-binding checker (`needs` / `provide`).

use arca_diagnostics::Diagnostic;
use arca_hir::{HirBlock, HirExpr, HirProgram, HirStmt};
use std::collections::{HashMap, HashSet};

pub struct EffectChecker;

impl EffectChecker {
    /// Verify that any exported or explicitly effect-annotated function calling a callee
    /// with `needs { ... }` either declares those services in its own `needs` or wraps the
    /// call in a matching `provide { ... }` block.
    ///
    /// Arca v2: Private (non-`export`) functions without an explicit `needs` clause
    /// automatically infer their effective `needs` from their call graph (fixed-point),
    /// eliminating viral `needs { ... }` boilerplate on internal helpers while preserving
    /// strict compile-time auditing on every `export fn` boundary!
    pub fn check_program(hir: &HirProgram) -> Vec<Diagnostic> {
        let mut fn_needs: HashMap<String, HashSet<String>> = HashMap::new();
        for (name, f) in &hir.functions {
            fn_needs.insert(name.clone(), f.needs.iter().cloned().collect());
        }

        // Fixed-point inference for private functions that omitted `needs`.
        let mut changed = true;
        while changed {
            changed = false;
            for (name, f) in &hir.functions {
                if f.is_exported || !f.needs.is_empty() || name == "main" || name.starts_with("test_") {
                    continue;
                }
                let mut inferred = HashSet::new();
                let mut provided: Vec<String> = Vec::new();
                Self::collect_block_effects(&f.body, &fn_needs, &mut provided, &mut inferred);
                let entry = fn_needs.entry(name.clone()).or_default();
                for eff in inferred {
                    if entry.insert(eff) {
                        changed = true;
                    }
                }
            }
        }

        let mut diags = Vec::new();
        for (caller_name, caller_fn) in &hir.functions {
            if caller_name == "main" || caller_name.starts_with("test_") {
                continue;
            }
            // Private helpers without explicit `needs` inferred their effects above;
            // verify all `export fn` boundaries and any function with explicit `needs`.
            if !caller_fn.is_exported && caller_fn.needs.is_empty() {
                continue;
            }
            let mut active: Vec<String> = caller_fn.needs.clone();
            Self::check_block(caller_name, &caller_fn.body, &fn_needs, &mut active, &mut diags);
        }
        diags
    }

    fn collect_block_effects(
        block: &HirBlock,
        fn_needs: &HashMap<String, HashSet<String>>,
        provided: &mut Vec<String>,
        out: &mut HashSet<String>,
    ) {
        for stmt in &block.statements {
            match stmt {
                HirStmt::VarDecl { init: Some(e), .. } => Self::collect_expr_effects(e, fn_needs, provided, out),
                HirStmt::Destructure { init, .. } | HirStmt::ArrayDestructure { init, .. } => {
                    Self::collect_expr_effects(init, fn_needs, provided, out)
                }
                HirStmt::Return(Some(e)) | HirStmt::Defer(e) | HirStmt::Expr(e) => {
                    Self::collect_expr_effects(e, fn_needs, provided, out);
                }
                HirStmt::Assign { value, .. } => Self::collect_expr_effects(value, fn_needs, provided, out),
                _ => {}
            }
        }
        if let Some(final_e) = &block.final_expr {
            Self::collect_expr_effects(final_e, fn_needs, provided, out);
        }
    }

    fn collect_expr_effects(
        expr: &HirExpr,
        fn_needs: &HashMap<String, HashSet<String>>,
        provided: &mut Vec<String>,
        out: &mut HashSet<String>,
    ) {
        match expr {
            HirExpr::Provide { layers, body } => {
                let prev = provided.len();
                provided.extend(layers.iter().cloned());
                Self::collect_block_effects(body, fn_needs, provided, out);
                provided.truncate(prev);
            }
            HirExpr::Call { callee, args, .. } => {
                let resolved_name = Self::resolve_callee_name(callee);
                if let Some(callee_name) = resolved_name {
                    if let Some(req_set) = fn_needs.get(&callee_name) {
                        for svc in req_set {
                            if !Self::is_satisfied(svc, provided) {
                                out.insert(svc.clone());
                            }
                        }
                    }
                } else {
                    Self::collect_expr_effects(callee, fn_needs, provided, out);
                }
                for a in args {
                    Self::collect_expr_effects(a, fn_needs, provided, out);
                }
            }
            HirExpr::Binary { left, right, .. } => {
                Self::collect_expr_effects(left, fn_needs, provided, out);
                Self::collect_expr_effects(right, fn_needs, provided, out);
            }
            HirExpr::Unary { expr: e, .. }
            | HirExpr::Cast { expr: e, .. }
            | HirExpr::Member { object: e, .. }
            | HirExpr::Borrow(e)
            | HirExpr::Move(e)
            | HirExpr::TryPropagate(e)
            | HirExpr::Throw(e) => Self::collect_expr_effects(e, fn_needs, provided, out),
            HirExpr::Closure { body, .. } => Self::collect_expr_effects(body, fn_needs, provided, out),
            HirExpr::Block(b)
            | HirExpr::Comptime(b)
            | HirExpr::Spawn(b)
            | HirExpr::GroupBlock(b)
            | HirExpr::Loop(b) => Self::collect_block_effects(b, fn_needs, provided, out),
            HirExpr::If { cond, then_branch, else_branch } => {
                Self::collect_expr_effects(cond, fn_needs, provided, out);
                Self::collect_block_effects(then_branch, fn_needs, provided, out);
                if let Some(eb) = else_branch {
                    Self::collect_expr_effects(eb, fn_needs, provided, out);
                }
            }
            HirExpr::Array(items) => {
                for item in items { Self::collect_expr_effects(item, fn_needs, provided, out); }
            }
            HirExpr::StructInit { fields, .. } => {
                for (_, v) in fields { Self::collect_expr_effects(v, fn_needs, provided, out); }
            }
            HirExpr::Match { value, arms } => {
                Self::collect_expr_effects(value, fn_needs, provided, out);
                for arm in arms {
                    Self::collect_expr_effects(&arm.body, fn_needs, provided, out);
                }
            }
            _ => {}
        }
    }

    fn resolve_callee_name(callee: &HirExpr) -> Option<String> {
        match callee {
            HirExpr::VarRef(name) => Some(name.clone()),
            HirExpr::Member { object, property, .. } => {
                if let HirExpr::VarRef(ns) = object.as_ref() {
                    Some(format!("{}.{}", ns, property))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn is_satisfied(required: &str, active: &[String]) -> bool {
        let req_leaf = required.rsplit('.').next().unwrap_or(required);
        active.iter().any(|provided| {
            let prov_leaf = provided.rsplit('.').next().unwrap_or(provided);
            provided == required
                || prov_leaf == req_leaf
                || prov_leaf.ends_with(req_leaf) // e.g. `MemFs` satisfies `Fs`, `MockClock` satisfies `Clock`
        })
    }

    fn check_block(
        caller_name: &str,
        block: &HirBlock,
        fn_needs: &HashMap<String, HashSet<String>>,
        active: &mut Vec<String>,
        diags: &mut Vec<Diagnostic>,
    ) {
        for stmt in &block.statements {
            match stmt {
                HirStmt::VarDecl { init: Some(e), .. } => {
                    Self::check_expr(caller_name, e, fn_needs, active, diags);
                }
                HirStmt::Destructure { init, .. } | HirStmt::ArrayDestructure { init, .. } => {
                    Self::check_expr(caller_name, init, fn_needs, active, diags);
                }
                HirStmt::Return(Some(e)) | HirStmt::Defer(e) | HirStmt::Expr(e) => {
                    Self::check_expr(caller_name, e, fn_needs, active, diags);
                }
                HirStmt::Assign { value, .. } => {
                    Self::check_expr(caller_name, value, fn_needs, active, diags);
                }
                _ => {}
            }
        }
        if let Some(final_e) = &block.final_expr {
            Self::check_expr(caller_name, final_e, fn_needs, active, diags);
        }
    }

    fn check_expr(
        caller_name: &str,
        expr: &HirExpr,
        fn_needs: &HashMap<String, HashSet<String>>,
        active: &mut Vec<String>,
        diags: &mut Vec<Diagnostic>,
    ) {
        match expr {
            HirExpr::Provide { layers, body } => {
                let prev_len = active.len();
                active.extend(layers.iter().cloned());
                Self::check_block(caller_name, body, fn_needs, active, diags);
                active.truncate(prev_len);
            }
            HirExpr::Call { callee, args, .. } => {
                if let Some(callee_name) = Self::resolve_callee_name(callee) {
                    if let Some(req_set) = fn_needs.get(&callee_name) {
                        let mut missing: Vec<&str> = req_set
                            .iter()
                            .map(|s| s.as_str())
                            .filter(|svc| !Self::is_satisfied(svc, active))
                            .collect();
                        missing.sort();
                        if !missing.is_empty() {
                            diags.push(
                                Diagnostic::error(format!(
                                    "Function '{}' calls '{}' which needs {{ {} }}, but '{}' does not declare or provide those effects",
                                    caller_name,
                                    callee_name,
                                    missing.join(", "),
                                    caller_name
                                ))
                                .with_code("E0910")
                                .with_hint(format!(
                                    "Add `needs {{ {} }}` to '{}' or wrap the call in `provide {{ ... }}`",
                                    missing.join(", "),
                                    caller_name
                                )),
                            );
                        }
                    }
                } else {
                    Self::check_expr(caller_name, callee, fn_needs, active, diags);
                }
                for a in args {
                    Self::check_expr(caller_name, a, fn_needs, active, diags);
                }
            }
            HirExpr::Binary { left, right, .. } => {
                Self::check_expr(caller_name, left, fn_needs, active, diags);
                Self::check_expr(caller_name, right, fn_needs, active, diags);
            }
            HirExpr::Unary { expr: e, .. }
            | HirExpr::Cast { expr: e, .. }
            | HirExpr::Member { object: e, .. }
            | HirExpr::Borrow(e)
            | HirExpr::Move(e)
            | HirExpr::TryPropagate(e)
            | HirExpr::Throw(e) => Self::check_expr(caller_name, e, fn_needs, active, diags),
            HirExpr::Block(b)
            | HirExpr::Comptime(b)
            | HirExpr::Spawn(b)
            | HirExpr::GroupBlock(b)
            | HirExpr::Loop(b) => Self::check_block(caller_name, b, fn_needs, active, diags),
            HirExpr::If { cond, then_branch, else_branch } => {
                Self::check_expr(caller_name, cond, fn_needs, active, diags);
                Self::check_block(caller_name, then_branch, fn_needs, active, diags);
                if let Some(eb) = else_branch {
                    Self::check_expr(caller_name, eb, fn_needs, active, diags);
                }
            }
            HirExpr::Array(items) => {
                for item in items {
                    Self::check_expr(caller_name, item, fn_needs, active, diags);
                }
            }
            HirExpr::StructInit { fields, .. } => {
                for (_, v) in fields {
                    Self::check_expr(caller_name, v, fn_needs, active, diags);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arca_hir::HirFn;

    fn make_fn(name: &str, needs: Vec<&str>, body: HirBlock) -> HirFn {
        HirFn {
            name: name.to_string(),
            is_exported: true,
            type_params: vec![],
            params: vec![],
            param_defaults: vec![],
            return_type: None,
            throws_type: None,
            needs: needs.into_iter().map(|s| s.to_string()).collect(),
            body,
        }
    }

    #[test]
    fn rejects_calling_effectful_fn_from_pure_fn() {
        let mut functions = HashMap::new();
        functions.insert(
            "read_cfg".into(),
            make_fn("read_cfg", vec!["Fs"], HirBlock { statements: vec![], final_expr: None }),
        );
        functions.insert(
            "pure_caller".into(),
            make_fn(
                "pure_caller",
                vec![],
                HirBlock {
                    statements: vec![HirStmt::Expr(HirExpr::Call {
                        callee: Box::new(HirExpr::VarRef("read_cfg".into())),
                        type_args: vec![],
                        args: vec![],
                        arg_names: vec![],
                    })],
                    final_expr: None,
                },
            ),
        );
        let hir = HirProgram {
            structs: HashMap::new(),
            enums: HashMap::new(),
            enum_payloads: HashMap::new(),
            functions,
            consts: HashMap::new(),
            externs: vec![],
        };
        let diags = EffectChecker::check_program(&hir);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].code.as_deref(), Some("E0910"));
    }

    #[test]
    fn allows_calling_effectful_fn_when_caller_declares_needs() {
        let mut functions = HashMap::new();
        functions.insert(
            "read_cfg".into(),
            make_fn("read_cfg", vec!["Fs"], HirBlock { statements: vec![], final_expr: None }),
        );
        functions.insert(
            "effectful_caller".into(),
            make_fn(
                "effectful_caller",
                vec!["Fs"],
                HirBlock {
                    statements: vec![HirStmt::Expr(HirExpr::Call {
                        callee: Box::new(HirExpr::VarRef("read_cfg".into())),
                        type_args: vec![],
                        args: vec![],
                        arg_names: vec![],
                    })],
                    final_expr: None,
                },
            ),
        );
        let hir = HirProgram {
            structs: HashMap::new(),
            enums: HashMap::new(),
            enum_payloads: HashMap::new(),
            functions,
            consts: HashMap::new(),
            externs: vec![],
        };
        assert!(EffectChecker::check_program(&hir).is_empty());
    }

    #[test]
    fn allows_calling_effectful_fn_inside_provide_block() {
        let mut functions = HashMap::new();
        functions.insert(
            "read_cfg".into(),
            make_fn("read_cfg", vec!["Fs"], HirBlock { statements: vec![], final_expr: None }),
        );
        functions.insert(
            "tested_caller".into(),
            make_fn(
                "tested_caller",
                vec![],
                HirBlock {
                    statements: vec![HirStmt::Expr(HirExpr::Provide {
                        layers: vec!["std.sys.MemFs".into()],
                        body: HirBlock {
                            statements: vec![HirStmt::Expr(HirExpr::Call {
                                callee: Box::new(HirExpr::VarRef("read_cfg".into())),
                                type_args: vec![],
                                args: vec![],
                                arg_names: vec![],
                            })],
                            final_expr: None,
                        },
                    })],
                    final_expr: None,
                },
            ),
        );
        let hir = HirProgram {
            structs: HashMap::new(),
            enums: HashMap::new(),
            enum_payloads: HashMap::new(),
            functions,
            consts: HashMap::new(),
            externs: vec![],
        };
        assert!(EffectChecker::check_program(&hir).is_empty());
    }
}
