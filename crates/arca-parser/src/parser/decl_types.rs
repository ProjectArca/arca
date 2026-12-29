//! Struct, impl, extend, and enum declaration parsing.

use super::Parser;
use arca_ast::*;
use arca_diagnostics::Diagnostic;
use arca_lexer::TokenKind;

impl<'a> Parser<'a> {
    pub(crate) fn parse_struct_decl(&mut self) -> Option<Decl> {
        let start_span = self.current_token.span;
        self.advance(); // struct

        let name = match &self.current_token.kind {
            TokenKind::Identifier(id) => id.clone(),
            _ => {
                self.diagnostics.push(
                    Diagnostic::error("Expected struct name identifier")
                        .with_code("E0103")
                        .with_span(self.current_token.span),
                );
                return None;
            }
        };
        self.advance();
        let type_params = self.parse_type_params();

        if self.current_token.kind == TokenKind::Implements {
            self.advance();
            while matches!(self.current_token.kind, TokenKind::Identifier(_)) {
                self.advance();
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }

        if !self.expect(TokenKind::OpenBrace) {
            return None;
        }

        let mut fields = Vec::new();
        let mut methods = Vec::new();

        while self.current_token.kind != TokenKind::CloseBrace
            && self.current_token.kind != TokenKind::Eof
        {
            if self.current_token.kind == TokenKind::Export {
                self.advance();
            }
            let is_static = matches!(&self.current_token.kind, TokenKind::Identifier(s) if s == "static");
            if is_static {
                self.advance();
            }
            if matches!(self.current_token.kind, TokenKind::Fn | TokenKind::Function) {
                if let Some(method) = self.parse_fn_decl() {
                    methods.push(method);
                }
            } else if matches!(self.current_token.kind, TokenKind::Readonly) {
                self.advance(); // skip TS `readonly` field modifier
            } else if let TokenKind::Identifier(field_name) = &self.current_token.kind {
                if matches!(self.peek_token.kind, TokenKind::OpenParen | TokenKind::Less) {
                    // TS-style method inside class/struct without `fn` keyword: `greet(): string { ... }`
                    if let Some(mut method) = self.parse_fn_decl() {
                        if !is_static
                            && method.name != "new"
                            && method.name != "constructor"
                            && !method.params.first().map_or(false, |p| p.name == "self")
                        {
                            let mspan = method.span;
                            method.params.insert(
                                0,
                                ParamDef {
                                    name: "self".into(),
                                    type_ann: TypeAnnotation::Named("Self".into()),
                                    span: mspan,
                                },
                            );
                        }
                        methods.push(method);
                    }
                    continue;
                }
                let fname = field_name.clone();
                let fspan = self.current_token.span;
                self.advance();

                if self.current_token.kind == TokenKind::OpenBrace {
                    let mut depth = 1;
                    while depth > 0 && self.current_token.kind != TokenKind::Eof {
                        self.advance();
                        if self.current_token.kind == TokenKind::OpenBrace {
                            depth += 1;
                        } else if self.current_token.kind == TokenKind::CloseBrace {
                            depth -= 1;
                        }
                    }
                    self.advance();
                    continue;
                }

                if !self.expect(TokenKind::Colon) {
                    break;
                }
                let type_ann = match self.parse_type_annotation() {
                    Some(t) => t,
                    None => break,
                };
                fields.push(FieldDef { name: fname, type_ann, span: fspan });
                if matches!(self.current_token.kind, TokenKind::Comma | TokenKind::Semicolon) {
                    self.advance();
                }
            } else {
                self.advance();
            }
        }

        let end_span = self.current_token.span;
        self.expect(TokenKind::CloseBrace);

        Some(Decl::Struct {
            name,
            type_params,
            derives: Vec::new(),
            fields,
            methods,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_impl_decl(&mut self) -> Option<Decl> {
        let start_span = self.current_token.span;
        self.advance(); // impl

        let target_name = match &self.current_token.kind {
            TokenKind::Identifier(id) => id.clone(),
            _ => {
                self.diagnostics.push(
                    Diagnostic::error("Expected type name after 'impl'")
                        .with_code("E0103")
                        .with_span(self.current_token.span),
                );
                return None;
            }
        };
        self.advance();

        if self.current_token.kind == TokenKind::Implements {
            self.advance();
            while matches!(self.current_token.kind, TokenKind::Identifier(_)) {
                self.advance();
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }

        if !self.expect(TokenKind::OpenBrace) {
            return None;
        }

        let mut methods = Vec::new();
        while self.current_token.kind != TokenKind::CloseBrace
            && self.current_token.kind != TokenKind::Eof
        {
            if self.current_token.kind == TokenKind::Export {
                self.advance();
            }
            if matches!(self.current_token.kind, TokenKind::Fn | TokenKind::Function)
                || (matches!(self.current_token.kind, TokenKind::Identifier(_))
                    && matches!(self.peek_token.kind, TokenKind::OpenParen | TokenKind::Less))
            {
                if let Some(method) = self.parse_fn_decl() {
                    methods.push(method);
                }
            } else {
                self.advance();
            }
        }

        let end_span = self.current_token.span;
        self.expect(TokenKind::CloseBrace);

        Some(Decl::Extend {
            target_name,
            type_params: Vec::new(),
            methods,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_extend_decl(&mut self) -> Option<Decl> {
        let start_span = self.current_token.span;
        self.advance(); // extend

        let target_name = match &self.current_token.kind {
            TokenKind::Identifier(id) => id.clone(),
            _ => {
                self.diagnostics.push(
                    Diagnostic::error("Expected target type identifier after 'extend'")
                        .with_code("E0103")
                        .with_span(self.current_token.span),
                );
                return None;
            }
        };
        self.advance();

        let type_params = self.parse_type_params();

        if !self.expect(TokenKind::OpenBrace) {
            return None;
        }

        let mut methods = Vec::new();
        while self.current_token.kind != TokenKind::CloseBrace
            && self.current_token.kind != TokenKind::Eof
        {
            if self.current_token.kind == TokenKind::Export {
                self.advance();
            }
            if matches!(self.current_token.kind, TokenKind::Fn | TokenKind::Function)
                || (matches!(self.current_token.kind, TokenKind::Identifier(_))
                    && matches!(self.peek_token.kind, TokenKind::OpenParen | TokenKind::Less))
            {
                if let Some(method) = self.parse_fn_decl() {
                    methods.push(method);
                }
            } else {
                self.advance();
            }
        }

        let end_span = self.current_token.span;
        self.expect(TokenKind::CloseBrace);

        Some(Decl::Extend {
            target_name,
            type_params,
            methods,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_enum_decl(&mut self) -> Option<Decl> {
        let start_span = self.current_token.span;
        self.advance(); // enum

        let name = match &self.current_token.kind {
            TokenKind::Identifier(id) => id.clone(),
            _ => return None,
        };
        self.advance();

        if self.current_token.kind == TokenKind::Implements {
            self.advance();
            while matches!(self.current_token.kind, TokenKind::Identifier(_)) {
                self.advance();
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }

        if !self.expect(TokenKind::OpenBrace) {
            return None;
        }

        let mut variants = Vec::new();
        while self.current_token.kind != TokenKind::CloseBrace
            && self.current_token.kind != TokenKind::Eof
        {
            if let TokenKind::Identifier(vname) = &self.current_token.kind {
                let vn = vname.clone();
                let vspan = self.current_token.span;
                self.advance();

                let mut payload = Vec::new();
                if self.current_token.kind == TokenKind::OpenParen {
                    self.advance();
                    while self.current_token.kind != TokenKind::CloseParen
                        && self.current_token.kind != TokenKind::Eof
                    {
                        if let TokenKind::Identifier(_) = &self.current_token.kind {
                            if self.peek_token.kind == TokenKind::Colon {
                                self.advance();
                                self.advance();
                            }
                        }
                        if let Some(t) = self.parse_type_annotation() {
                            payload.push(t);
                        } else {
                            self.advance();
                        }
                        if self.current_token.kind == TokenKind::Comma {
                            self.advance();
                        }
                    }
                    self.expect(TokenKind::CloseParen);
                }

                variants.push(EnumVariantDef { name: vn, payload, span: vspan });
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                }
            } else {
                self.advance();
            }
        }

        let end_span = self.current_token.span;
        self.expect(TokenKind::CloseBrace);

        Some(Decl::Enum {
            name,
            variants,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }
}
