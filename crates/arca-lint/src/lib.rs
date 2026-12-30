//! AST-based Linter for `.arca` and `.arcax` files.
//!
//! Enforces Rules of Hooks (`ARCA-HOOK-001`), list `key` prop (`ARCA-JSX-001`),
//! Tailwind utility validation (`ARCA-TW-001`), declarative `.arcax` discipline
//! (`ARCA-UI-001`), readability/style rules (`ARCA-STYLE-001..003`), and unused
//! locals (`ARCA-DEAD-001`).

use arca_ast::*;
use arca_hir::validate_tw_classes;
use arca_lexer::Lexer;
use arca_parser::Parser;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LintFinding {
    pub code: String,
    pub severity: Severity,
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub message: String,
    pub hint: Option<String>,
}

/// Lint a single `.arca` or `.arcax` source string.
pub fn lint_source(file_path: &str, source: &str) -> Vec<LintFinding> {
    let is_arcax = file_path.ends_with(".arcax");
    let mut findings = Vec::new();

    // Line-level rule: ARCA-STYLE-001 (semicolon packing on a single line)
    check_semicolon_packing(file_path, source, &mut findings);

    let mut parser = Parser::new(Lexer::new(source)).with_file(file_path);
    let program = parser.parse_program();
    for d in parser.diagnostics() {
        let (line, col) = d.span.map_or((1, 1), |s| (s.start_loc.line, s.start_loc.column));
        findings.push(LintFinding {
            code: d.code.clone().unwrap_or_else(|| "E0100".into()),
            severity: Severity::Error,
            file: file_path.to_string(),
            line,
            column: col,
            message: d.message.clone(),
            hint: d.hint.clone(),
        });
    }

    let mut ctx = LintCtx {
        file: file_path,
        is_arcax,
        findings: &mut findings,
    };
    ctx.check_program(&program);

    findings.sort_by(|a, b| (a.line, a.column, &a.code).cmp(&(b.line, b.column, &b.code)));
    findings
}

/// Recursively lint a file or directory (`.arca` and `.arcax`).
pub fn lint_path(target: &Path) -> Vec<LintFinding> {
    let mut files = Vec::new();
    collect_source_files(target, &mut files);
    let mut all = Vec::new();
    for f in files {
        if let Ok(src) = fs::read_to_string(&f) {
            all.extend(lint_source(&f.to_string_lossy(), &src));
        }
    }
    all
}

pub fn collect_source_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        if is_arca_file(path) {
            out.push(path.to_path_buf());
        }
        return;
    }
    let Ok(entries) = fs::read_dir(path) else { return };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if fname.starts_with('.') || matches!(fname, "target" | "build" | "vendor" | "node_modules") {
            continue;
        }
        if p.is_dir() {
            collect_source_files(&p, out);
        } else if is_arca_file(&p) {
            out.push(p);
        }
    }
}

fn is_arca_file(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()), Some("arca" | "arcax"))
}

fn check_semicolon_packing(file: &str, source: &str, out: &mut Vec<LintFinding>) {
    for (idx, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") || trimmed.starts_with("for ") {
            continue;
        }
        // Count semicolons outside string/template literals & line comments
        let mut in_str = false;
        let mut in_tpl = false;
        let mut esc = false;
        let mut prev = '\0';
        let mut semis = 0usize;
        let mut last_semi_col = 0usize;
        let mut has_code_after_semi = false;
        for (col, ch) in line.chars().enumerate() {
            if esc {
                esc = false;
                prev = ch;
                continue;
            }
            if !in_str && !in_tpl && prev == '/' && ch == '/' {
                break;
            }
            if ch == '\\' && (in_str || in_tpl) {
                esc = true;
                prev = ch;
                continue;
            }
            if ch == '"' && !in_tpl {
                in_str = !in_str;
            } else if ch == '`' && !in_str {
                in_tpl = !in_tpl;
            } else if !in_str && !in_tpl {
                if ch == ';' {
                    semis += 1;
                    last_semi_col = col + 1;
                } else if semis > 0 && !ch.is_whitespace() && ch != '}' {
                    has_code_after_semi = true;
                }
            }
            prev = ch;
        }
        if semis >= 2 || (semis == 1 && has_code_after_semi) {
            out.push(LintFinding {
                code: "ARCA-STYLE-001".into(),
                severity: Severity::Warning,
                file: file.to_string(),
                line: idx + 1,
                column: last_semi_col.max(1),
                message: "Multiple statements packed on one line with `;`".into(),
                hint: Some("Split onto separate lines or run `arca fmt`".into()),
            });
        }
    }
}

