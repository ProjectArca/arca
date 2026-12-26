//! Compile-time effect propagation checker (`needs { Service }`).

use arca_diagnostics::Diagnostic;
use arca_hir::{HirBlock, HirExpr, HirProgram, HirStmt};
use std::collections::{HashMap, HashSet};

pub struct EffectChecker;

impl EffectChecker {
    /// Verify that any function calling a callee with `needs { ... }` also declares
    /// those required services (unless the caller is `main` or a `test_` entry).
    pub fn check_program(hir: &HirProgram) -> Vec<Diagnostic> {
        let mut fn_needs: HashMap<&str, HashSet<&str>> = HashMap::new();
        for (name, f) in &hir.functions {
            fn_needs.insert(name.as_str(), f.needs.iter().map(|s| s.as_str()).collect());
        }

        let mut diags = Vec::new();
        for (caller_name, caller_fn) in &hir.functions {
            if caller_name == "main" || caller_name.starts_with("test_") {
                continue;
            }
            let caller_needs: HashSet<&str> = caller_fn.needs.iter().map(|s| s.as_str()).collect();
            let mut called = Vec::new();
            Self::collect_calls_in_block(&caller_fn.body, &mut called);

            for callee_name in called {
                if let Some(req_set) = fn_needs.get(callee_name.as_str()) {
                    let mut missing: Vec<&str> = req_set
                        .iter()
                        .copied()
                        .filter(|svc| !caller_needs.contains(svc))
                        .collect();
                    missing.sort();
                    if !missing.is_empty() {
                        diags.push(
                            Diagnostic::error(format!(
                                "Function '{}' calls '{}' which needs {{ {} }}, but '{}' does not declare those effects",
                                caller_name,
                                callee_name,
                                missing.join(", "),
                                caller_name
                            ))
                            .with_code("E0910")
                            .with_hint(format!(
                                "Add `needs {{ {} }}` to function '{}'",
                                missing.join(", "),
                                caller_name
                            )),
                        );
                    }
                }
            }
        }
        diags
    }

    fn collect_calls_in_block(block: &HirBlock, out: &mut Vec<String>) {
        for stmt in &block.statements {
            match stmt {
                HirStmt::VarDecl { init: Some(e), .. } => Self::collect_calls_in_expr(e, out),
                HirStmt::Destructure { init, .. } => Self::collect_calls_in_expr(init, out),
                HirStmt::Return(Some(e)) | HirStmt::Defer(e) | HirStmt::Expr(e) => {
                    Self::collect_calls_in_expr(e, out)
                }
                HirStmt::Assign { value, .. } => Self::collect_calls_in_expr(value, out),
                _ => {}
            }
        }
        if let Some(final_e) = &block.final_expr {
            Self::collect_calls_in_expr(final_e, out);
        }
    }

    fn collect_calls_in_expr(expr: &HirExpr, out: &mut Vec<String>) {
        match expr {
            HirExpr::Call { callee, args, .. } => {
                if let HirExpr::VarRef(name) = callee.as_ref() {
                    out.push(name.clone());
                } else {
                    Self::collect_calls_in_expr(callee, out);
                }
                for a in args {
                    Self::collect_calls_in_expr(a, out);
                }
            }
            HirExpr::Binary { left, right, .. } => {
                Self::collect_calls_in_expr(left, out);
                Self::collect_calls_in_expr(right, out);
            }
            HirExpr::Unary { expr: e, .. }
            | HirExpr::Member { object: e, .. }
            | HirExpr::Borrow(e)
            | HirExpr::Move(e)
            | HirExpr::TryPropagate(e)
            | HirExpr::Throw(e) => Self::collect_calls_in_expr(e, out),
            HirExpr::Block(b)
            | HirExpr::Comptime(b)
            | HirExpr::Spawn(b)
            | HirExpr::GroupBlock(b)
            | HirExpr::Loop(b) => Self::collect_calls_in_block(b, out),
            HirExpr::If { cond, then_branch, else_branch } => {
                Self::collect_calls_in_expr(cond, out);
                Self::collect_calls_in_block(then_branch, out);
                if let Some(eb) = else_branch {
                    Self::collect_calls_in_expr(eb, out);
                }
            }
            HirExpr::Array(items) => {
                for item in items {
                    Self::collect_calls_in_expr(item, out);
                }
            }
            HirExpr::StructInit { fields, .. } => {
                for (_, v) in fields {
                    Self::collect_calls_in_expr(v, out);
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
            type_params: vec![],
            params: vec![],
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
            externs: vec![],
        };
        assert!(EffectChecker::check_program(&hir).is_empty());
    }
}
