//! Control-flow expression parsing: if / if-let, match, patterns.

use super::Parser;
use crate::precedence::Precedence;
use arca_ast::*;
use arca_lexer::TokenKind;

impl<'a> Parser<'a> {
    pub(crate) fn parse_if_expr(&mut self) -> Option<Expr> {
        let start_span = self.current_token.span;
        self.advance(); // if

        if self.current_token.kind == TokenKind::Let {
            self.advance();
            let pattern = self.parse_pattern()?;
            self.expect(TokenKind::Assign);
            let value = self.parse_expr_no_struct_lit(Precedence::Lowest)?;
            let then_branch = self.parse_block_expr()?;

            let else_branch = if self.current_token.kind == TokenKind::Else {
                self.advance();
                if self.current_token.kind == TokenKind::If {
                    self.parse_if_expr()
                } else {
                    self.parse_block_expr().map(Expr::Block)
                }
            } else {
                None
            };

            let end_span = else_branch.as_ref().map(|e| e.span()).unwrap_or(then_branch.span);
            return Some(Expr::Match {
                value: Box::new(value),
                arms: vec![
                    MatchArm {
                        pattern,
                        guard: None,
                        body: Expr::Block(then_branch),
                        span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                    },
                    MatchArm {
                        pattern: Pattern::Wildcard,
                        guard: None,
                        body: else_branch.unwrap_or(Expr::Block(BlockExpr {
                            statements: Vec::new(),
                            final_expr: None,
                            span: end_span,
                        })),
                        span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                    },
                ],
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
            });
        }

        let cond = self.parse_expr_no_struct_lit(Precedence::Lowest)?;
        let then_branch = self.parse_block_expr()?;

        let else_branch = if self.current_token.kind == TokenKind::Else {
            self.advance();
            if self.current_token.kind == TokenKind::If {
                self.parse_if_expr()
            } else {
                self.parse_block_expr().map(Expr::Block)
            }
        } else {
            None
        };

        let end_span = else_branch.as_ref().map(|e| e.span()).unwrap_or(then_branch.span);
        Some(Expr::If {
            cond: Box::new(cond),
            then_branch,
            else_branch: else_branch.map(Box::new),
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_match_expr(&mut self) -> Option<Expr> {
        let start_span = self.current_token.span;
        self.advance(); // match

        let value = self.parse_expr_no_struct_lit(Precedence::Lowest)?;
        if !self.expect(TokenKind::OpenBrace) {
            return None;
        }

        let mut arms = Vec::new();
        while self.current_token.kind != TokenKind::CloseBrace
            && self.current_token.kind != TokenKind::Eof
        {
            let arm_start = self.current_token.span;
            let pattern = self.parse_pattern()?;

            let guard = if self.current_token.kind == TokenKind::If {
                self.advance();
                self.parse_expression(Precedence::Lowest)
            } else {
                None
            };

            self.expect(TokenKind::FatArrow);
            let body = self.parse_expression(Precedence::Lowest)?;
            let arm_end = body.span();

            arms.push(MatchArm {
                pattern,
                guard,
                body,
                span: Span::new(arm_start.start, arm_end.end, arm_start.start_loc, arm_end.end_loc),
            });

            if self.current_token.kind == TokenKind::Comma {
                self.advance();
            }
        }

        let end_span = self.current_token.span;
        self.expect(TokenKind::CloseBrace);

        Some(Expr::Match {
            value: Box::new(value),
            arms,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_switch_expr(&mut self) -> Option<Expr> {
        let start_span = self.current_token.span;
        self.advance(); // switch

        let value = self.parse_expr_no_struct_lit(Precedence::Lowest)?;
        if !self.expect(TokenKind::OpenBrace) {
            return None;
        }

        let mut arms = Vec::new();
        while self.current_token.kind != TokenKind::CloseBrace
            && self.current_token.kind != TokenKind::Eof
        {
            let arm_start = self.current_token.span;
            let pattern = if self.current_token.kind == TokenKind::Case {
                self.advance();
                let pat = self.parse_pattern()?;
                self.expect(TokenKind::Colon);
                pat
            } else if self.current_token.kind == TokenKind::DefaultKw {
                self.advance();
                self.expect(TokenKind::Colon);
                Pattern::Wildcard
            } else {
                self.advance();
                continue;
            };

            let mut statements = Vec::new();
            let mut final_expr: Option<Box<Expr>> = None;
            while !matches!(
                self.current_token.kind,
                TokenKind::Case | TokenKind::DefaultKw | TokenKind::CloseBrace | TokenKind::Eof
            ) {
                if self.current_token.kind == TokenKind::Break {
                    self.advance();
                    if self.current_token.kind == TokenKind::Semicolon {
                        self.advance();
                    }
                    break;
                }
                if let Some(stmt) = self.parse_statement() {
                    statements.push(stmt);
                } else {
                    self.advance();
                }
            }
            if let Some(Stmt::Expr { expr, has_semicolon: false, .. }) = statements.last() {
                let e = expr.clone();
                statements.pop();
                final_expr = Some(Box::new(e));
            }
            let arm_end = self.current_token.span;
            let block = BlockExpr {
                statements,
                final_expr,
                span: Span::new(arm_start.start, arm_end.end, arm_start.start_loc, arm_end.end_loc),
            };
            arms.push(MatchArm {
                pattern,
                guard: None,
                body: Expr::Block(block),
                span: Span::new(arm_start.start, arm_end.end, arm_start.start_loc, arm_end.end_loc),
            });
        }

        let end_span = self.current_token.span;
        self.expect(TokenKind::CloseBrace);

        Some(Expr::Match {
            value: Box::new(value),
            arms,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_pattern(&mut self) -> Option<Pattern> {
        match &self.current_token.kind {
            TokenKind::IntLiteral(n) => {
                let val = *n;
                self.advance();
                Some(Pattern::Literal(LiteralKind::Int(val)))
            }
            TokenKind::StringLiteral(s) => {
                let val = s.clone();
                self.advance();
                Some(Pattern::Literal(LiteralKind::String(val)))
            }
            TokenKind::True => {
                self.advance();
                Some(Pattern::Literal(LiteralKind::Bool(true)))
            }
            TokenKind::False => {
                self.advance();
                Some(Pattern::Literal(LiteralKind::Bool(false)))
            }
            TokenKind::Null | TokenKind::NoneKw => {
                self.advance();
                Some(Pattern::Literal(LiteralKind::None))
            }
            TokenKind::Identifier(id) => {
                let name = id.clone();
                self.advance();
                if self.current_token.kind == TokenKind::Dot {
                    self.advance();
                    let variant = match &self.current_token.kind {
                        TokenKind::Identifier(v) => v.clone(),
                        _ => return None,
                    };
                    self.advance();
                    let inner = self.parse_pattern_args();
                    Some(Pattern::Variant { enum_name: Some(name), variant, inner })
                } else if name == "_" {
                    Some(Pattern::Wildcard)
                } else if self.current_token.kind == TokenKind::OpenParen {
                    let inner = self.parse_pattern_args();
                    Some(Pattern::Variant { enum_name: None, variant: name, inner })
                } else {
                    Some(Pattern::Identifier(name))
                }
            }
            _ => None,
        }
    }

    fn parse_pattern_args(&mut self) -> Vec<Pattern> {
        let mut inner = Vec::new();
        if self.current_token.kind == TokenKind::OpenParen {
            self.advance();
            while self.current_token.kind != TokenKind::CloseParen
                && self.current_token.kind != TokenKind::Eof
            {
                if let Some(p) = self.parse_pattern() {
                    inner.push(p);
                } else {
                    self.advance();
                }
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                }
            }
            self.expect(TokenKind::CloseParen);
        }
        inner
    }
}
