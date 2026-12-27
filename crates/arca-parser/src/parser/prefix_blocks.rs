//! Block-like prefix expressions: comptime, loop, spawn, try/catch, group, move/borrow, throw.

use super::Parser;
use crate::precedence::Precedence;
use arca_ast::*;
use arca_diagnostics::Diagnostic;
use arca_lexer::TokenKind;

impl<'a> Parser<'a> {
    pub(crate) fn parse_comptime_expr(&mut self, start_span: Span) -> Option<Expr> {
        self.advance();
        if self.current_token.kind == TokenKind::OpenBrace {
            let block = self.parse_block_expr()?;
            Some(Expr::ComptimeBlock {
                span: Span::new(start_span.start, block.span.end, start_span.start_loc, block.span.end_loc),
                body: block,
            })
        } else if let Some(expr) = self.parse_expression(Precedence::Primary) {
            let end_span = expr.span();
            Some(Expr::ComptimeBlock {
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                body: BlockExpr {
                    statements: Vec::new(),
                    final_expr: Some(Box::new(expr)),
                    span: end_span,
                },
            })
        } else {
            None
        }
    }

    pub(crate) fn parse_loop_expr(&mut self, start_span: Span) -> Option<Expr> {
        self.advance();
        let block = self.parse_block_expr()?;
        Some(Expr::Loop {
            span: Span::new(start_span.start, block.span.end, start_span.start_loc, block.span.end_loc),
            body: block,
        })
    }

    pub(crate) fn parse_ownership_expr(&mut self, kind: TokenKind, start_span: Span) -> Option<Expr> {
        let name = if kind == TokenKind::Borrow { "borrow".to_string() } else { "move".to_string() };
        self.advance();
        if self.current_token.kind == TokenKind::OpenParen {
            self.advance();
            let inner = self.parse_expression(Precedence::Lowest)?;
            let end_span = self.current_token.span;
            self.expect(TokenKind::CloseParen);
            Some(Expr::Call {
                callee: Box::new(Expr::Identifier { name, span: start_span }),
                type_args: Vec::new(),
                args: vec![inner],
                arg_names: Vec::new(),
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
            })
        } else if let Some(inner) = self.parse_expression(Precedence::Primary) {
            let end_span = inner.span();
            Some(Expr::Call {
                callee: Box::new(Expr::Identifier { name, span: start_span }),
                type_args: Vec::new(),
                args: vec![inner],
                arg_names: Vec::new(),
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
            })
        } else {
            Some(Expr::Identifier { name, span: start_span })
        }
    }

    pub(crate) fn parse_spawn_expr(&mut self, start_span: Span) -> Option<Expr> {
        self.advance();
        if self.current_token.kind == TokenKind::OpenBrace {
            let block = self.parse_block_expr()?;
            Some(Expr::SpawnBlock {
                span: Span::new(start_span.start, block.span.end, start_span.start_loc, block.span.end_loc),
                body: block,
            })
        } else if let Some(expr) = self.parse_expression(Precedence::Primary) {
            let end_span = expr.span();
            Some(Expr::SpawnBlock {
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                body: BlockExpr {
                    statements: Vec::new(),
                    final_expr: Some(Box::new(expr)),
                    span: end_span,
                },
            })
        } else {
            None
        }
    }

    pub(crate) fn parse_try_expr(&mut self, start_span: Span) -> Option<Expr> {
        self.advance();
        let body = self.parse_block_expr()?;
        let mut catch_var = None;
        let mut catch_body = None;
        if self.current_token.kind == TokenKind::Catch {
            self.advance();
            if let TokenKind::Identifier(name) = &self.current_token.kind {
                catch_var = Some(name.clone());
                self.advance();
            }
            if self.current_token.kind != TokenKind::OpenBrace {
                self.diagnostics.push(
                    Diagnostic::error("Expected '{' to open the catch block")
                        .with_code("E0107")
                        .with_span(self.current_token.span),
                );
                return None;
            }
            catch_body = Some(self.parse_block_expr()?);
        }
        let end_span = catch_body.as_ref().map(|b| b.span).unwrap_or(body.span);
        Some(Expr::TryBlock {
            body,
            catch_var,
            catch_body,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_group_expr(&mut self, start_span: Span) -> Option<Expr> {
        self.advance();
        let block = self.parse_block_expr()?;
        Some(Expr::GroupBlock {
            span: Span::new(start_span.start, block.span.end, start_span.start_loc, block.span.end_loc),
            body: block,
        })
    }

    pub(crate) fn parse_throw_expr(&mut self) -> Option<Expr> {
        let start = self.current_token.span;
        self.advance();
        let value = self.parse_expression(Precedence::Lowest)?;
        let end = value.span();
        Some(Expr::Throw {
            value: Box::new(value),
            span: Span::new(start.start, end.end, start.start_loc, end.end_loc),
        })
    }
}
