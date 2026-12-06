//! Arca Language Server Protocol Engine (`arca-lsp`).

pub mod daemon;

use arca_ast::{Decl, Expr, Stmt, TypeAnnotation};
use arca_diagnostics::Diagnostic;
use arca_fmt::ArcaFormatter;
use arca_hir::Lowerer;
use arca_lexer::Lexer;
use arca_parser::Parser;
use arca_typechecker::TypeChecker;
use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize)]
pub struct CompletionItem {
    pub label: String,
    pub detail: String,
    pub kind: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct HoverInfo {
    pub contents: String,
}

pub struct LspServer {
    documents: HashMap<String, String>,
}

impl Default for LspServer {
    fn default() -> Self {
        Self::new()
    }
}

impl LspServer {
    pub fn new() -> Self {
        Self {
            documents: HashMap::new(),
        }
    }

    pub fn open_document(&mut self, uri: String, text: String) {
        self.documents.insert(uri, text);
    }

    pub fn get_completion(&self, uri: &str, line: usize, character: usize) -> Vec<CompletionItem> {
        let mut items = Vec::new();
        if let Some(source) = self.documents.get(uri) {
            let line_text = source.lines().nth(line).unwrap_or("");
            let prefix: String = line_text.chars().take(character).collect();
            let trimmed_prefix = prefix.trim_end();
            let is_dot = trimmed_prefix.ends_with('.');

            let ast = Parser::new(Lexer::new(source)).parse_program();
            let target_struct = if is_dot {
                let recv = receiver_ident_before_dot(trimmed_prefix);
                recv.and_then(|name| infer_receiver_struct(&ast.declarations, &name))
            } else {
                None
            };

            for decl in &ast.declarations {
                match decl {
                    Decl::Struct { name, fields, methods, .. } => {
                        if is_dot {
                            if target_struct.as_deref().map_or(true, |t| t == name) {
                                for f in fields {
                                    items.push(CompletionItem {
                                        label: f.name.clone(),
                                        detail: format!("{}.{}", name, f.name),
                                        kind: "Field",
                                    });
                                }
                                for m in methods {
                                    items.push(CompletionItem {
                                        label: m.name.clone(),
                                        detail: format!("fn {}.{}(...)", name, m.name),
                                        kind: "Method",
                                    });
                                }
                            }
                        } else {
                            items.push(CompletionItem {
                                label: name.clone(),
                                detail: format!("struct {}", name),
                                kind: "Struct",
                            });
                        }
                    }
                    Decl::Extend { target_name, methods, .. } if is_dot => {
                        if target_struct.as_deref().map_or(true, |t| t == target_name) {
                            for m in methods {
                                items.push(CompletionItem {
                                    label: m.name.clone(),
                                    detail: format!("fn {}.{}(...)", target_name, m.name),
                                    kind: "Method",
                                });
                            }
                        }
                    }
                    Decl::Fn(f) if !is_dot => {
                        items.push(CompletionItem {
                            label: f.name.clone(),
                            detail: format!("fn {}(...)", f.name),
                            kind: "Function",
                        });
                    }
                    _ => {}
                }
            }
            if is_dot && !items.is_empty() {
                return items;
            }
        }

        let mut all = vec![
            CompletionItem { label: "Array<T>".into(), detail: "Generic container array".into(), kind: "Class" },
            CompletionItem { label: "Map<K, V>".into(), detail: "Hash map dictionary".into(), kind: "Class" },
            CompletionItem { label: "println".into(), detail: "fn println(val: any)".into(), kind: "Function" },
            CompletionItem { label: "try".into(), detail: "Error propagation block".into(), kind: "Keyword" },
        ];
        all.extend(items);
        all
    }

    pub fn get_hover(&self, uri: &str, line: usize, _character: usize) -> Option<HoverInfo> {
        if let Some(source) = self.documents.get(uri) {
            if let Some(src_line) = source.lines().nth(line) {
                let trimmed = src_line.trim();
                if !trimmed.is_empty() {
                    return Some(HoverInfo {
                        contents: format!("```arca\n{}\n```", trimmed),
                    });
                }
            }
        }
        Some(HoverInfo {
            contents: "Arca Standard Built-in Primitive / Signature".into(),
        })
    }

    pub fn word_at(&self, uri: &str, line: usize, character: usize) -> Option<String> {
        let source = self.documents.get(uri)?;
        let line_text = source.lines().nth(line)?;
        let chars: Vec<char> = line_text.chars().collect();
        if chars.is_empty() {
            return None;
        }
        let mut idx = character.min(chars.len().saturating_sub(1));
        if !is_ident_char(chars[idx]) && idx > 0 && is_ident_char(chars[idx - 1]) {
            idx -= 1;
        }
        if !is_ident_char(chars[idx]) {
            return None;
        }
        let mut start = idx;
        while start > 0 && is_ident_char(chars[start - 1]) {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < chars.len() && is_ident_char(chars[end]) {
            end += 1;
        }
        Some(chars[start..end].iter().collect())
    }

    pub fn go_to_definition(&self, uri: &str, symbol: &str) -> Option<(String, usize)> {
        let source = self.documents.get(uri)?;
        let patterns = [
            format!("fn {}", symbol),
            format!("export fn {}", symbol),
            format!("struct {}", symbol),
            format!("export struct {}", symbol),
            format!("interface {}", symbol),
            format!("enum {}", symbol),
        ];
        for (idx, line) in source.lines().enumerate() {
            if patterns.iter().any(|p| line.contains(p)) {
                return Some((uri.to_string(), idx));
            }
        }
        None
    }

    pub fn format_document(&self, uri: &str) -> Result<String, String> {
        if let Some(source) = self.documents.get(uri) {
            let formatter = ArcaFormatter::new();
            Ok(formatter.format_source(source.clone()))
        } else {
            Err("Document not found".into())
        }
    }

    pub fn diagnose(&self, uri: &str) -> Vec<Diagnostic> {
        if let Some(source) = self.documents.get(uri) {
            let lexer = Lexer::new(source);
            let mut parser = Parser::new(lexer).with_file(uri);
            let ast = parser.parse_program();

            if !parser.diagnostics().is_empty() {
                return parser.diagnostics().to_vec();
            }

            let lowerer = Lowerer::new();
            let hir = lowerer.lower_program(&ast);
            let mut checker = TypeChecker::new();
            checker.check_program(&hir)
        } else {
            Vec::new()
        }
    }
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn receiver_ident_before_dot(trimmed_prefix: &str) -> Option<String> {
    let before = trimmed_prefix.strip_suffix('.')?.trim_end();
    let ident: String = before
        .chars()
        .rev()
        .take_while(|c| is_ident_char(*c))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if ident.is_empty() { None } else { Some(ident) }
}

fn infer_receiver_struct(decls: &[Decl], var_name: &str) -> Option<String> {
    for decl in decls {
        if let Decl::Fn(f) = decl {
            for p in &f.params {
                if p.name == var_name {
                    if let TypeAnnotation::Named(t) = &p.type_ann {
                        return Some(t.clone());
                    }
                }
            }
            for stmt in &f.body.statements {
                if let Stmt::VarDecl { name, type_ann, init, .. } = stmt {
                    if name == var_name {
                        if let Some(TypeAnnotation::Named(t)) = type_ann {
                            return Some(t.clone());
                        }
                        if let Some(Expr::StructLiteral { name: sname, .. }) = init {
                            return Some(sname.clone());
                        }
                    }
                }
            }
        }
    }
    None
}