struct LintCtx<'a> {
    file: &'a str,
    is_arcax: bool,
    findings: &'a mut Vec<LintFinding>,
}

impl<'a> LintCtx<'a> {
    fn emit(&mut self, code: &str, severity: Severity, span: Span, msg: String, hint: Option<String>) {
        self.findings.push(LintFinding {
            code: code.to_string(),
            severity,
            file: self.file.to_string(),
            line: span.start_loc.line.max(1),
            column: span.start_loc.column.max(1),
            message: msg,
            hint,
        });
    }

    fn check_program(&mut self, prog: &Program) {
        for decl in &prog.declarations {
            self.check_decl(decl);
        }
    }

    fn check_decl(&mut self, decl: &Decl) {
        match decl {
            Decl::Export { decl: inner, .. } => self.check_decl(inner),
            Decl::Fn(f) => self.check_fn(f),
            Decl::Struct { methods, .. } | Decl::Extend { methods, .. } => {
                for m in methods {
                    self.check_fn(m);
                }
            }
            _ => {}
        }
    }

    fn check_fn(&mut self, f: &FnDecl) {
        // ARCA-STYLE-002: too many parameters (> 8)
        if f.params.len() > 8 {
            self.emit(
                "ARCA-STYLE-002",
                Severity::Warning,
                f.span,
                format!("Function `{}` has {} parameters (max recommended: 8)", f.name, f.params.len()),
                Some("Group parameters into a typed `Props` struct with `{ ... }: Props` destructuring".into()),
            );
        }

        // ARCA-STYLE-003: oversized function (> 150 lines)
        let fn_lines = f.span.end_loc.line.saturating_sub(f.span.start_loc.line) + 1;
        if fn_lines > 150 {
            self.emit(
                "ARCA-STYLE-003",
                Severity::Warning,
                f.span,
                format!("Function `{}` is {} lines long (max recommended: 150)", f.name, fn_lines),
                Some("Extract reusable subcomponents or helper functions".into()),
            );
        }

        // ARCA-DEAD-001: collect local declarations and identifier references
        let mut declared_locals: Vec<(String, Span)> = Vec::new();
        let mut used_idents: HashSet<String> = HashSet::new();
        collect_used_in_block(&f.body, &mut used_idents);
        collect_locals_in_block(&f.body, &mut declared_locals);
        for (lname, lspan) in declared_locals {
            if !lname.starts_with('_') && !used_idents.contains(&lname) {
                self.emit(
                    "ARCA-DEAD-001",
                    Severity::Warning,
                    lspan,
                    format!("Unused local variable `{}` in `{}`", lname, f.name),
                    Some(format!("Prefix with `_{}` or remove unused binding", lname)),
                );
            }
        }

        self.check_block(&f.body, false, false);
    }

    fn check_block(&mut self, block: &BlockExpr, in_cond_or_loop: bool, in_list_map: bool) {
        for stmt in &block.statements {
            self.check_stmt(stmt, in_cond_or_loop, in_list_map);
        }
        if let Some(fe) = &block.final_expr {
            self.check_expr(fe, in_cond_or_loop, in_list_map);
        }
    }

    fn check_stmt(&mut self, stmt: &Stmt, in_cond_or_loop: bool, in_list_map: bool) {
        match stmt {
            Stmt::VarDecl { init: Some(e), .. }
            | Stmt::Return { value: Some(e), .. }
            | Stmt::Expr { expr: e, .. } => self.check_expr(e, in_cond_or_loop, in_list_map),
            Stmt::Destructure { init: e, .. }
            | Stmt::ArrayDestructure { init: e, .. }
            | Stmt::Defer { body: e, .. } => self.check_expr(e, in_cond_or_loop, in_list_map),
            Stmt::Assign { value, .. } => {
                self.check_expr(value, in_cond_or_loop, in_list_map);
            }
            _ => {}
        }
    }

