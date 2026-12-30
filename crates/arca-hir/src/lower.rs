//! AST-to-HIR lowering pass.

use crate::*;
use arca_ast::*;
use std::collections::HashMap;

/// `export` only changes visibility; lowering treats the wrapped declaration
/// as if it were written without the keyword.
fn unwrap_export(decl: &Decl) -> &Decl {
    match decl {
        Decl::Export { decl, .. } => decl,
        other => other,
    }
}

pub struct Lowerer {
    structs: HashMap<String, HirStruct>,
    enums: HashMap<String, HashMap<String, i64>>,
    enum_payloads: HashMap<String, HashMap<String, TypeAnnotation>>,
    functions: HashMap<String, HirFn>,
    consts: HashMap<String, HirConst>,
    externs: Vec<HirExternFn>,
}

impl Lowerer {
    pub fn new() -> Self {
        Self {
            structs: HashMap::new(),
            enums: HashMap::new(),
            enum_payloads: HashMap::new(),
            functions: HashMap::new(),
            consts: HashMap::new(),
            externs: Vec::new(),
        }
    }

    pub fn lower_program(self, program: &Program) -> HirProgram {
        let mut hir = self.lower_program_raw(program);
        resolve_call_args(&mut hir);
        monomorphize_program(&mut hir);
        hir
    }

