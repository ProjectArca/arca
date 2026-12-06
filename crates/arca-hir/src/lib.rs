//! High-level Intermediate Representation (HIR) and Lowering Engine for Arca.

use arca_ast::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HirExpr {
    Literal(LiteralKind),
    VarRef(String),
    Binary {
        left: Box<HirExpr>,
        op: BinaryOp,
        right: Box<HirExpr>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<HirExpr>,
    },
    Call {
        callee: Box<HirExpr>,
        args: Vec<HirExpr>,
    },
    Member {
        object: Box<HirExpr>,
        property: String,
        is_optional: bool,
    },
    StructInit {
        struct_name: String,
        fields: Vec<(String, HirExpr)>,
    },
    Array(Vec<HirExpr>),
    If {
        cond: Box<HirExpr>,
        then_branch: HirBlock,
        else_branch: Option<Box<HirExpr>>,
    },
    Match {
        value: Box<HirExpr>,
        arms: Vec<HirMatchArm>,
    },
    Block(HirBlock),
    Borrow(Box<HirExpr>),
    Move(Box<HirExpr>),
    Comptime(HirBlock),
    Spawn(HirBlock),
    TryBlock {
        body: HirBlock,
        catch_var: Option<String>,
        catch_body: Option<HirBlock>,
    },
    TryPropagate(Box<HirExpr>),
    GroupBlock(HirBlock),
    Closure {
        params: Vec<ParamDef>,
        body: Box<HirExpr>,
    },
    Loop(HirBlock),
    ForLoop {
        init: Option<Box<HirStmt>>,
        cond: Option<Box<HirExpr>>,
        update: Option<Box<HirStmt>>,
        body: HirBlock,
    },
    ForIn {
        index_var: Option<String>,
        item_var: String,
        iterable: Box<HirExpr>,
        body: HirBlock,
    },
    Throw(Box<HirExpr>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirBlock {
    pub statements: Vec<HirStmt>,
    pub final_expr: Option<Box<HirExpr>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirMatchArm {
    pub pattern: Pattern,
    pub guard: Option<HirExpr>,
    pub body: HirExpr,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HirStmt {
    VarDecl {
        is_const: bool,
        name: String,
        type_ann: Option<TypeAnnotation>,
        init: Option<HirExpr>,
    },
    Destructure {
        struct_name: String,
        fields: Vec<String>,
        init: Box<HirExpr>,
    },
    Return(Option<HirExpr>),
    Defer(HirExpr),
    Break,
    Continue,
    Expr(HirExpr),
    Assign {
        target: String,
        value: Box<HirExpr>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirFn {
    pub name: String,
    pub params: Vec<ParamDef>,
    pub return_type: Option<TypeAnnotation>,
    pub throws_type: Option<TypeAnnotation>,
    pub body: HirBlock,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirStruct {
    pub name: String,
    pub fields: Vec<FieldDef>,
    pub methods: HashMap<String, HirFn>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirExternFn {
    pub name: String,
    pub params: Vec<ParamDef>,
    pub return_type: Option<TypeAnnotation>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirProgram {
    pub structs: HashMap<String, HirStruct>,
    pub enums: HashMap<String, HashMap<String, i64>>,
    pub functions: HashMap<String, HirFn>,
    pub externs: Vec<HirExternFn>,
}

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
    functions: HashMap<String, HirFn>,
    externs: Vec<HirExternFn>,
}

impl Lowerer {
    pub fn new() -> Self {
        Self {
            structs: HashMap::new(),
            enums: HashMap::new(),
            functions: HashMap::new(),
            externs: Vec::new(),
        }
    }

    pub fn lower_program(mut self, program: &Program) -> HirProgram {
        // Collect enums
        for decl in &program.declarations {
            if let Decl::Enum { name, variants, .. } = unwrap_export(decl) {
                let mut vmap = HashMap::new();
                for (idx, v) in variants.iter().enumerate() {
                    vmap.insert(v.name.clone(), idx as i64);
                }
                self.enums.insert(name.clone(), vmap);
            }
        }

        // First pass: collect struct definitions
        for decl in &program.declarations {
            if let Decl::Struct { name, fields, methods, .. } = unwrap_export(decl) {
                let mut method_map = HashMap::new();
                for m in methods {
                    let hir_m = self.lower_fn(m);
                    method_map.insert(m.name.clone(), hir_m);
                }
                self.structs.insert(
                    name.clone(),
                    HirStruct {
                        name: name.clone(),
                        fields: fields.clone(),
                        methods: method_map,
                    },
                );
            }
        }

        // Second pass: lower extend blocks by merging into target structs
        let mut extensions: HashMap<String, Vec<HirFn>> = HashMap::new();
        for decl in &program.declarations {
            if let Decl::Extend { target_name, methods, .. } = unwrap_export(decl) {
                let mut hir_methods = Vec::new();
                for m in methods {
                    hir_methods.push(self.lower_fn(m));
                }
                extensions
                    .entry(target_name.clone())
                    .or_default()
                    .extend(hir_methods);
            }
        }

        for (target_name, hir_methods) in extensions {
            if let Some(target_struct) = self.structs.get_mut(&target_name) {
                for m in hir_methods {
                    target_struct.methods.insert(m.name.clone(), m);
                }
            }
        }

        // Third pass: lower top-level functions
        for decl in &program.declarations {
            if let Decl::Fn(fndecl) = unwrap_export(decl) {
                let hir_fn = self.lower_fn(fndecl);
                self.functions.insert(fndecl.name.clone(), hir_fn);
            }
        }

        // Fourth pass: collect extern declarations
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
            functions: self.functions,
            externs: self.externs,
        }
    }

    fn lower_fn(&mut self, fndecl: &FnDecl) -> HirFn {
        HirFn {
            name: fndecl.name.clone(),
            params: fndecl.params.clone(),
            return_type: fndecl.return_type.clone(),
            throws_type: fndecl.throws_type.clone(),
            body: self.lower_block(&fndecl.body),
        }
    }

    fn lower_block(&mut self, block: &BlockExpr) -> HirBlock {
        let mut statements = Vec::new();
        for stmt in &block.statements {
            statements.push(self.lower_stmt(stmt));
        }

        let final_expr = block.final_expr.as_ref().map(|e| Box::new(self.lower_expr(e)));

        HirBlock {
            statements,
            final_expr,
        }
    }

    fn lower_stmt(&mut self, stmt: &Stmt) -> HirStmt {
        match stmt {
            Stmt::VarDecl { is_const, name, type_ann, init, .. } => HirStmt::VarDecl {
                is_const: *is_const,
                name: name.clone(),
                type_ann: type_ann.clone(),
                init: init.as_ref().map(|e| self.lower_expr(e)),
            },
            Stmt::Destructure { struct_name: _, fields, init, .. } => {
                // Desugar into last field assignment — front-end handles expansion
                let init_hir = self.lower_expr(init);
                HirStmt::Destructure {
                    struct_name: String::new(),
                    fields: fields.clone(),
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
            Expr::Call { callee, args, .. } => {
                let callee_hir = self.lower_expr(callee);
                let args_hir: Vec<HirExpr> = args.iter().map(|a| self.lower_expr(a)).collect();

                // Canonicalize borrow(...) and move(...) built-ins
                if let HirExpr::VarRef(ref name) = callee_hir {
                    if name == "borrow" && args_hir.len() == 1 {
                        return HirExpr::Borrow(Box::new(args_hir[0].clone()));
                    } else if name == "move" && args_hir.len() == 1 {
                        return HirExpr::Move(Box::new(args_hir[0].clone()));
                    }
                }

                HirExpr::Call {
                    callee: Box::new(callee_hir),
                    args: args_hir,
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
                            return HirExpr::Literal(LiteralKind::Int(tag));
                        }
                    }
                }
                let obj_hir = self.lower_expr(object);
                // Canonicalize x.borrow() and x.move() method calls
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
            Expr::StructLiteral { name, fields, .. } => {
                let mut lowered_fields = Vec::new();
                for f in fields {
                    let val = match &f.value {
                        Some(v) => self.lower_expr(v),
                        // Desugar field shorthand: `User { name }` -> `User { name: name }`
                        None => HirExpr::VarRef(f.name.clone()),
                    };
                    lowered_fields.push((f.name.clone(), val));
                }
                HirExpr::StructInit {
                    struct_name: name.clone(),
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
                HirExpr::Match {
                    value: Box::new(value_hir),
                    arms: arms_hir,
                }
            }
            Expr::Block(b) => HirExpr::Block(self.lower_block(b)),
            Expr::Loop { body, .. } => HirExpr::Loop(self.lower_block(body)),
            Expr::ComptimeBlock { body, .. } => HirExpr::Comptime(self.lower_block(body)),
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
            Expr::NullCoalesce { left, right, .. } => HirExpr::Binary {
                left: Box::new(self.lower_expr(left)),
                op: BinaryOp::Equal, // Desugars into null check in lowering
                right: Box::new(self.lower_expr(right)),
            },
        }
    }
}

impl HirProgram {
    /// Rename top-level symbols everywhere they are referred to. `rename`
    /// maps an old top-level name to its new name and returns `None` for
    /// names that stay. It places a module under a namespace: after
    /// `import util from "./util"`, the module's `helper` is `util.helper`,
    /// including in the module's own code.
    pub fn rename_symbols<F: Fn(&str) -> Option<String>>(&mut self, rename: &F) {
        for f in self.functions.values_mut() {
            rename_fn(f, rename);
        }
        for s in self.structs.values_mut() {
            for field in &mut s.fields {
                rename_type(&mut field.type_ann, rename);
            }
            for m in s.methods.values_mut() {
                rename_fn(m, rename);
            }
        }
        let functions = std::mem::take(&mut self.functions);
        self.functions = functions
            .into_iter()
            .map(|(name, f)| (rename(&name).unwrap_or(name), f))
            .collect();
        let structs = std::mem::take(&mut self.structs);
        self.structs = structs
            .into_iter()
            .map(|(name, mut s)| {
                s.name = rename(&name).unwrap_or_else(|| name.clone());
                (rename(&name).unwrap_or(name), s)
            })
            .collect();
        let enums = std::mem::take(&mut self.enums);
        self.enums = enums
            .into_iter()
            .map(|(name, e)| (rename(&name).unwrap_or(name), e))
            .collect();
    }
}

fn rename_fn<F: Fn(&str) -> Option<String>>(f: &mut HirFn, rename: &F) {
    f.name = rename(&f.name).unwrap_or_else(|| f.name.clone());
    for p in &mut f.params {
        rename_type(&mut p.type_ann, rename);
    }
    if let Some(t) = &mut f.return_type {
        rename_type(t, rename);
    }
    if let Some(t) = &mut f.throws_type {
        rename_type(t, rename);
    }
    rename_block(&mut f.body, rename);
}

fn rename_type<F: Fn(&str) -> Option<String>>(ann: &mut TypeAnnotation, rename: &F) {
    match ann {
        TypeAnnotation::Named(n) => {
            if let Some(new) = rename(n) {
                *n = new;
            }
        }
        TypeAnnotation::Generic { name, args } => {
            if let Some(new) = rename(name) {
                *name = new;
            }
            for a in args {
                rename_type(a, rename);
            }
        }
        TypeAnnotation::Ref { inner } | TypeAnnotation::Ptr { inner } | TypeAnnotation::Dyn(inner) => {
            rename_type(inner, rename);
        }
        TypeAnnotation::Fn { params, return_type } => {
            for p in params {
                rename_type(p, rename);
            }
            rename_type(return_type, rename);
        }
        TypeAnnotation::Union(variants) => {
            for v in variants {
                rename_type(v, rename);
            }
        }
        TypeAnnotation::ErrorUnion { ok, err } => {
            rename_type(ok, rename);
            rename_type(err, rename);
        }
    }
}

fn rename_block<F: Fn(&str) -> Option<String>>(block: &mut HirBlock, rename: &F) {
    for stmt in &mut block.statements {
        match stmt {
            HirStmt::VarDecl { type_ann, init, .. } => {
                if let Some(t) = type_ann {
                    rename_type(t, rename);
                }
                if let Some(e) = init {
                    rename_expr(e, rename);
                }
            }
            HirStmt::Destructure { struct_name, init, .. } => {
                if let Some(new) = rename(struct_name) {
                    *struct_name = new;
                }
                rename_expr(init, rename);
            }
            HirStmt::Return(e) => {
                if let Some(e) = e {
                    rename_expr(e, rename);
                }
            }
            HirStmt::Defer(e) | HirStmt::Expr(e) => rename_expr(e, rename),
            HirStmt::Assign { value, .. } => rename_expr(value, rename),
            HirStmt::Break | HirStmt::Continue => {}
        }
    }
    if let Some(e) = &mut block.final_expr {
        rename_expr(e, rename);
    }
}

fn rename_expr<F: Fn(&str) -> Option<String>>(expr: &mut HirExpr, rename: &F) {
    match expr {
        HirExpr::Literal(_) => {}
        HirExpr::VarRef(n) => {
            if let Some(new) = rename(n) {
                *n = new;
            }
        }
        HirExpr::Binary { left, right, .. } => {
            rename_expr(left, rename);
            rename_expr(right, rename);
        }
        HirExpr::Unary { expr, .. } | HirExpr::Borrow(expr) | HirExpr::Move(expr) | HirExpr::Throw(expr)
        | HirExpr::TryPropagate(expr) => rename_expr(expr, rename),
        HirExpr::Call { callee, args } => {
            rename_expr(callee, rename);
            for a in args {
                rename_expr(a, rename);
            }
        }
        HirExpr::Member { object, .. } => rename_expr(object, rename),
        HirExpr::StructInit { struct_name, fields } => {
            if let Some(new) = rename(struct_name) {
                *struct_name = new;
            }
            for (_, e) in fields {
                rename_expr(e, rename);
            }
        }
        HirExpr::Array(items) => {
            for e in items {
                rename_expr(e, rename);
            }
        }
        HirExpr::If { cond, then_branch, else_branch } => {
            rename_expr(cond, rename);
            rename_block(then_branch, rename);
            if let Some(e) = else_branch {
                rename_expr(e, rename);
            }
        }
        HirExpr::Match { value, arms } => {
            rename_expr(value, rename);
            for arm in arms {
                if let Some(g) = &mut arm.guard {
                    rename_expr(g, rename);
                }
                rename_expr(&mut arm.body, rename);
            }
        }
        HirExpr::Block(b) | HirExpr::Comptime(b) | HirExpr::Spawn(b) | HirExpr::Loop(b) | HirExpr::GroupBlock(b) => {
            rename_block(b, rename)
        }
        HirExpr::TryBlock { body, catch_body, .. } => {
            rename_block(body, rename);
            if let Some(cb) = catch_body {
                rename_block(cb, rename);
            }
        }
        HirExpr::Closure { params, body } => {
            for p in params {
                rename_type(&mut p.type_ann, rename);
            }
            rename_expr(body, rename);
        }
        HirExpr::ForLoop { init, cond, update, body } => {
            if let Some(s) = init {
                match &mut **s {
                    HirStmt::VarDecl { type_ann, init, .. } => {
                        if let Some(t) = type_ann {
                            rename_type(t, rename);
                        }
                        if let Some(e) = init {
                            rename_expr(e, rename);
                        }
                    }
                    HirStmt::Assign { value, .. } => rename_expr(value, rename),
                    HirStmt::Expr(e) => rename_expr(e, rename),
                    _ => {}
                }
            }
            if let Some(c) = cond {
                rename_expr(c, rename);
            }
            if let Some(u) = update {
                match &mut **u {
                    HirStmt::Assign { value, .. } => rename_expr(value, rename),
                    HirStmt::Expr(e) => rename_expr(e, rename),
                    _ => {}
                }
            }
            rename_block(body, rename);
        }
        HirExpr::ForIn { iterable, body, .. } => {
            rename_expr(iterable, rename);
            rename_block(body, rename);
        }
    }
}
