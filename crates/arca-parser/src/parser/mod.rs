//! Pratt parser and recursive descent parser for Arca.

mod control;
mod decl_fn;
mod decl_mod;
mod decl_types;
mod expr;
mod jsx;
mod prefix;
mod prefix_blocks;
mod stmt;
mod stmt_var;
mod struct_lit;
mod types;

use crate::precedence::Precedence;
use arca_ast::*;
use arca_diagnostics::Diagnostic;
use arca_lexer::{Lexer, Token, TokenKind};

const MAX_PARSE_DEPTH: usize = 256;

pub struct Parser<'a> {
    pub(crate) lexer: Lexer<'a>,
    pub(crate) current_token: Token,
    pub(crate) peek_token: Token,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) file_path: Option<String>,
    pub(crate) depth: usize,
    pub(crate) jsx_mode: bool,
    pub(crate) allow_struct_lit: bool,
}

impl<'a> Parser<'a> {
    pub fn new(mut lexer: Lexer<'a>) -> Self {
        let current_token = lexer.next_token();
        let peek_token = lexer.next_token();
        Self {
            lexer,
            current_token,
            peek_token,
            diagnostics: Vec::new(),
            file_path: None,
            depth: 0,
            jsx_mode: false,
            allow_struct_lit: true,
        }
    }

    pub(crate) fn parse_expr_no_struct_lit(&mut self, precedence: Precedence) -> Option<Expr> {
        let prev = self.allow_struct_lit;
        self.allow_struct_lit = false;
        let res = self.parse_expression(precedence);
        self.allow_struct_lit = prev;
        res
    }

    pub fn with_jsx(mut self, enabled: bool) -> Self {
        self.jsx_mode = enabled;
        self
    }