    pub fn lower_program_raw(mut self, program: &Program) -> HirProgram {
        for decl in &program.declarations {
            if let Decl::Enum { name, variants, .. } = unwrap_export(decl) {
                let mut vmap = HashMap::new();
                let mut payloads = HashMap::new();
                for (idx, v) in variants.iter().enumerate() {
                    vmap.insert(v.name.clone(), idx as i64);
                    if let Some(payload) = v.payload.first() {
                        payloads.insert(v.name.clone(), payload.clone());
                    }
                }
                self.enums.insert(name.clone(), vmap);
                if !payloads.is_empty() {
                    self.enum_payloads.insert(name.clone(), payloads);
                }
            }
        }

        for decl in &program.declarations {
            if let Decl::Struct { name, type_params, derives, fields, methods, .. } = unwrap_export(decl) {
                let mut method_map = HashMap::new();
                for m in methods {
                    let hir_m = self.lower_fn(m);
                    method_map.insert(m.name.clone(), hir_m);
                }
                // Synthesize `@derive(Show)` and `@derive(Json)` methods when requested.
                for d in derives {
                    if d == "Show" && !method_map.contains_key("show") {
                        let mut parts = vec![HirTemplatePart::Lit(format!("{} {{ ", name))];
                        for (idx, f) in fields.iter().enumerate() {
                            if idx > 0 {
                                parts.push(HirTemplatePart::Lit(", ".into()));
                            }
                            parts.push(HirTemplatePart::Lit(format!("{}: ", f.name)));
                            parts.push(HirTemplatePart::Expr(HirExpr::Member {
                                object: Box::new(HirExpr::VarRef("self".into())),
                                property: f.name.clone(),
                                is_optional: false,
                            }));
                        }
                        parts.push(HirTemplatePart::Lit(" }".into()));
                        method_map.insert(
                            "show".into(),
                            HirFn {
                                name: "show".into(),
                                is_exported: false,
                                type_params: vec![],
                                params: vec![ParamDef {
                                    name: "self".into(),
                                    type_ann: TypeAnnotation::Named(name.clone()),
                                    span: Span::default(),
                                }],
                                param_defaults: vec![],
                                return_type: Some(TypeAnnotation::Named("string".into())),
                                throws_type: None,
                                needs: vec![],
                                body: HirBlock {
                                    statements: vec![],
                                    final_expr: Some(Box::new(HirExpr::Template(parts))),
                                },
                            },
                        );
                    }
                    if d == "Eq" && !method_map.contains_key("eq") {
                        let mut cond: Option<HirExpr> = None;
                        for f in fields {
                            let cmp = HirExpr::Binary {
                                left: Box::new(HirExpr::Member {
                                    object: Box::new(HirExpr::VarRef("self".into())),
                                    property: f.name.clone(),
                                    is_optional: false,
                                }),
                                op: BinaryOp::Equal,
                                right: Box::new(HirExpr::Member {
                                    object: Box::new(HirExpr::VarRef("other".into())),
                                    property: f.name.clone(),
                                    is_optional: false,
                                }),
                            };
                            cond = Some(match cond {
                                None => cmp,
                                Some(prev) => HirExpr::Binary {
                                    left: Box::new(prev),
                                    op: BinaryOp::And,
                                    right: Box::new(cmp),
                                },
                            });
                        }
                        method_map.insert(
                            "eq".into(),
                            HirFn {
                                name: "eq".into(),
                                is_exported: false,
                                type_params: vec![],
                                params: vec![
                                    ParamDef {
                                        name: "self".into(),
                                        type_ann: TypeAnnotation::Named(name.clone()),
                                        span: Span::default(),
                                    },
                                    ParamDef {
                                        name: "other".into(),
                                        type_ann: TypeAnnotation::Named(name.clone()),
                                        span: Span::default(),
                                    },
                                ],
                                param_defaults: vec![],
                                return_type: Some(TypeAnnotation::Named("bool".into())),
                                throws_type: None,
                                needs: vec![],
                                body: HirBlock {
                                    statements: vec![],
                                    final_expr: Some(Box::new(
                                        cond.unwrap_or(HirExpr::Literal(LiteralKind::Bool(true))),
                                    )),
                                },
                            },
                        );
                    }
                    if d == "Json" && !method_map.contains_key("to_json") {
                        let mut parts = vec![HirTemplatePart::Lit("{".into())];
                        for (idx, f) in fields.iter().enumerate() {
                            if idx > 0 {
                                parts.push(HirTemplatePart::Lit(",".into()));
                            }
                            parts.push(HirTemplatePart::Lit(format!("\"{}\":\"", f.name)));
                            parts.push(HirTemplatePart::Expr(HirExpr::Member {
                                object: Box::new(HirExpr::VarRef("self".into())),
                                property: f.name.clone(),
                                is_optional: false,
                            }));
                            parts.push(HirTemplatePart::Lit("\"".into()));
                        }
                        parts.push(HirTemplatePart::Lit("}".into()));
                        method_map.insert(
                            "to_json".into(),
                            HirFn {
                                name: "to_json".into(),
                                is_exported: false,
                                type_params: vec![],
                                params: vec![ParamDef {
                                    name: "self".into(),
                                    type_ann: TypeAnnotation::Named(name.clone()),
                                    span: Span::default(),
                                }],
                                param_defaults: vec![],
                                return_type: Some(TypeAnnotation::Named("string".into())),
                                throws_type: None,
                                needs: vec![],
                                body: HirBlock {
                                    statements: vec![],
                                    final_expr: Some(Box::new(HirExpr::Template(parts))),
                                },
                            },
                        );
                    }
                }
                self.structs.insert(
                    name.clone(),
                    HirStruct {
                        name: name.clone(),
                        type_params: type_params.clone(),
                        fields: fields.clone(),
                        methods: method_map,
                    },
                );
            }
        }

        let mut extensions: HashMap<String, Vec<HirFn>> = HashMap::new();
        for decl in &program.declarations {
            if let Decl::Extend { target_name, methods, .. } = unwrap_export(decl) {
                let mut hir_methods = Vec::new();
                for m in methods {
                    hir_methods.push(self.lower_fn(m));
                }
                extensions.entry(target_name.clone()).or_default().extend(hir_methods);
            }
        }

        for (target_name, hir_methods) in extensions {
            if let Some(target_struct) = self.structs.get_mut(&target_name) {
                for m in hir_methods {
                    target_struct.methods.insert(m.name.clone(), m);
                }
            }
        }

        for decl in &program.declarations {
            if let Decl::Fn(fndecl) = unwrap_export(decl) {
                let mut hir_fn = self.lower_fn(fndecl);
                hir_fn.is_exported = matches!(decl, Decl::Export { .. });
                self.functions.insert(fndecl.name.clone(), hir_fn);
            }
        }

        for decl in &program.declarations {
            if let Decl::Const { name, type_ann, value, .. } = unwrap_export(decl) {
                let hir_val = self.lower_expr(value);
                self.consts.insert(
                    name.clone(),
                    HirConst {
                        name: name.clone(),
                        is_exported: matches!(decl, Decl::Export { .. }),
                        type_ann: type_ann.clone(),
                        value: hir_val,
                    },
                );
            }
        }

        for decl in &program.declarations {
            if let Decl::Extern { name, params, return_type, body, .. } = unwrap_export(decl) {
                self.externs.push(HirExternFn {
                    name: name.clone(),
                    params: params.clone(),
                    return_type: return_type.clone(),
                    body: body.clone(),
                });
            }
        }

        HirProgram {
            structs: self.structs,
            enums: self.enums,
            enum_payloads: self.enum_payloads,
            functions: self.functions,
            consts: self.consts,
            externs: self.externs,
        }
    }

    fn lower_fn(&mut self, fndecl: &FnDecl) -> HirFn {
        let param_defaults = fndecl
            .param_defaults
            .iter()
            .map(|(n, e)| (n.clone(), self.lower_expr(e)))
            .collect();
        HirFn {
            name: fndecl.name.clone(),
            is_exported: false,
            type_params: fndecl.type_params.clone(),
            params: fndecl.params.clone(),
            param_defaults,
            return_type: fndecl.return_type.clone(),
            throws_type: fndecl.throws_type.clone(),
            needs: fndecl.needs.clone(),
            body: self.lower_block(&fndecl.body),
        }
    }

