//! Import and top-level variable declaration parsing.

use super::Parser;
use crate::precedence::Precedence;
use arca_ast::*;
use arca_diagnostics::Diagnostic;
use arca_lexer::TokenKind;

impl<'a> Parser<'a> {
    pub(crate) fn parse_import_decl(&mut self) -> Option<Decl> {
        let start_span = self.current_token.span;
        self.advance(); // import

        let mut namespace = None;
        let mut items = Vec::new();
        if self.current_token.kind == TokenKind::Star {
            self.advance();
            if self.current_token.kind == TokenKind::Identifier("as".into()) {
                self.advance();
                if let TokenKind::Identifier(alias) = &self.current_token.kind {
                    namespace = Some(alias.clone());
                    self.advance();
                } else {
                    self.diagnostics.push(
                        Diagnostic::error("Expected namespace name after `import * as`")
                            .with_code("E0105")
                            .with_span(self.current_token.span),
                    );
                }
            }
        } else if self.current_token.kind == TokenKind::OpenBrace {
            self.advance();
            while self.current_token.kind != TokenKind::CloseBrace
                && self.current_token.kind != TokenKind::Eof
            {
                if let TokenKind::Identifier(item) = &self.current_token.kind {
                    let item = item.clone();
                    items.push(item.clone());
                    self.advance();
                    if self.current_token.kind == TokenKind::Identifier("as".into()) {
                        self.advance();
                        match &self.current_token.kind {
                            TokenKind::Identifier(alias) if alias != "from" => {
                                let alias = alias.clone();
                                self.advance();
                                items.pop();
                                items.push(format!("{} as {}", item, alias));
                            }
                            _ => self.diagnostics.push(
                                Diagnostic::error("Expected a name after `as`")
                                    .with_code("E0105")
                                    .with_span(self.current_token.span),
                            ),
                        }
                    }
                } else {
                    self.diagnostics.push(
                        Diagnostic::error(format!(
                            "Expected identifier in import list, found '{}'",
                            self.current_token.kind
                        ))
                        .with_code("E0105")
                        .with_span(self.current_token.span),
                    );
                    self.advance();
                }
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                }
            }
            self.expect(TokenKind::CloseBrace);
        } else if let TokenKind::Identifier(name) = &self.current_token.kind {
            if name != "from" {
                namespace = Some(name.clone());
                self.advance();
            }
        }

        let source = if let TokenKind::StringLiteral(s) = &self.current_token.kind {
            s.clone()
        } else {
            self.expect(TokenKind::Identifier("from".into()));
            match &self.current_token.kind {
                TokenKind::StringLiteral(s) => s.clone(),
                _ => {
                    self.diagnostics.push(
                        Diagnostic::error("Expected a module path string after `from`")
                            .with_code("E0105")
                            .with_span(self.current_token.span),
                    );
                    String::new()
                }
            }
        };
        let end_span = self.current_token.span;
        self.advance();

        Some(Decl::Import {
            namespace,
            items,
            source,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    /// Parse JS-style re-exports: `export { A, B as C } from "./sub"` and `export * from "./sub"`.
    pub(crate) fn parse_reexport_decl(&mut self, start_span: Span) -> Option<Decl> {
        let mut items = Vec::new();
        if self.current_token.kind == TokenKind::Star {
            self.advance();
        } else if self.current_token.kind == TokenKind::OpenBrace {
            self.advance();
            while self.current_token.kind != TokenKind::CloseBrace
                && self.current_token.kind != TokenKind::Eof
            {
                if let TokenKind::Identifier(item) = &self.current_token.kind {
                    let item = item.clone();
                    items.push(item.clone());
                    self.advance();
                    if self.current_token.kind == TokenKind::Identifier("as".into()) {
                        self.advance();
                        match &self.current_token.kind {
                            TokenKind::Identifier(alias) if alias != "from" => {
                                let alias = alias.clone();
                                self.advance();
                                items.pop();
                                items.push(format!("{} as {}", item, alias));
                            }
                            _ => self.diagnostics.push(
                                Diagnostic::error("Expected a name after `as`")
                                    .with_code("E0105")
                                    .with_span(self.current_token.span),
                            ),
                        }
                    }
                } else {
                    self.diagnostics.push(
                        Diagnostic::error(format!(
                            "Expected identifier in export list, found '{}'",
                            self.current_token.kind
                        ))
                        .with_code("E0105")
                        .with_span(self.current_token.span),
                    );
                    self.advance();
                }
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                }
            }
            self.expect(TokenKind::CloseBrace);
        }

        self.expect(TokenKind::Identifier("from".into()));
        let source = match &self.current_token.kind {
            TokenKind::StringLiteral(s) => s.clone(),
            _ => {
                self.diagnostics.push(
                    Diagnostic::error("Expected a module path string after `from`")
                        .with_code("E0105")
                        .with_span(self.current_token.span),
                );
                String::new()
            }
        };
        let end_span = self.current_token.span;
        self.advance();
        let full_span = Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc);
        Some(Decl::Export {
            decl: Box::new(Decl::Import {
                namespace: None,
                items,
                source,
                span: full_span,
            }),
            span: full_span,
        })
    }

    pub(crate) fn parse_top_var_decl(&mut self) -> Option<Decl> {
        let is_const = self.current_token.kind == TokenKind::Const;
        let start_span = self.current_token.span;
        self.advance();
        if !is_const && self.current_token.kind == TokenKind::Mut {
            self.advance();
        }

        let name = match &self.current_token.kind {
            TokenKind::Identifier(id) => id.clone(),
            _ => return None,
        };
        self.advance();

        let type_ann = if self.current_token.kind == TokenKind::Colon {
            self.advance();
            self.parse_type_annotation()
        } else {
            None
        };

        let init = if self.current_token.kind == TokenKind::Assign {
            self.advance();
            self.parse_expression(Precedence::Lowest)
        } else {
            None
        };

        let end_span = self.current_token.span;

        if is_const {
            if let Some(init_val) = init {
                let ret_type = type_ann.unwrap_or(TypeAnnotation::Named("void".into()));
                Some(Decl::Fn(FnDecl {
                    name,
                    type_params: Vec::new(),
                    params: Vec::new(),
                    param_defaults: Vec::new(),
                    return_type: Some(ret_type),
                    throws_type: None,
                    needs: Vec::new(),
                    body: BlockExpr {
                        statements: Vec::new(),
                        final_expr: Some(Box::new(init_val)),
                        span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                    },
                    span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                }))
            } else {
                None
            }
        } else {
            None
        }
    }
}
