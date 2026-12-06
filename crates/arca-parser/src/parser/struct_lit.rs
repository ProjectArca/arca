//! Struct literal and anonymous struct literal parsing.

use super::Parser;
use crate::precedence::Precedence;
use arca_ast::*;
use arca_lexer::TokenKind;

impl<'a> Parser<'a> {
    pub(crate) fn parse_struct_literal(&mut self, struct_name: String, start_span: Span) -> Option<Expr> {
        self.parse_struct_literal_with_types(struct_name, Vec::new(), start_span)
    }

    pub(crate) fn parse_struct_literal_with_types(
        &mut self,
        struct_name: String,
        type_args: Vec<TypeAnnotation>,
        start_span: Span,
    ) -> Option<Expr> {
        self.advance(); // {
        let mut fields = Vec::new();

        while self.current_token.kind != TokenKind::CloseBrace
            && self.current_token.kind != TokenKind::Eof
        {
            if let TokenKind::Identifier(fname) = &self.current_token.kind {
                let name = fname.clone();
                let fspan = self.current_token.span;
                self.advance();

                if self.current_token.kind == TokenKind::OpenParen {
                    self.advance();
                    let mut params = Vec::new();
                    while self.current_token.kind != TokenKind::CloseParen
                        && self.current_token.kind != TokenKind::Eof
                    {
                        if let TokenKind::Identifier(pname) = &self.current_token.kind {
                            let pname = pname.clone();
                            let pspan = self.current_token.span;
                            self.advance();
                            let type_ann = if self.current_token.kind == TokenKind::Colon {
                                self.advance();
                                self.parse_type_annotation()
                            } else {
                                None
                            };
                            params.push(ParamDef {
                                name: pname,
                                type_ann: type_ann.unwrap_or(TypeAnnotation::Named("string".into())),
                                span: pspan,
                            });
                            if self.current_token.kind == TokenKind::Comma {
                                self.advance();
                            }
                        } else {
                            self.advance();
                        }
                    }
                    self.expect(TokenKind::CloseParen);
                    let body = self.parse_block_expr()?;
                    fields.push(StructFieldInit {
                        name,
                        value: Some(Expr::Closure {
                            params,
                            body: Box::new(Expr::Block(body)),
                            span: Span::new(fspan.start, fspan.end, fspan.start_loc, fspan.end_loc),
                        }),
                        span: fspan,
                    });
                } else {
                    let value = if self.current_token.kind == TokenKind::Colon {
                        self.advance();
                        self.parse_expression(Precedence::Lowest)
                    } else {
                        None
                    };
                    fields.push(StructFieldInit { name, value, span: fspan });
                    if self.current_token.kind == TokenKind::Comma {
                        self.advance();
                    }
                }
            } else {
                self.advance();
            }
        }

        let end_span = self.current_token.span;
        self.expect(TokenKind::CloseBrace);

        Some(Expr::StructLiteral {
            name: struct_name,
            type_args,
            fields,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    fn parse_anonymous_struct(&mut self, start_span: Span, already_consumed: bool) -> Option<Expr> {
        if !already_consumed {
            self.advance();
        }
        let mut fields = Vec::new();
        while self.current_token.kind != TokenKind::CloseBrace
            && self.current_token.kind != TokenKind::Eof
        {
            if let TokenKind::Identifier(fname) = &self.current_token.kind {
                let name = fname.clone();
                let fspan = self.current_token.span;
                self.advance();

                if self.current_token.kind == TokenKind::OpenParen {
                    self.advance();
                    let mut params = Vec::new();
                    while self.current_token.kind != TokenKind::CloseParen
                        && self.current_token.kind != TokenKind::Eof
                    {
                        if let TokenKind::Identifier(pname) = &self.current_token.kind {
                            let pname = pname.clone();
                            let pspan = self.current_token.span;
                            self.advance();
                            params.push(ParamDef {
                                name: pname,
                                type_ann: TypeAnnotation::Named("string".into()),
                                span: pspan,
                            });
                            if self.current_token.kind == TokenKind::Comma {
                                self.advance();
                            }
                        } else {
                            self.advance();
                        }
                    }
                    self.expect(TokenKind::CloseParen);
                    let body = self.parse_block_expr()?;
                    fields.push(StructFieldInit {
                        name,
                        value: Some(Expr::Closure {
                            params,
                            body: Box::new(Expr::Block(body)),
                            span: Span::new(fspan.start, fspan.end, fspan.start_loc, fspan.end_loc),
                        }),
                        span: fspan,
                    });
                } else if self.current_token.kind == TokenKind::Colon {
                    self.advance();
                    if let Some(val) = self.parse_expression(Precedence::Lowest) {
                        fields.push(StructFieldInit { name, value: Some(val), span: fspan });
                    }
                } else {
                    fields.push(StructFieldInit { name, value: None, span: fspan });
                }

                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                }
            } else {
                self.advance();
            }
        }
        let end_span = self.current_token.span;
        self.expect(TokenKind::CloseBrace);

        Some(Expr::StructLiteral {
            name: String::new(),
            type_args: Vec::new(),
            fields,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_anonymous_struct_here(&mut self, start_span: Span) -> Option<BlockExpr> {
        let anon_span = Span::new(start_span.start, start_span.end, start_span.start_loc, start_span.end_loc);
        self.parse_anonymous_struct(anon_span, true).map(|struct_expr| BlockExpr {
            statements: vec![Stmt::Expr {
                expr: struct_expr,
                has_semicolon: false,
                span: anon_span,
            }],
            final_expr: None,
            span: anon_span,
        })
    }
}
