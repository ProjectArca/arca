//! Symbol renaming pass for module namespaces and prefixes.

use crate::*;
use arca_ast::{Pattern, TypeAnnotation};

impl HirProgram {
    /// Rename top-level symbols everywhere they are referred to. `rename`
    /// maps an old top-level name to its new name and returns `None` for
    /// names that stay.
    pub fn rename_symbols<F: Fn(&str) -> Option<String>>(&mut self, rename: &F) {
        let mut signatures: Vec<(String, String)> = Vec::new();
        for (name, f) in &mut self.functions {
            signatures.push((name.clone(), rename(name).unwrap_or_else(|| name.clone())));
            Renamer { rename, scopes: Vec::new() }.signature(f);
        }
        for s in self.structs.values_mut() {
            for field in &mut s.fields {
                rename_type(&mut field.type_ann, rename);
            }
            for m in s.methods.values_mut() {
                Renamer { rename, scopes: Vec::new() }.signature(m);
            }
        }
        for ext in &mut self.externs {
            for p in &mut ext.params {
                rename_type(&mut p.type_ann, rename);
            }
            if let Some(t) = &mut ext.return_type {
                rename_type(t, rename);
            }
        }
        for payloads in self.enum_payloads.values_mut() {
            for tann in payloads.values_mut() {
                rename_type(tann, rename);
            }
        }
        for f in self.functions.values_mut() {
            Renamer { rename, scopes: Vec::new() }.function(f);
        }
        for s in self.structs.values_mut() {
            for m in s.methods.values_mut() {
                Renamer { rename, scopes: Vec::new() }.function(m);
            }
        }
        let consts = std::mem::take(&mut self.consts);
        self.consts = consts
            .into_iter()
            .map(|(name, mut c)| {
                if let Some(t) = &mut c.type_ann {
                    rename_type(t, rename);
                }
                Renamer { rename, scopes: Vec::new() }.expr(&mut c.value);
                let new_name = rename(&name).unwrap_or(name);
                c.name = new_name.clone();
                (new_name, c)
            })
            .collect();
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

struct Renamer<'a, F: Fn(&str) -> Option<String>> {
    rename: &'a F,
    scopes: Vec<std::collections::HashSet<String>>,
}

impl<'a, F: Fn(&str) -> Option<String>> Renamer<'a, F> {
    fn reference(&self, name: &str) -> Option<String> {
        if self.scopes.iter().any(|scope| scope.contains(name)) {
            None
        } else {
            (self.rename)(name)
        }
    }