    fn check_expr(&mut self, expr: &Expr, in_cond_or_loop: bool, in_list_map: bool) {
        match expr {
            Expr::Call { callee, args, span, .. } => {
                let fn_name = match callee.as_ref() {
                    Expr::Identifier { name, .. } => Some(name.as_str()),
                    Expr::MemberAccess { property, .. } => Some(property.as_str()),
                    _ => None,
                };
                if let Some(name) = fn_name {
                    // ARCA-HOOK-001: Rules of Hooks
                    if is_hook_name(name) && in_cond_or_loop {
                        self.emit(
                            "ARCA-HOOK-001",
                            Severity::Error,
                            *span,
                            format!("React hook `{}` cannot be called conditionally or inside a loop", name),
                            Some("Move hook calls to the top level of your component function".into()),
                        );
                    }
                    // ARCA-UI-001: Ban raw imperative Metal draw calls inside `.arcax`
                    if self.is_arcax && is_raw_imperative_draw(name) {
                        self.emit(
                            "ARCA-UI-001",
                            Severity::Warning,
                            *span,
                            format!("Raw imperative draw call `{}` used in `.arcax` component", name),
                            Some("Use declarative JSX components (`<Row>`, `<Col>`, `<Text>`, `<Button>`) with Tailwind `className` instead".into()),
                        );
                    }
                }
                let is_map_call = matches!(
                    callee.as_ref(),
                    Expr::MemberAccess { property, .. } if matches!(property.as_str(), "map" | "map_indexed")
                ) || matches!(
                    callee.as_ref(),
                    Expr::Identifier { name, .. } if matches!(name.as_str(), "list_map" | "list_map_indexed")
                );
                self.check_expr(callee, in_cond_or_loop, false);
                for a in args {
                    self.check_expr(a, in_cond_or_loop, is_map_call);
                }
            }
            Expr::JsxElement { tag, attrs, children, span, .. } => {
                // ARCA-JSX-001: Missing `key` prop on element returned inside loop / `.map()`
                if in_list_map && tag != "Fragment" {
                    let has_key = attrs.iter().any(|a| {
                        matches!(a, JsxAttr::Named { name, .. } if name == "key")
                    });
                    if !has_key {
                        self.emit(
                            "ARCA-JSX-001",
                            Severity::Warning,
                            *span,
                            format!("JSX element `<{}>` inside list render is missing a `key` prop", tag),
                            Some("Add a stable `key={item.id}` attribute for keyed Fiber reconciliation".into()),
                        );
                    }
                }
                // ARCA-TW-001: Validate static Tailwind classes in `className="..."` / `class="..."`
                for attr in attrs {
                    match attr {
                        JsxAttr::Named { name, value: Some(val), span: aspan } => {
                            if name == "className" || name == "class" {
                                if let Expr::Literal { value: LiteralKind::String(raw), .. } = val {
                                    let unknown = validate_tw_classes(raw);
                                    for bad in unknown {
                                        self.emit(
                                            "ARCA-TW-001",
                                            Severity::Warning,
                                            *aspan,
                                            format!("Unknown Tailwind utility class `{}` in `className`", bad),
                                            Some("Check spelling or use an arbitrary value like `w-[260px]` / `bg-[#18181b]`".into()),
                                        );
                                    }
                                }
                            }
                            self.check_expr(val, in_cond_or_loop, false);
                        }
                        JsxAttr::Spread { expr: e, .. } => self.check_expr(e, in_cond_or_loop, false),
                        _ => {}
                    }
                }
                for ch in children {
                    match ch {
                        JsxChild::Element(e) | JsxChild::Expr(e) => self.check_expr(e, in_cond_or_loop, false),
                        JsxChild::Text(_, _) => {}
                    }
                }
            }
            Expr::JsxFragment { children, .. } => {
                for ch in children {
                    match ch {
                        JsxChild::Element(e) | JsxChild::Expr(e) => self.check_expr(e, in_cond_or_loop, false),
                        JsxChild::Text(_, _) => {}
                    }
                }
            }
            Expr::If { cond, then_branch, else_branch, .. } => {
                self.check_expr(cond, in_cond_or_loop, false);
                self.check_block(then_branch, true, false);
                if let Some(eb) = else_branch {
                    self.check_expr(eb, true, false);
                }
            }
            Expr::Match { value, arms, .. } => {
                self.check_expr(value, in_cond_or_loop, false);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        self.check_expr(g, true, false);
                    }
                    self.check_expr(&arm.body, true, false);
                }
            }
            Expr::Loop { body, .. } => self.check_block(body, true, false),
            Expr::ForLoop { init, cond, update, body, .. } => {
                if let Some(s) = init { self.check_stmt(s, true, false); }
                if let Some(c) = cond { self.check_expr(c, true, false); }
                if let Some(u) = update { self.check_stmt(u, true, false); }
                self.check_block(body, true, true);
            }
            Expr::ForIn { iterable, body, .. } => {
                self.check_expr(iterable, in_cond_or_loop, false);
                self.check_block(body, true, true);
            }
            Expr::Closure { body, .. } => {
                // Inside `.map(item => <Row />)`, propagate `in_list_map` to the returned JSX element!
                self.check_expr(body, false, in_list_map);
            }
            Expr::Block(b)
            | Expr::ComptimeBlock { body: b, .. }
            | Expr::SpawnBlock { body: b, .. }
            | Expr::GroupBlock { body: b, .. }
            | Expr::Provide { body: b, .. } => self.check_block(b, in_cond_or_loop, in_list_map),
            Expr::TryBlock { body, catch_body, .. } => {
                self.check_block(body, in_cond_or_loop, false);
                if let Some(cb) = catch_body {
                    self.check_block(cb, true, false);
                }
            }
            Expr::Binary { left, right, .. } | Expr::NullCoalesce { left, right, .. } => {
                self.check_expr(left, in_cond_or_loop, false);
                self.check_expr(right, in_cond_or_loop, false);
            }
            Expr::Unary { expr: e, .. }
            | Expr::Cast { expr: e, .. }
            | Expr::TryPropagate { expr: e, .. }
            | Expr::Throw { value: e, .. } => self.check_expr(e, in_cond_or_loop, false),
            Expr::MemberAccess { object, .. } => self.check_expr(object, in_cond_or_loop, false),
            Expr::StructLiteral { fields, .. } => {
                for f in fields {
                    if let Some(v) = &f.value {
                        self.check_expr(v, in_cond_or_loop, false);
                    }
                }
            }
            Expr::Array(es) => {
                for e in es {
                    self.check_expr(e, in_cond_or_loop, false);
                }
            }
            Expr::Template { parts, .. } => {
                for p in parts {
                    if let TemplateAstPart::Expr(e) = p {
                        self.check_expr(e, in_cond_or_loop, false);
                    }
                }
            }
            Expr::IntrinsicCall { args, .. } => {
                for a in args {
                    self.check_expr(a, in_cond_or_loop, false);
                }
            }
            Expr::Literal { .. } | Expr::Identifier { .. } => {}
        }
    }
}

