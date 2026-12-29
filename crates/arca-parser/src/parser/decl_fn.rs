//! Function, extern, test/bench, and capability/interface declarations.

use super::Parser;
use arca_ast::*;
use arca_diagnostics::Diagnostic;
use arca_lexer::TokenKind;

impl<'a> Parser<'a> {
    pub(crate) fn parse_capability_decl(&mut self) -> Option<Decl> {
        let start_span = self.current_token.span;
        self.advance(); // capability / interface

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

        let mut methods = Vec::new();
        while self.current_token.kind != TokenKind::CloseBrace
            && self.current_token.kind != TokenKind::Eof
        {
            if matches!(self.current_token.kind, TokenKind::Fn | TokenKind::Function)
                || (matches!(self.current_token.kind, TokenKind::Identifier(_))
                    && self.peek_token.kind == TokenKind::OpenParen)
            {
                let mstart = self.current_token.span;
                if matches!(self.current_token.kind, TokenKind::Fn | TokenKind::Function) {
                    self.advance();
                }

                let mname = match &self.current_token.kind {
                    TokenKind::Identifier(id) => id.clone(),
                    TokenKind::Null => "null".to_string(),
                    _ => break,
                };
                self.advance();

                let params = self.parse_fn_params();
                let return_type = if matches!(self.current_token.kind, TokenKind::Arrow | TokenKind::Colon) {
                    self.advance();
                    self.parse_type_annotation()
                } else {
                    None
                };

                let mend = self.current_token.span;
                if matches!(self.current_token.kind, TokenKind::Semicolon | TokenKind::Comma) {
                    self.advance();
                }

                methods.push(CapabilityMethodDef {
                    name: mname,
                    params,
                    return_type,
                    span: Span::new(mstart.start, mend.end, mstart.start_loc, mend.end_loc),
                });
            } else {
                self.advance();
            }
        }

        let end_span = self.current_token.span;
        self.expect(TokenKind::CloseBrace);

        Some(Decl::Capability {
            name,
            methods,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_fn_decl(&mut self) -> Option<FnDecl> {
        let start_span = self.current_token.span;
        if matches!(self.current_token.kind, TokenKind::Fn | TokenKind::Function) {
            self.advance(); // fn | function
        }

        let name = match &self.current_token.kind {
            TokenKind::Identifier(id) => id.clone(),
            TokenKind::Null => "null".to_string(),
            _ => {
                self.diagnostics.push(
                    Diagnostic::error("Expected function name identifier")
                        .with_code("E0103")
                        .with_span(self.current_token.span),
                );
                return None;
            }
        };
        self.advance();
        let type_params = self.parse_type_params();

        let (params, param_defaults, prelude_stmts) = self.parse_fn_params_full();
        let return_type = if matches!(self.current_token.kind, TokenKind::Arrow | TokenKind::Colon) {
            self.advance();
            self.parse_type_annotation()
        } else {
            None
        };

        let mut needs = Vec::new();
        if let TokenKind::Identifier(s) = &self.current_token.kind {
            if s == "needs" && self.peek_token.kind == TokenKind::OpenBrace {
                self.advance(); // needs
                self.advance(); // {
                while self.current_token.kind != TokenKind::CloseBrace
                    && self.current_token.kind != TokenKind::Eof
                {
                    let mut svc = String::new();
                    while let TokenKind::Identifier(part) = &self.current_token.kind {
                        if !svc.is_empty() {
                            svc.push('.');
                        }
                        svc.push_str(part);
                        self.advance();
                        if self.current_token.kind == TokenKind::Dot {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                    if !svc.is_empty() {
                        needs.push(svc);
                    }
                    if self.current_token.kind == TokenKind::Comma {
                        self.advance();
                    } else {
                        break;
                    }
                }
                self.expect(TokenKind::CloseBrace);
            }
        }

        let throws_type = if let TokenKind::Identifier(s) = &self.current_token.kind {
            if s == "throws" {
                self.advance();
                self.parse_type_annotation()
            } else {
                None
            }
        } else {
            None
        };

        let mut body = self.parse_block_expr()?;
        if !prelude_stmts.is_empty() {
            let mut stmts = prelude_stmts;
            stmts.extend(body.statements);
            body.statements = stmts;
        }
        let end_span = body.span;

        Some(FnDecl {
            name,
            type_params,
            params,
            param_defaults,
            return_type,
            throws_type,
            needs,
            body,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_extern_decl(&mut self) -> Option<Decl> {
        let start_span = self.current_token.span;
        self.advance(); // extern

        if matches!(self.current_token.kind, TokenKind::Fn | TokenKind::Function) {
            self.advance();
        } else if !self.expect(TokenKind::Fn) {
            return None;
        }

        let name = match &self.current_token.kind {
            TokenKind::Identifier(id) => id.clone(),
            _ => {
                self.diagnostics.push(
                    Diagnostic::error("Expected extern function name identifier")
                        .with_code("E0103")
                        .with_span(self.current_token.span),
                );
                return None;
            }
        };
        self.advance();

        let params = self.parse_fn_params();
        let return_type = if matches!(self.current_token.kind, TokenKind::Arrow | TokenKind::Colon) {
            self.advance();
            self.parse_type_annotation()
        } else {
            None
        };

        let body = if self.current_token.kind == TokenKind::OpenBrace {
            self.advance();
            let body = match &self.current_token.kind {
                TokenKind::StringLiteral(s) => s.clone(),
                _ => {
                    self.diagnostics.push(
                        Diagnostic::error("Expected string literal for extern function body")
                            .with_code("E0104")
                            .with_span(self.current_token.span),
                    );
                    return None;
                }
            };
            self.advance();
            self.expect(TokenKind::CloseBrace);
            body
        } else {
            String::new()
        };

        let end_span = self.current_token.span;
        Some(Decl::Extern {
            name,
            params,
            return_type,
            body,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_test_decl(&mut self) -> Option<Decl> {
        let start_span = self.current_token.span;
        let prefix = if self.current_token.kind == TokenKind::Test { "__test_" } else { "__bench_" };
        self.advance();

        let raw_name = match &self.current_token.kind {
            TokenKind::StringLiteral(s) => s.clone(),
            _ => {
                self.diagnostics.push(
                    Diagnostic::error("Expected test name string literal")
                        .with_code("E0104")
                        .with_span(self.current_token.span),
                );
                return None;
            }
        };
        self.advance();

        let safe = format!("{}{}", prefix, raw_name.replace(|c: char| !c.is_alphanumeric(), "_"));
        let body = self.parse_block_expr().unwrap_or(BlockExpr {
            statements: vec![],
            final_expr: None,
            span: self.current_token.span,
        });

        let end_span = self.current_token.span;
        Some(Decl::Fn(FnDecl {
            name: safe,
            type_params: Vec::new(),
            params: Vec::new(),
            param_defaults: Vec::new(),
            return_type: None,
            throws_type: None,
            needs: Vec::new(),
            body,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        }))
    }
}
