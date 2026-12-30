use arca_capabilities::{EffectChecker, HostCap};
use arca_hir::{HirBlock, HirExpr, HirFn, HirProgram, HirStmt};
use std::collections::HashMap;

fn mk_fn(name: &str, is_exported: bool, needs: Vec<&str>, calls: Vec<&str>) -> HirFn {
    let stmts = calls
        .into_iter()
        .map(|c| {
            HirStmt::Expr(HirExpr::Call {
                callee: Box::new(HirExpr::VarRef(c.to_string())),
                type_args: vec![],
                args: vec![],
                arg_names: vec![],
            })
        })
        .collect();
    HirFn {
        name: name.to_string(),
        is_exported,
        type_params: vec![],
        params: vec![],
        param_defaults: vec![],
        return_type: None,
        throws_type: None,
        needs: needs.into_iter().map(|s| s.to_string()).collect(),
        body: HirBlock { statements: stmts, final_expr: None },
    }
}

#[test]
fn private_helpers_infer_effects_while_exported_api_enforces_boundary() {
    let mut functions = HashMap::new();
    functions.insert("host_draw".into(), mk_fn("host_draw", true, vec!["Ui"], vec![]));
    // Private helper omits `needs { Ui }` -> inferred automatically!
    functions.insert("helper_btn".into(), mk_fn("helper_btn", false, vec![], vec!["host_draw"]));
    // Exported fn declares `needs { Ui }` -> passes cleanly!
    functions.insert("render_ok".into(), mk_fn("render_ok", true, vec!["Ui"], vec!["helper_btn"]));
    // Exported fn forgets `needs { Ui }` -> caught at public API boundary!
    functions.insert("render_bad".into(), mk_fn("render_bad", true, vec![], vec!["helper_btn"]));

    let hir = HirProgram {
        structs: HashMap::new(),
        enums: HashMap::new(),
        enum_payloads: HashMap::new(),
        functions,
        consts: HashMap::new(),
        externs: vec![],
    };

    let diags = EffectChecker::check_program(&hir);
    assert_eq!(diags.len(), 1, "expected only render_bad to fail, got {:?}", diags);
    assert!(diags[0].message.contains("render_bad"));
    assert!(diags[0].message.contains("Ui"));
}

#[test]
fn semantic_ui_clipboard_audio_caps_parse_cleanly() {
    assert_eq!(HostCap::parse("Ui"), Some(HostCap::Ui));
    assert_eq!(HostCap::parse("Clipboard"), Some(HostCap::Clipboard));
    assert_eq!(HostCap::parse("Audio"), Some(HostCap::Audio));
}