fn is_hook_name(name: &str) -> bool {
    if !name.starts_with("use") || name.len() <= 3 {
        return false;
    }
    name.as_bytes()[3].is_ascii_uppercase()
}

fn is_raw_imperative_draw(name: &str) -> bool {
    matches!(
        name,
        "push_quad"
            | "push_quad_ex"
            | "draw_text"
            | "draw_text_wrapped"
            | "draw_icon"
            | "arca_native_push_quad"
            | "arca_native_push_quad_ex"
            | "arca_native_draw_text"
    )
}

fn collect_locals_in_block(b: &BlockExpr, out: &mut Vec<(String, Span)>) {
    for stmt in &b.statements {
        match stmt {
            Stmt::VarDecl { name, span, .. } => out.push((name.clone(), *span)),
            Stmt::ArrayDestructure { names, span, .. } => {
                for n in names {
                    out.push((n.clone(), *span));
                }
            }
            _ => {}
        }
    }
}

fn collect_used_in_block(b: &BlockExpr, out: &mut HashSet<String>) {
    for stmt in &b.statements {
        match stmt {
            Stmt::VarDecl { init: Some(e), .. }
            | Stmt::Return { value: Some(e), .. }
            | Stmt::Expr { expr: e, .. } => collect_used_in_expr(e, out),
            Stmt::Destructure { init: e, .. }
            | Stmt::ArrayDestructure { init: e, .. }
            | Stmt::Defer { body: e, .. } => collect_used_in_expr(e, out),
            Stmt::Assign { target, value, .. } => {
                let root = target.split('.').next().unwrap_or(target);
                out.insert(root.to_string());
                collect_used_in_expr(value, out);
            }
            _ => {}
        }
    }
    if let Some(fe) = &b.final_expr {
        collect_used_in_expr(fe, out);
    }
}

