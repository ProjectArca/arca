//! Semantic hover, cross-file go-to-definition, and import-aware AST resolution for `arca-lsp`.

use crate::HoverInfo;
use arca_ast::{Decl, EnumVariantDef, Expr, FieldDef, FnDecl, Program, Stmt};
use arca_lexer::Lexer;
use arca_parser::Parser;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn unwrap_decl(decl: &Decl) -> &Decl {
    match decl {
        Decl::Export { decl, .. } => unwrap_decl(decl),
        other => other,
    }
}

fn uri_to_path(uri: &str) -> Option<PathBuf> {
    uri.strip_prefix("file://").map(PathBuf::from)
}

fn path_to_uri(path: &Path) -> String {
    let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    format!("file://{}", canon.display())
}

fn find_library_dir(from_file: &Path) -> Option<PathBuf> {
    let mut cur = from_file.parent();
    while let Some(dir) = cur {
        let direct = dir.join("library");
        if direct.join("std/string.arca").exists() {
            return Some(direct);
        }
        let nested = dir.join("arca/library");
        if nested.join("std/string.arca").exists() {
            return Some(nested);
        }
        cur = dir.parent();
    }
    None
}

pub(crate) fn collect_related_docs(
    documents: &HashMap<String, String>,
    uri: &str,
    ast: &Program,
) -> Vec<(String, String)> {
    let mut related = Vec::new();
    let base_path = uri_to_path(uri);
    for decl in &ast.declarations {
        if let Decl::Import { source: imp, .. } = unwrap_decl(decl) {
            if imp.starts_with("./") || imp.starts_with("../") {
                if let Some(ref fp) = base_path {
                    if let Some(parent) = fp.parent() {
                        let cand = parent.join(if imp.ends_with(".arca") {
                            imp.clone()
                        } else {
                            format!("{}.arca", imp)
                        });
                        let cand_uri = path_to_uri(&cand);
                        if let Some(txt) = documents.get(&cand_uri) {
                            related.push((cand_uri, txt.clone()));
                            continue;
                        }
                        let suffix = format!("/{}.arca", imp.trim_start_matches("./"));
                        if let Some((k, v)) = documents.iter().find(|(k, _)| k.ends_with(&suffix)) {
                            related.push((k.clone(), v.clone()));
                            continue;
                        }
                        if cand.is_file() {
                            if let Ok(txt) = fs::read_to_string(&cand) {
                                related.push((cand_uri, txt));
                            }
                        }
                    }
                }
            } else if let Some(ref fp) = base_path {
                if let Some(lib_dir) = find_library_dir(fp) {
                    if let Some(rest) = imp.strip_prefix("std/") {
                        let cand = lib_dir.join("std").join(format!("{}.arca", rest));
                        if cand.is_file() {
                            if let Ok(txt) = fs::read_to_string(&cand) {
                                related.push((path_to_uri(&cand), txt));
                            }
                        }
                    }
                }
            }
        }
    }
    related
}

pub(crate) fn merge_imported_decls(
    documents: &HashMap<String, String>,
    uri: &str,
    mut ast: Program,
) -> Program {
    let related = collect_related_docs(documents, uri, &ast);
    if related.is_empty() {
        return ast;
    }
    let mut merged = Vec::new();
    for (_, rsrc) in related {
        let rast = Parser::new(Lexer::new(&rsrc)).parse_program();
        for d in rast.declarations {
            if !matches!(unwrap_decl(&d), Decl::Import { .. }) {
                merged.push(d);
            }
        }
    }
    for d in ast.declarations.drain(..) {
        if !matches!(unwrap_decl(&d), Decl::Import { .. }) {
            merged.push(d);
        }
    }
    ast.declarations = merged;
    ast
}

pub(crate) fn format_fn_sig(prefix: &str, f: &FnDecl) -> String {
    let params: Vec<String> = f.params.iter().map(|p| format!("{}: {}", p.name, p.type_ann)).collect();
    let ret = f.return_type.as_ref().map(|t| format!(" -> {}", t)).unwrap_or_default();
    format!("{}fn {}({}){}", prefix, f.name, params.join(", "), ret)
}

