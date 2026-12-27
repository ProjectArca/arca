//! AST JSX -> HIR lowering pass (per-module stage).
//!
//! Converts `Expr::JsxElement` and `Expr::JsxFragment` into named-argument `HirExpr::Call`
//! nodes so module symbol renaming works seamlessly across files. Post-merge `jsx_resolve`
//! then performs AOT Tailwind compilation, children list construction, and props-struct packing.

use crate::*;
use arca_ast::*;

impl Lowerer {
    pub(crate) fn lower_jsx_element(
        &mut self,
        tag: &str,
        attrs: &[JsxAttr],
        children: &[JsxChild],
    ) -> HirExpr {
        let callee = if let Some((obj, prop)) = tag.split_once('.') {
            HirExpr::Member {
                object: Box::new(HirExpr::VarRef(obj.to_string())),
                property: prop.to_string(),
                is_optional: false,
            }
        } else {
            HirExpr::VarRef(tag.to_string())
        };

        let mut args = Vec::new();
        let mut arg_names = Vec::new();

        for attr in attrs {
            match attr {
                JsxAttr::Named { name, value, .. } => {
                    let canonical = if name == "class" {
                        "className".to_string()
                    } else {
                        name.clone()
                    };
                    let val = match value {
                        Some(e) => self.lower_expr(e),
                        None => HirExpr::Literal(LiteralKind::Bool(true)),
                    };
                    args.push(val);
                    arg_names.push(Some(canonical));
                }
                JsxAttr::Spread { expr, .. } => {
                    args.push(self.lower_expr(expr));
                    arg_names.push(Some("__jsx_spread".to_string()));
                }
            }
        }

        if !children.is_empty() {
            let mut ch_args = Vec::with_capacity(children.len());
            for child in children {
                ch_args.push(self.lower_jsx_child(child));
            }
            args.push(HirExpr::Call {
                callee: Box::new(HirExpr::VarRef("__arca_jsx_children".to_string())),
                type_args: Vec::new(),
                args: ch_args,
                arg_names: Vec::new(),
            });
            arg_names.push(Some("__jsx_children".to_string()));
        }

        HirExpr::Call {
            callee: Box::new(callee),
            type_args: Vec::new(),
            args,
            arg_names,
        }
    }

    pub(crate) fn lower_jsx_fragment(&mut self, children: &[JsxChild]) -> HirExpr {
        self.lower_jsx_element("Fragment", &[], children)
    }

    fn lower_jsx_child(&mut self, child: &JsxChild) -> HirExpr {
        match child {
            JsxChild::Text(s, _) => HirExpr::Literal(LiteralKind::String(s.clone())),
            JsxChild::Element(e) => self.lower_expr(e),
            JsxChild::Expr(e) => {
                // React conditional rendering idiom: `{cond && <Tag />}`
                if let Expr::Binary { left, op: BinaryOp::And, right, .. } = e {
                    if is_jsx_like(right) {
                        let cond = self.lower_expr(left);
                        let then_expr = self.lower_expr(right);
                        return HirExpr::If {
                            cond: Box::new(cond),
                            then_branch: HirBlock {
                                statements: Vec::new(),
                                final_expr: Some(Box::new(then_expr)),
                            },
                            else_branch: Some(Box::new(HirExpr::Call {
                                callee: Box::new(HirExpr::VarRef("__arca_jsx_empty".to_string())),
                                type_args: Vec::new(),
                                args: Vec::new(),
                                arg_names: Vec::new(),
                            })),
                        };
                    }
                }
                self.lower_expr(e)
            }
        }
    }
}

fn is_jsx_like(e: &Expr) -> bool {
    match e {
        Expr::JsxElement { .. } | Expr::JsxFragment { .. } => true,
        Expr::If { .. } | Expr::Call { .. } => true,
        Expr::Block(b) => b.final_expr.as_deref().map_or(false, is_jsx_like),
        _ => false,
    }
}