fn collect_used_in_expr(e: &Expr, out: &mut HashSet<String>) {
    match e {
        Expr::Identifier { name, .. } => { out.insert(name.clone()); }
        Expr::Binary { left, right, .. } | Expr::NullCoalesce { left, right, .. } => {
            collect_used_in_expr(left, out);
            collect_used_in_expr(right, out);
        }
        Expr::Unary { expr: x, .. } | Expr::Cast { expr: x, .. }
        | Expr::TryPropagate { expr: x, .. }
        | Expr::Throw { value: x, .. }
        | Expr::MemberAccess { object: x, .. } => collect_used_in_expr(x, out),
        Expr::Call { callee, args, .. } => {
            collect_used_in_expr(callee, out);
            for a in args { collect_used_in_expr(a, out); }
        }
        Expr::StructLiteral { fields, .. } => {
            for f in fields {
                if let Some(v) = &f.value {
                    collect_used_in_expr(v, out);
                } else {
                    out.insert(f.name.clone());
                }
            }
        }
        Expr::If { cond, then_branch, else_branch, .. } => {
            collect_used_in_expr(cond, out);
            collect_used_in_block(then_branch, out);
            if let Some(eb) = else_branch { collect_used_in_expr(eb, out); }
        }
        Expr::Match { value, arms, .. } => {
            collect_used_in_expr(value, out);
            for arm in arms {
                if let Some(g) = &arm.guard { collect_used_in_expr(g, out); }
                collect_used_in_expr(&arm.body, out);
            }
        }
        Expr::Block(b)
        | Expr::Loop { body: b, .. }
        | Expr::ComptimeBlock { body: b, .. }
        | Expr::SpawnBlock { body: b, .. }
        | Expr::GroupBlock { body: b, .. }
        | Expr::Provide { body: b, .. } => collect_used_in_block(b, out),
        Expr::TryBlock { body, catch_body, .. } => {
            collect_used_in_block(body, out);
            if let Some(cb) = catch_body { collect_used_in_block(cb, out); }
        }
        Expr::Closure { body, .. } => collect_used_in_expr(body, out),
        Expr::ForLoop { init, cond, update, body, .. } => {
            if let Some(Stmt::VarDecl { init: Some(x), .. }) = init.as_deref() { collect_used_in_expr(x, out); }
            if let Some(c) = cond { collect_used_in_expr(c, out); }
            if let Some(Stmt::Assign { target, value, .. }) = update.as_deref() {
                let root = target.split('.').next().unwrap_or(target);
                out.insert(root.to_string());
                collect_used_in_expr(value, out);
            }
            collect_used_in_block(body, out);
        }
        Expr::ForIn { iterable, body, .. } => {
            collect_used_in_expr(iterable, out);
            collect_used_in_block(body, out);
        }
        Expr::Array(es) | Expr::IntrinsicCall { args: es, .. } => {
            for x in es { collect_used_in_expr(x, out); }
        }
        Expr::Template { parts, .. } => {
            for p in parts {
                if let TemplateAstPart::Expr(x) = p { collect_used_in_expr(x, out); }
            }
        }
        Expr::JsxElement { tag, attrs, children, .. } => {
            if let Some((root, _)) = tag.split_once('.') {
                out.insert(root.to_string());
            } else {
                out.insert(tag.clone());
            }
            for a in attrs {
                match a {
                    JsxAttr::Named { value: Some(v), .. } | JsxAttr::Spread { expr: v, .. } => {
                        collect_used_in_expr(v, out);
                    }
                    _ => {}
                }
            }
            for ch in children {
                match ch {
                    JsxChild::Element(x) | JsxChild::Expr(x) => collect_used_in_expr(x, out),
                    JsxChild::Text(_, _) => {}
                }
            }
        }
        Expr::JsxFragment { children, .. } => {
            for ch in children {
                match ch {
                    JsxChild::Element(x) | JsxChild::Expr(x) => collect_used_in_expr(x, out),
                    JsxChild::Text(_, _) => {}
                }
            }
        }
        Expr::Literal { .. } => {}
    }
}