fn format_struct_hover(name: &str, fields: &[FieldDef]) -> String {
    if fields.is_empty() {
        return format!("struct {} {{}}", name);
    }
    let body: Vec<String> = fields.iter().map(|f| format!("    {}: {}", f.name, f.type_ann)).collect();
    format!("struct {} {{\n{}\n}}", name, body.join("\n"))
}

fn format_enum_hover(name: &str, variants: &[EnumVariantDef]) -> String {
    let items: Vec<String> = variants
        .iter()
        .map(|v| {
            if v.payload.is_empty() {
                v.name.clone()
            } else {
                let ps: Vec<String> = v.payload.iter().map(|t| format!("{}", t)).collect();
                format!("{}({})", v.name, ps.join(", "))
            }
        })
        .collect();
    format!("enum {} {{ {} }}", name, items.join(", "))
}

pub(crate) fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

pub(crate) fn receiver_before_dot(trimmed_prefix: &str) -> Option<String> {
    let before = trimmed_prefix.strip_suffix('.')?.trim_end();
    let ident: String = before
        .chars()
        .rev()
        .take_while(|c| is_ident(*c))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if ident.is_empty() { None } else { Some(ident) }
}

fn receiver_ident_before(line_text: &str, character: usize) -> Option<(String, String)> {
    let chars: Vec<char> = line_text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let idx = character.min(chars.len().saturating_sub(1));
    let mut start = idx;
    while start > 0 && is_ident(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx;
    while end < chars.len() && is_ident(chars[end]) {
        end += 1;
    }
    let member: String = chars[start..end].iter().collect();
    let prefix: String = chars[..start].iter().collect();
    let recv = receiver_before_dot(prefix.trim_end())?;
    if member.is_empty() { None } else { Some((recv, member)) }
}

pub(crate) fn infer_var_type(decls: &[Decl], var_name: &str) -> Option<String> {
    for d in decls {
        if let Decl::Fn(f) = unwrap_decl(d) {
            if let Some(t) = infer_var_in_fn(f, var_name) {
                return Some(t);
            }
        }
    }
    None
}

fn infer_var_in_fn(f: &FnDecl, var_name: &str) -> Option<String> {
    for p in &f.params {
        if p.name == var_name {
            return Some(format!("{}", p.type_ann));
        }
    }
    for stmt in &f.body.statements {
        if let Stmt::VarDecl { name, type_ann, init, .. } = stmt {
            if name == var_name {
                if let Some(t) = type_ann {
                    return Some(format!("{}", t));
                }
                if let Some(Expr::StructLiteral { name: sname, .. }) = init {
                    return Some(sname.clone());
                }
                if let Some(Expr::Literal { value, .. }) = init {
                    return Some(match value {
                        arca_ast::LiteralKind::Int(_) => "i64".into(),
                        arca_ast::LiteralKind::Float(_) => "f64".into(),
                        arca_ast::LiteralKind::Bool(_) => "bool".into(),
                        arca_ast::LiteralKind::String(_) => "string".into(),
                        arca_ast::LiteralKind::Char(_) => "char".into(),
                        arca_ast::LiteralKind::None => "none".into(),
                    });
                }
            }
        }
    }
    None
}

pub(crate) fn semantic_hover(
    documents: &HashMap<String, String>,
    uri: &str,
    line: usize,
    character: usize,
    word: Option<String>,
) -> Option<HoverInfo> {
    let source = documents.get(uri)?;
    let line_text = source.lines().nth(line).unwrap_or("");
    let ast = Parser::new(Lexer::new(source)).parse_program();
    let related = collect_related_docs(documents, uri, &ast);

    let mut all_decls: Vec<Decl> = ast.declarations.clone();
    for (_, rsrc) in &related {
        let rast = Parser::new(Lexer::new(rsrc)).parse_program();
        all_decls.extend(rast.declarations);
    }

    if let Some((recv, member)) = receiver_ident_before(line_text, character) {
        let recv_type = infer_var_type(&all_decls, &recv).unwrap_or_else(|| recv.clone());
        for d in &all_decls {
            match unwrap_decl(d) {
                Decl::Enum { name, variants, .. } if *name == recv => {
                    if let Some(v) = variants.iter().find(|v| v.name == member) {
                        let ps: Vec<String> = v.payload.iter().map(|t| format!("{}", t)).collect();
                        let sig = if ps.is_empty() {
                            format!("{}.{}", name, v.name)
                        } else {
                            format!("{}.{}({})", name, v.name, ps.join(", "))
                        };
                        return Some(HoverInfo { contents: format!("```arca\n{}\n```", sig) });
                    }
                }
                Decl::Struct { name, fields, methods, .. } if *name == recv_type => {
                    if let Some(f) = fields.iter().find(|f| f.name == member) {
                        return Some(HoverInfo { contents: format!("```arca\n{}.{}: {}\n```", name, f.name, f.type_ann) });
                    }
                    if let Some(m) = methods.iter().find(|m| m.name == member) {
                        return Some(HoverInfo { contents: format!("```arca\n{}\n```", format_fn_sig(&format!("{}.", name), m)) });
                    }
                }
                Decl::Extend { target_name, methods, .. } if *target_name == recv_type => {
                    if let Some(m) = methods.iter().find(|m| m.name == member) {
                        return Some(HoverInfo { contents: format!("```arca\n{}\n```", format_fn_sig(&format!("{}.", target_name), m)) });
                    }
                }
                _ => {}
            }
        }
    }

    if let Some(sym) = word {
        for d in &all_decls {
            match unwrap_decl(d) {
                Decl::Fn(f) if f.name == sym => {
                    return Some(HoverInfo { contents: format!("```arca\n{}\n```", format_fn_sig("", f)) });
                }
                Decl::Struct { name, fields, .. } if *name == sym => {
                    return Some(HoverInfo { contents: format!("```arca\n{}\n```", format_struct_hover(name, fields)) });
                }
                Decl::Enum { name, variants, .. } if *name == sym => {
                    return Some(HoverInfo { contents: format!("```arca\n{}\n```", format_enum_hover(name, variants)) });
                }
                Decl::Capability { name, .. } if *name == sym => {
                    return Some(HoverInfo { contents: format!("```arca\ninterface {}\n```", name) });
                }
                Decl::Const { name, type_ann, .. } if *name == sym => {
                    let sig = match type_ann {
                        Some(t) => format!("const {}: {}", name, t),
                        None => format!("const {}", name),
                    };
                    return Some(HoverInfo { contents: format!("```arca\n{}\n```", sig) });
                }
                _ => {}
            }
        }
        if let Some(ty) = infer_var_type(&all_decls, &sym) {
            return Some(HoverInfo { contents: format!("```arca\nlet {}: {}\n```", sym, ty) });
        }
    }

    let trimmed = line_text.trim();
    if !trimmed.is_empty() {
        return Some(HoverInfo { contents: format!("```arca\n{}\n```", trimmed) });
    }
    None
}

fn find_symbol_line(source: &str, symbol: &str) -> Option<usize> {
    let patterns = [
        format!("fn {}(", symbol),
        format!("fn {}<", symbol),
        format!("struct {} ", symbol),
        format!("struct {}{{", symbol),
        format!("struct {}<", symbol),
        format!("interface {} ", symbol),
        format!("enum {} ", symbol),
        format!("let {} ", symbol),
        format!("let {}: ", symbol),
        format!("let mut {} ", symbol),
        format!("let mut {}: ", symbol),
        format!("const {} ", symbol),
        format!("const {}: ", symbol),
    ];
    for (idx, line) in source.lines().enumerate() {
        if patterns.iter().any(|p| line.contains(p)) {
            return Some(idx);
        }
    }
    None
}

pub(crate) fn cross_file_definition(
    documents: &HashMap<String, String>,
    uri: &str,
    symbol: &str,
) -> Option<(String, usize)> {
    let source = documents.get(uri)?;
    if let Some(line) = find_symbol_line(source, symbol) {
        return Some((uri.to_string(), line));
    }
    let ast = Parser::new(Lexer::new(source)).parse_program();
    for (imp_uri, imp_src) in collect_related_docs(documents, uri, &ast) {
        if let Some(line) = find_symbol_line(&imp_src, symbol) {
            return Some((imp_uri, line));
        }
    }
    for (other_uri, other_src) in documents {
        if other_uri != uri {
            if let Some(line) = find_symbol_line(other_src, symbol) {
                return Some((other_uri.clone(), line));
            }
        }
    }
    None
}
