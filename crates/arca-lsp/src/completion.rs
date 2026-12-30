//! Context-aware completion helpers (keywords, dot member/enum completion, imports, locals).

use crate::analysis::{
    collect_related_docs, format_fn_sig, infer_var_type, receiver_before_dot, unwrap_decl,
};
use crate::CompletionItem;
use arca_ast::{Decl, Stmt};
use arca_lexer::Lexer;
use arca_parser::Parser;
use std::collections::HashMap;

pub(crate) fn complete_items(
    documents: &HashMap<String, String>,
    uri: &str,
    line: usize,
    character: usize,
) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    let Some(source) = documents.get(uri) else {
        return builtin_completions();
    };
    let line_text = source.lines().nth(line).unwrap_or("");
    let prefix: String = line_text.chars().take(character).collect();
    let trimmed_prefix = prefix.trim_end();
    let is_dot = trimmed_prefix.ends_with('.');

    let ast = Parser::new(Lexer::new(source)).parse_program();
    let related = collect_related_docs(documents, uri, &ast);
    let mut all_decls: Vec<Decl> = ast.declarations.clone();
    for (_, rsrc) in &related {
        let rast = Parser::new(Lexer::new(rsrc)).parse_program();
        all_decls.extend(rast.declarations);
    }

    if is_dot {
        if let Some(recv) = receiver_before_dot(trimmed_prefix) {
            let target_type = infer_var_type(&all_decls, &recv).unwrap_or_else(|| recv.clone());
            for d in &all_decls {
                match unwrap_decl(d) {
                    Decl::Enum { name, variants, .. } if *name == recv => {
                        for v in variants {
                            items.push(CompletionItem {
                                label: v.name.clone(),
                                detail: format!("{}.{}", name, v.name),
                                kind: "EnumMember",
                            });
                        }
                    }
                    Decl::Struct { name, fields, methods, .. } if *name == target_type => {
                        for f in fields {
                            items.push(CompletionItem {
                                label: f.name.clone(),
                                detail: format!("{}.{}: {}", name, f.name, f.type_ann),
                                kind: "Field",
                            });
                        }
                        for m in methods {
                            items.push(CompletionItem {
                                label: m.name.clone(),
                                detail: format_fn_sig(&format!("{}.", name), m),
                                kind: "Method",
                            });
                        }
                    }
                    Decl::Extend { target_name, methods, .. } if *target_name == target_type => {
                        for m in methods {
                            items.push(CompletionItem {
                                label: m.name.clone(),
                                detail: format_fn_sig(&format!("{}.", target_name), m),
                                kind: "Method",
                            });
                        }
                    }
                    _ => {}
                }
            }
            if !items.is_empty() {
                return items;
            }
        }
    }

    items.extend(builtin_completions());
    for d in &all_decls {
        match unwrap_decl(d) {
            Decl::Struct { name, .. } => items.push(CompletionItem {
                label: name.clone(),
                detail: format!("struct {}", name),
                kind: "Struct",
            }),
            Decl::Enum { name, .. } => items.push(CompletionItem {
                label: name.clone(),
                detail: format!("enum {}", name),
                kind: "Enum",
            }),
            Decl::Capability { name, .. } => items.push(CompletionItem {
                label: name.clone(),
                detail: format!("interface {}", name),
                kind: "Interface",
            }),
            Decl::Const { name, type_ann, .. } => items.push(CompletionItem {
                label: name.clone(),
                detail: match type_ann {
                    Some(t) => format!("const {}: {}", name, t),
                    None => format!("const {}", name),
                },
                kind: "Constant",
            }),
            Decl::Fn(f) => {
                items.push(CompletionItem {
                    label: f.name.clone(),
                    detail: format_fn_sig("", f),
                    kind: "Function",
                });
                for p in &f.params {
                    items.push(CompletionItem {
                        label: p.name.clone(),
                        detail: format!("{}: {}", p.name, p.type_ann),
                        kind: "Variable",
                    });
                }
                for s in &f.body.statements {
                    if let Stmt::VarDecl { name, type_ann, .. } = s {
                        let detail = type_ann.as_ref().map(|t| format!("{}", t)).unwrap_or_else(|| "local".into());
                        items.push(CompletionItem {
                            label: name.clone(),
                            detail,
                            kind: "Variable",
                        });
                    }
                }
            }
            _ => {}
        }
    }
    items
}

fn builtin_completions() -> Vec<CompletionItem> {
    let keywords = [
        "fn", "let", "mut", "const", "struct", "extend", "enum", "interface",
        "implements", "match", "if", "else", "while", "loop", "break", "continue",
        "return", "defer", "spawn", "fail", "import", "export", "test",
    ];
    let mut out: Vec<CompletionItem> = keywords
        .into_iter()
        .map(|kw| CompletionItem {
            label: kw.into(),
            detail: "keyword".into(),
            kind: "Keyword",
        })
        .collect();
    out.push(CompletionItem { label: "println".into(), detail: "fn println(val)".into(), kind: "Function" });
    out.push(CompletionItem { label: "print".into(), detail: "fn print(val)".into(), kind: "Function" });
    out
}