    fn lower_block(&mut self, block: &BlockExpr) -> HirBlock {
        let mut statements = Vec::new();
        for stmt in &block.statements {
            statements.push(self.lower_stmt(stmt));
        }
        let final_expr = block.final_expr.as_ref().map(|e| Box::new(self.lower_expr(e)));
        HirBlock { statements, final_expr }
    }

    fn lower_stmt(&mut self, stmt: &Stmt) -> HirStmt {
        match stmt {
            Stmt::VarDecl { is_const, is_mut, name, type_ann, init, .. } => HirStmt::VarDecl {
                is_const: *is_const,
                is_mut: *is_mut,
                name: name.clone(),
                type_ann: type_ann.clone(),
                init: init.as_ref().map(|e| self.lower_expr(e)),
            },
            Stmt::Destructure { struct_name: _, fields, init, .. } => {
                let init_hir = self.lower_expr(init);
                HirStmt::Destructure {
                    struct_name: String::new(),
                    fields: fields.clone(),
                    init: Box::new(init_hir),
                }
            }
            Stmt::ArrayDestructure { names, init, .. } => {
                let init_hir = self.lower_expr(init);
                HirStmt::ArrayDestructure {
                    names: names.clone(),
                    init: Box::new(init_hir),
                }
            }
            Stmt::Return { value, .. } => HirStmt::Return(value.as_ref().map(|e| self.lower_expr(e))),
            Stmt::Defer { body, .. } => HirStmt::Defer(self.lower_expr(body)),
            Stmt::Break { .. } => HirStmt::Break,
            Stmt::Continue { .. } => HirStmt::Continue,
            Stmt::Expr { expr, .. } => HirStmt::Expr(self.lower_expr(expr)),
            Stmt::Assign { target, value, .. } => HirStmt::Assign {
                target: target.clone(),
                value: Box::new(self.lower_expr(value)),
            },
        }
    }