    pub(crate) fn with_depth<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if self.depth >= MAX_PARSE_DEPTH {
            if self.diagnostics.len() < 8 {
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "Maximum syntax nesting depth ({}) exceeded",
                        MAX_PARSE_DEPTH
                    ))
                    .with_code("E0199")
                    .with_span(self.current_token.span),
                );
            }
            return None;
        }
        self.depth += 1;
        let res = f(self);
        self.depth -= 1;
        res
    }

    pub fn with_file<S: Into<String>>(mut self, file_path: S) -> Self {
        let fp = file_path.into();
        if fp.ends_with(".arcax") {
            self.jsx_mode = true;
        }
        self.file_path = Some(fp);
        self
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub(crate) fn advance(&mut self) {
        self.current_token = std::mem::replace(&mut self.peek_token, self.lexer.next_token());
    }

    pub(crate) fn expect(&mut self, kind: TokenKind) -> bool {
        if self.current_token.kind == kind {
            self.advance();
            true
        } else {
            let diag = Diagnostic::error(format!(
                "Expected token '{}', found '{}'",
                kind, self.current_token.kind
            ))
            .with_code("E0101")
            .with_hint(format!("Insert or replace with '{}'", kind))
            .with_span(self.current_token.span);
            self.diagnostics.push(diag);
            false
        }
    }

    pub fn parse_program(&mut self) -> Program {
        let mut declarations = Vec::new();
        while self.current_token.kind != TokenKind::Eof {
            let stalled_at = self.current_token.span.start;
            if let Some(decl) = self.parse_declaration() {
                declarations.push(decl);
            } else {
                self.recover();
            }
            if self.current_token.kind != TokenKind::Eof
                && self.current_token.span.start == stalled_at
            {
                self.advance();
            }
        }
        Program { declarations }
    }

    fn parse_declaration(&mut self) -> Option<Decl> {
        // Consume leading `@attr` / `@derive(Json, Eq, Show)` / `@needs(Fs, Net)` attributes before a declaration.
        let mut collected_derives: Vec<String> = Vec::new();
        let mut collected_needs: Vec<String> = Vec::new();
        while self.current_token.kind == TokenKind::At {
            self.advance(); // @
            let mut attr_name = String::new();
            while let TokenKind::Identifier(part) = &self.current_token.kind {
                if !attr_name.is_empty() {
                    attr_name.push('.');
                }
                attr_name.push_str(part);
                self.advance();
                if self.current_token.kind == TokenKind::Dot {
                    self.advance();
                } else {
                    break;
                }
            }
            if self.current_token.kind == TokenKind::OpenParen {
                let is_derive = attr_name == "derive";
                let is_needs = attr_name == "needs";
                let mut depth = 0usize;
                while self.current_token.kind != TokenKind::Eof {
                    if self.current_token.kind == TokenKind::OpenParen {
                        depth += 1;
                    } else if self.current_token.kind == TokenKind::CloseParen {
                        depth -= 1;
                        self.advance();
                        if depth == 0 {
                            break;
                        }
                        continue;
                    } else if depth == 1 {
                        if is_derive {
                            if let TokenKind::Identifier(d) = &self.current_token.kind {
                                collected_derives.push(d.clone());
                            }
                        } else if is_needs {
                            if let TokenKind::Identifier(n) = &self.current_token.kind {
                                let mut svc = n.clone();
                                while self.peek_token.kind == TokenKind::Dot {
                                    self.advance(); // dot
                                    self.advance(); // next part
                                    if let TokenKind::Identifier(part) = &self.current_token.kind {
                                        svc.push('.');
                                        svc.push_str(part);
                                    }
                                }
                                collected_needs.push(svc);
                            }
                        }
                    }
                    self.advance();
                }
            }
        }
        let mut decl = match &self.current_token.kind {
            TokenKind::Struct | TokenKind::Class | TokenKind::Actor => self.parse_struct_decl(),
            TokenKind::Impl => self.parse_impl_decl(),
            TokenKind::Extend => self.parse_extend_decl(),
            TokenKind::Enum | TokenKind::ErrorKw => self.parse_enum_decl(),
            TokenKind::Capability | TokenKind::Interface => self.parse_capability_decl(),
            TokenKind::Fn | TokenKind::Function => self.parse_fn_decl().map(Decl::Fn),
            TokenKind::Test | TokenKind::Bench => self.parse_test_decl(),
            TokenKind::Extern => self.parse_extern_decl(),
            TokenKind::Import => self.parse_import_decl(),
            TokenKind::Let | TokenKind::Const => self.parse_top_var_decl(),
            TokenKind::Export => {
                let start_span = self.current_token.span;
                self.advance();
                if self.current_token.kind == TokenKind::OpenBrace
                    || self.current_token.kind == TokenKind::Star
                {
                    self.parse_reexport_decl(start_span)
                } else {
                    let inner = self.parse_declaration()?;
                    let end_span = inner_decl_span(&inner);
                    Some(Decl::Export {
                        decl: Box::new(inner),
                        span: Span::new(
                            start_span.start,
                            end_span.end,
                            start_span.start_loc,
                            end_span.end_loc,
                        ),
                    })
                }
            }
            _ => {
                let diag = Diagnostic::error(format!(
                    "Unexpected top-level token '{}'",
                    self.current_token.kind
                ))
                .with_code("E0102")
                .with_span(self.current_token.span);
                self.diagnostics.push(diag);
                return None;
            }
        };
        if !collected_derives.is_empty() {
            match &mut decl {
                Some(Decl::Struct { derives, .. }) => *derives = collected_derives,
                Some(Decl::Export { decl: inner, .. }) => {
                    if let Decl::Struct { derives, .. } = inner.as_mut() {
                        *derives = collected_derives;
                    }
                }
                _ => {}
            }
        }
        if !collected_needs.is_empty() {
            match &mut decl {
                Some(Decl::Fn(f)) => f.needs.extend(collected_needs),
                Some(Decl::Export { decl: inner, .. }) => {
                    if let Decl::Fn(f) = inner.as_mut() {
                        f.needs.extend(collected_needs);
                    }
                }
                _ => {}
            }
        }
        decl
    }

    fn recover(&mut self) {
        while self.current_token.kind != TokenKind::Eof {
            match self.current_token.kind {
                TokenKind::Semicolon | TokenKind::CloseBrace => {
                    self.advance();
                    break;
                }
                TokenKind::Struct
                | TokenKind::Class
                | TokenKind::Extend
                | TokenKind::Enum
                | TokenKind::ErrorKw
                | TokenKind::Actor
                | TokenKind::Fn
                | TokenKind::Function
                | TokenKind::Import
                | TokenKind::Export
                | TokenKind::Spawn
                | TokenKind::Group => break,
                _ => self.advance(),
            }
        }
    }
}

fn inner_decl_span(decl: &Decl) -> Span {
    match decl {
        Decl::Struct { span, .. }
        | Decl::Extend { span, .. }
        | Decl::Enum { span, .. }
        | Decl::Capability { span, .. }
        | Decl::Const { span, .. }
        | Decl::Import { span, .. }
        | Decl::Export { span, .. }
        | Decl::Extern { span, .. } => *span,
        Decl::Fn(f) => f.span,
    }
}

pub(crate) fn binary_operator_text(kind: &TokenKind) -> Option<&'static str> {
    Some(match kind {
        TokenKind::Plus => "+",
        TokenKind::Minus => "-",
        TokenKind::Star => "*",
        TokenKind::Slash => "/",
        TokenKind::Percent => "%",
        TokenKind::Ampersand => "&",
        TokenKind::Pipe => "|",
        TokenKind::Caret => "^",
        TokenKind::Shl => "<<",
        TokenKind::Shr => ">>",
        TokenKind::Equal => "==",
        TokenKind::StrictEqual => "===",
        TokenKind::NotEqual => "!=",
        TokenKind::StrictNotEqual => "!==",
        TokenKind::Less => "<",
        TokenKind::LessEqual => "<=",
        TokenKind::Greater => ">",
        TokenKind::GreaterEqual => ">=",
        TokenKind::And => "&&",
        TokenKind::Or => "||",
        _ => return None,
    })
}
