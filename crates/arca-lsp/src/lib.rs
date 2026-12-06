//! Arca Language Server Protocol Engine (`arca-lsp`).

pub mod analysis;
pub mod completion;
pub mod daemon;

use analysis::{cross_file_definition, is_ident, merge_imported_decls, semantic_hover};
use completion::complete_items;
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
        complete_items(&self.documents, uri, line, character)
    }

    pub fn get_hover(&self, uri: &str, line: usize, character: usize) -> Option<HoverInfo> {
        let word = self.word_at(uri, line, character);
        semantic_hover(&self.documents, uri, line, character, word)
    }

    pub fn word_at(&self, uri: &str, line: usize, character: usize) -> Option<String> {
        let source = self.documents.get(uri)?;
        let line_text = source.lines().nth(line)?;
        let chars: Vec<char> = line_text.chars().collect();
        if chars.is_empty() {
            return None;
        }
        let mut idx = character.min(chars.len().saturating_sub(1));
        if !is_ident(chars[idx]) && idx > 0 && is_ident(chars[idx - 1]) {
            idx -= 1;
        }
        if !is_ident(chars[idx]) {
            return None;
        }
        let mut start = idx;
        while start > 0 && is_ident(chars[start - 1]) {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < chars.len() && is_ident(chars[end]) {
            end += 1;
        }
        Some(chars[start..end].iter().collect())
    }

    pub fn go_to_definition(&self, uri: &str, symbol: &str) -> Option<(String, usize)> {
        cross_file_definition(&self.documents, uri, symbol)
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

            let merged = merge_imported_decls(&self.documents, uri, ast);
            let lowerer = Lowerer::new();
            let hir = lowerer.lower_program(&merged);
            let mut checker = TypeChecker::new();
            checker.check_program(&hir)
        } else {
            Vec::new()
        }
    }
}