    pub fn lower_expr(&mut self, expr: &Expr) -> HirExpr {
        match expr {
            Expr::Literal { value, .. } => HirExpr::Literal(value.clone()),
            Expr::Identifier { name, .. } => HirExpr::VarRef(name.clone()),
            Expr::Binary { left, op, right, .. } => HirExpr::Binary {
                left: Box::new(self.lower_expr(left)),
                op: *op,
                right: Box::new(self.lower_expr(right)),
            },
            Expr::Unary { op, expr, .. } => HirExpr::Unary {
                op: *op,
                expr: Box::new(self.lower_expr(expr)),
            },
            Expr::Cast { expr, to_type, .. } => HirExpr::Cast {
                expr: Box::new(self.lower_expr(expr)),
                to_type: to_type.clone(),
            },
            Expr::Call { callee, type_args, args, arg_names, .. } => {
                let callee_hir = self.lower_expr(callee);
                let args_hir: Vec<HirExpr> = args.iter().map(|a| self.lower_expr(a)).collect();
                if let HirExpr::Member { ref object, ref property, .. } = callee_hir {
                    if matches!(object.as_ref(), HirExpr::VarRef(n) if n == "console")
                        && property == "log"
                    {
                        return HirExpr::Call {
                            callee: Box::new(HirExpr::VarRef("println".into())),
                            type_args: vec![],
                            args: args_hir,
                            arg_names: vec![],
                        };
                    }
                }
                if let HirExpr::VarRef(ref name) = callee_hir {
                    if name == "borrow" && args_hir.len() == 1 {
                        return HirExpr::Borrow(Box::new(args_hir[0].clone()));
                    } else if name == "move" && args_hir.len() == 1 {
                        return HirExpr::Move(Box::new(args_hir[0].clone()));
                    }
                }
                HirExpr::Call {
                    callee: Box::new(callee_hir),
                    type_args: type_args.clone(),
                    args: args_hir,
                    arg_names: arg_names.clone(),
                }
            }
            Expr::IntrinsicCall { name, args, .. } => {
                let args_hir: Vec<HirExpr> = args.iter().map(|a| self.lower_expr(a)).collect();
                if name == "@borrow" && !args_hir.is_empty() {
                    HirExpr::Borrow(Box::new(args_hir[0].clone()))
                } else if name == "@move" && !args_hir.is_empty() {
                    HirExpr::Move(Box::new(args_hir[0].clone()))
                } else {
                    HirExpr::VarRef(name.clone())
                }
            }
            Expr::MemberAccess { object, property, is_optional, .. } => {
                if let Expr::Identifier { name: ename, .. } = &**object {
                    if let Some(vmap) = self.enums.get(ename) {
                        if let Some(&tag) = vmap.get(property) {
                            if !self.enum_payloads.contains_key(ename) {
                                return HirExpr::Literal(LiteralKind::Int(tag));
                            }
                        }
                    }
                }
                let obj_hir = self.lower_expr(object);
                if property == "borrow" {
                    HirExpr::Borrow(Box::new(obj_hir))
                } else if property == "move" {
                    HirExpr::Move(Box::new(obj_hir))
                } else {
                    HirExpr::Member {
                        object: Box::new(obj_hir),
                        property: property.clone(),
                        is_optional: *is_optional,
                    }
                }
            }
            Expr::StructLiteral { name, type_args, fields, .. } => {
                let mut lowered_fields = Vec::new();
                for f in fields {
                    let val = match &f.value {
                        Some(v) => self.lower_expr(v),
                        None => HirExpr::VarRef(f.name.clone()),
                    };
                    lowered_fields.push((f.name.clone(), val));
                }
                HirExpr::StructInit {
                    struct_name: name.clone(),
                    type_args: type_args.clone(),
                    fields: lowered_fields,
                }
            }
            Expr::If { cond, then_branch, else_branch, .. } => HirExpr::If {
                cond: Box::new(self.lower_expr(cond)),
                then_branch: self.lower_block(then_branch),
                else_branch: else_branch.as_ref().map(|e| Box::new(self.lower_expr(e))),
            },
            Expr::Match { value, arms, .. } => {
                let value_hir = self.lower_expr(value);
                let arms_hir = arms
                    .iter()
                    .map(|arm| HirMatchArm {
                        pattern: arm.pattern.clone(),
                        guard: arm.guard.as_ref().map(|g| self.lower_expr(g)),
                        body: self.lower_expr(&arm.body),
                    })
                    .collect();
                HirExpr::Match { value: Box::new(value_hir), arms: arms_hir }
            }
            Expr::Block(b) => HirExpr::Block(self.lower_block(b)),
            Expr::Loop { body, .. } => HirExpr::Loop(self.lower_block(b_ref(body))),
            Expr::ComptimeBlock { body, .. } => HirExpr::Comptime(self.lower_block(body)),
            Expr::Provide { layers, body, .. } => HirExpr::Provide {
                layers: layers.clone(),
                body: self.lower_block(body),
            },
            Expr::SpawnBlock { body, .. } => HirExpr::Spawn(self.lower_block(body)),
            Expr::TryBlock { body, catch_var, catch_body, .. } => HirExpr::TryBlock {
                body: self.lower_block(body),
                catch_var: catch_var.clone(),
                catch_body: catch_body.as_ref().map(|b| self.lower_block(b)),
            },
            Expr::TryPropagate { expr, .. } => HirExpr::TryPropagate(Box::new(self.lower_expr(expr))),
            Expr::GroupBlock { body, .. } => HirExpr::GroupBlock(self.lower_block(body)),
            Expr::Closure { params, body, .. } => HirExpr::Closure {
                params: params.clone(),
                body: Box::new(self.lower_expr(body)),
            },
            Expr::ForLoop { init, cond, update, body, .. } => HirExpr::ForLoop {
                init: init.as_ref().map(|s| Box::new(self.lower_stmt(s))),
                cond: cond.as_ref().map(|e| Box::new(self.lower_expr(e))),
                update: update.as_ref().map(|s| Box::new(self.lower_stmt(s))),
                body: self.lower_block(body),
            },
            Expr::ForIn { index_var, item_var, iterable, body, .. } => HirExpr::ForIn {
                index_var: index_var.clone(),
                item_var: item_var.clone(),
                iterable: Box::new(self.lower_expr(iterable)),
                body: self.lower_block(body),
            },
            Expr::Throw { value, .. } => HirExpr::Throw(Box::new(self.lower_expr(value))),
            Expr::Array(elements) => HirExpr::Array(elements.iter().map(|e| self.lower_expr(e)).collect()),
            Expr::Template { parts, .. } => HirExpr::Template(
                parts
                    .iter()
                    .map(|p| match p {
                        TemplateAstPart::Lit(s) => HirTemplatePart::Lit(s.clone()),
                        TemplateAstPart::Expr(e) => HirTemplatePart::Expr(self.lower_expr(e)),
                    })
                    .collect(),
            ),
            Expr::NullCoalesce { left, right, .. } => HirExpr::Binary {
                left: Box::new(self.lower_expr(left)),
                op: BinaryOp::Equal,
                right: Box::new(self.lower_expr(right)),
            },
            Expr::JsxElement { tag, attrs, children, .. } => {
                self.lower_jsx_element(tag, attrs, children)
            }
            Expr::JsxFragment { children, .. } => self.lower_jsx_fragment(children),
        }
    }
}

#[inline]
fn b_ref(b: &BlockExpr) -> &BlockExpr { b }