    fn bind(&mut self, name: &str) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string());
        }
    }

    fn signature(&mut self, f: &mut HirFn) {
        f.name = (self.rename)(&f.name).unwrap_or_else(|| f.name.clone());
        for p in &mut f.params {
            rename_type(&mut p.type_ann, self.rename);
        }
        if let Some(t) = &mut f.return_type {
            rename_type(t, self.rename);
        }
        if let Some(t) = &mut f.throws_type {
            rename_type(t, self.rename);
        }
    }

    fn function(&mut self, f: &mut HirFn) {
        self.scopes.clear();
        for (_, def) in &mut f.param_defaults {
            self.expr(def);
        }
        self.scopes = vec![f.params.iter().map(|p| p.name.clone()).collect()];
        self.block(&mut f.body);
        self.scopes.clear();
    }

    fn block(&mut self, block: &mut HirBlock) {
        self.scopes.push(std::collections::HashSet::new());
        for stmt in &mut block.statements {
            self.stmt(stmt);
        }
        if let Some(e) = &mut block.final_expr {
            self.expr(e);
        }
        self.scopes.pop();
    }

    fn stmt(&mut self, stmt: &mut HirStmt) {
        match stmt {
            HirStmt::VarDecl { name, type_ann, init, .. } => {
                if let Some(t) = type_ann {
                    rename_type(t, self.rename);
                }
                if let Some(e) = init {
                    self.expr(e);
                }
                self.bind(name);
            }
            HirStmt::Destructure { struct_name, fields, init } => {
                if let Some(new) = self.reference(struct_name) {
                    *struct_name = new;
                }
                self.expr(init);
                for field in fields {
                    self.bind(field);
                }
            }
            HirStmt::ArrayDestructure { names, init } => {
                self.expr(init);
                for n in names {
                    self.bind(n);
                }
            }
            HirStmt::Return(e) => {
                if let Some(e) = e {
                    self.expr(e);
                }
            }
            HirStmt::Defer(e) | HirStmt::Expr(e) => self.expr(e),
            HirStmt::Assign { target, value } => {
                self.expr(value);
                self.bind(target);
            }
            HirStmt::Break | HirStmt::Continue => {}
        }
    }

    fn pattern(&mut self, pattern: &Pattern) {
        match pattern {
            Pattern::Identifier(name) => self.bind(name),
            Pattern::Variant { inner, .. } => {
                for p in inner {
                    self.pattern(p);
                }
            }
            Pattern::Literal(_) | Pattern::Wildcard => {}
        }
    }

    fn expr(&mut self, expr: &mut HirExpr) {
        match expr {
            HirExpr::Literal(_) => {}
            HirExpr::VarRef(n) => {
                if let Some(new) = self.reference(n) {
                    *n = new;
                }
            }
            HirExpr::Binary { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            HirExpr::Unary { expr, .. } | HirExpr::Borrow(expr) | HirExpr::Move(expr) | HirExpr::Throw(expr)
            | HirExpr::TryPropagate(expr) => self.expr(expr),
            HirExpr::Cast { expr, to_type } => {
                self.expr(expr);
                rename_type(to_type, self.rename);
            }
            HirExpr::Call { callee, type_args, args, .. } => {
                self.expr(callee);
                for ta in type_args {
                    rename_type(ta, self.rename);
                }
                for a in args {
                    self.expr(a);
                }
            }
            HirExpr::Member { object, .. } => self.expr(object),
            HirExpr::StructInit { struct_name, type_args, fields } => {
                if let Some(new) = self.reference(struct_name) {
                    *struct_name = new;
                }
                for ta in type_args {
                    rename_type(ta, self.rename);
                }
                for (_, e) in fields {
                    self.expr(e);
                }
            }
            HirExpr::Array(items) => {
                for e in items {
                    self.expr(e);
                }
            }
            HirExpr::Template(parts) => {
                for p in parts {
                    if let HirTemplatePart::Expr(e) = p {
                        self.expr(e);
                    }
                }
            }
            HirExpr::If { cond, then_branch, else_branch } => {
                self.expr(cond);
                self.block(then_branch);
                if let Some(e) = else_branch {
                    self.expr(e);
                }
            }
            HirExpr::Match { value, arms } => {
                self.expr(value);
                for arm in arms {
                    self.scopes.push(std::collections::HashSet::new());
                    self.pattern(&arm.pattern);
                    if let Some(g) = &mut arm.guard {
                        self.expr(g);
                    }
                    self.expr(&mut arm.body);
                    self.scopes.pop();
                }
            }
            HirExpr::Block(b) | HirExpr::Comptime(b) | HirExpr::Spawn(b) | HirExpr::Loop(b) | HirExpr::GroupBlock(b) | HirExpr::Provide { body: b, .. } => {
                self.block(b)
            }
            HirExpr::TryBlock { body, catch_var, catch_body } => {
                self.block(body);
                if let Some(cb) = catch_body {
                    self.scopes.push(std::collections::HashSet::new());
                    if let Some(v) = catch_var {
                        self.bind(v);
                    }
                    self.block(cb);
                    self.scopes.pop();
                }
            }
            HirExpr::Closure { params, body } => {
                self.scopes.push(params.iter().map(|p| p.name.clone()).collect());
                for p in params {
                    rename_type(&mut p.type_ann, self.rename);
                }
                self.expr(body);
                self.scopes.pop();
            }
            HirExpr::ForLoop { init, cond, update, body } => {
                self.scopes.push(std::collections::HashSet::new());
                if let Some(s) = init {
                    self.stmt(s);
                }
                if let Some(c) = cond {
                    self.expr(c);
                }
                if let Some(u) = update {
                    self.stmt(u);
                }
                self.block(body);
                self.scopes.pop();
            }
            HirExpr::ForIn { index_var, item_var, iterable, body } => {
                self.expr(iterable);
                self.scopes.push(std::collections::HashSet::new());
                if let Some(v) = index_var {
                    self.bind(v);
                }
                self.bind(item_var);
                self.block(body);
                self.scopes.pop();
            }
        }
    }
}
