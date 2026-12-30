//! Block and statement parsing (assignments, while, return, defer, break, continue, expr).

use super::Parser;
use crate::precedence::Precedence;
use arca_ast::*;
use arca_lexer::TokenKind;

impl<'a> Parser<'a> {
    pub fn parse_block_expr(&mut self) -> Option<BlockExpr> {
        self.with_depth(|p| p.parse_block_expr_inner())
    }

    fn parse_block_expr_inner(&mut self) -> Option<BlockExpr> {
        let start_span = self.current_token.span;
        if !self.expect(TokenKind::OpenBrace) {
            return None;
        }

        if matches!(&self.current_token.kind, TokenKind::Identifier(_))
            && matches!(&self.peek_token.kind, TokenKind::Colon)
        {
            if let Some(s) = self.parse_anonymous_struct_here(start_span) {
                return Some(s);
            }
        }

        let prev_allow_struct = self.allow_struct_lit;
        self.allow_struct_lit = true;
        let mut statements = Vec::new();
        let mut final_expr: Option<Box<Expr>> = None;

        while self.current_token.kind != TokenKind::CloseBrace
            && self.current_token.kind != TokenKind::Eof
        {
            if let Some(stmt) = self.parse_statement() {
                if let Stmt::Expr { expr, has_semicolon: false, .. } = &stmt {
                    if self.current_token.kind == TokenKind::CloseBrace
                        || self.current_token.kind == TokenKind::Eof
                    {
                        final_expr = Some(Box::new(expr.clone()));
                        break;
                    }
                    statements.push(stmt);
                } else {
                    statements.push(stmt);
                }
            } else {
                self.advance();
            }
        }
        self.allow_struct_lit = prev_allow_struct;

        if final_expr.is_none() {
            if let Some(Stmt::Expr { expr, has_semicolon: false, .. }) = statements.last() {
                let expr = expr.clone();
                statements.pop();
                final_expr = Some(Box::new(expr));
            }
        }

        let end_span = self.current_token.span;
        self.expect(TokenKind::CloseBrace);

        Some(BlockExpr {
            statements,
            final_expr,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_statement(&mut self) -> Option<Stmt> {
        match &self.current_token.kind {
            TokenKind::Identifier(name) if (name == "fork" || name == "race") && self.peek_token.kind == TokenKind::OpenBrace => {
                let is_fork = name == "fork";
                let start_span = self.current_token.span;
                self.advance(); // fork | race
                let body = self.parse_block_expr()?;
                let end_span = body.span;
                let span = Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc);
                let expr = if is_fork {
                    Expr::SpawnBlock { body, span }
                } else {
                    Expr::GroupBlock { body, span }
                };
                Some(Stmt::Expr { expr, has_semicolon: false, span })
            }
            TokenKind::Identifier(name) if name == "provide" && self.peek_token.kind == TokenKind::OpenBrace => {
                let start_span = self.current_token.span;
                self.advance(); // provide
                self.advance(); // {
                let mut layers = Vec::new();
                while self.current_token.kind != TokenKind::CloseBrace
                    && self.current_token.kind != TokenKind::Eof
                {
                    let mut layer = String::new();
                    while let TokenKind::Identifier(part) = &self.current_token.kind {
                        if !layer.is_empty() {
                            layer.push('.');
                        }
                        layer.push_str(part);
                        self.advance();
                        if self.current_token.kind == TokenKind::Dot {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                    if !layer.is_empty() {
                        layers.push(layer);
                    }
                    if self.current_token.kind == TokenKind::Comma {
                        self.advance();
                    } else {
                        break;
                    }
                }
                self.expect(TokenKind::CloseBrace);
                let body = self.parse_block_expr()?;
                let end_span = body.span;
                let span = Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc);
                Some(Stmt::Expr {
                    expr: Expr::Provide { layers, body, span },
                    has_semicolon: false,
                    span,
                })
            }
            TokenKind::Identifier(name) if self.peek_token.kind == TokenKind::Assign => {
                let start_span = self.current_token.span;
                let target = name.clone();
                self.advance();
                self.advance();
                let value = self.parse_expression(Precedence::Lowest)?;
                let end_span = value.span();
                if self.current_token.kind == TokenKind::Semicolon {
                    self.advance();
                }
                Some(Stmt::Assign {
                    target,
                    value: Box::new(value),
                    span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                })
            }
            TokenKind::Identifier(name)
                if matches!(self.peek_token.kind, TokenKind::PlusPlus | TokenKind::MinusMinus) =>
            {
                let start_span = self.current_token.span;
                let target = name.clone();
                let op = if self.peek_token.kind == TokenKind::PlusPlus {
                    BinaryOp::Add
                } else {
                    BinaryOp::Sub
                };
                self.advance();
                let end_span = self.current_token.span;
                self.advance();
                if self.current_token.kind == TokenKind::Semicolon {
                    self.advance();
                }
                Some(Stmt::Assign {
                    target: target.clone(),
                    value: Box::new(Expr::Binary {
                        left: Box::new(Expr::Identifier { name: target, span: start_span }),
                        op,
                        right: Box::new(Expr::Literal { value: LiteralKind::Int(1), span: end_span }),
                        span: start_span,
                    }),
                    span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                })
            }
            TokenKind::PlusPlus | TokenKind::MinusMinus
                if matches!(self.peek_token.kind, TokenKind::Identifier(_)) =>
            {
                let start_span = self.current_token.span;
                let op = if self.current_token.kind == TokenKind::PlusPlus {
                    BinaryOp::Add
                } else {
                    BinaryOp::Sub
                };
                self.advance();
                let target = match &self.current_token.kind {
                    TokenKind::Identifier(id) => id.clone(),
                    _ => return None,
                };
                let end_span = self.current_token.span;
                self.advance();
                if self.current_token.kind == TokenKind::Semicolon {
                    self.advance();
                }
                Some(Stmt::Assign {
                    target: target.clone(),
                    value: Box::new(Expr::Binary {
                        left: Box::new(Expr::Identifier { name: target, span: end_span }),
                        op,
                        right: Box::new(Expr::Literal { value: LiteralKind::Int(1), span: start_span }),
                        span: start_span,
                    }),
                    span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                })
            }
            TokenKind::Identifier(name)
                if matches!(
                    self.peek_token.kind,
                    TokenKind::PlusAssign
                        | TokenKind::MinusAssign
                        | TokenKind::StarAssign
                        | TokenKind::SlashAssign
                ) =>
            {
                let start_span = self.current_token.span;
                let target = name.clone();
                let op = match self.peek_token.kind {
                    TokenKind::PlusAssign => BinaryOp::Add,
                    TokenKind::MinusAssign => BinaryOp::Sub,
                    TokenKind::StarAssign => BinaryOp::Mul,
                    _ => BinaryOp::Div,
                };
                self.advance();
                self.advance();
                let rhs = self.parse_expression(Precedence::Lowest)?;
                let end_span = rhs.span();
                if self.current_token.kind == TokenKind::Semicolon {
                    self.advance();
                }
                Some(Stmt::Assign {
                    target: target.clone(),
                    value: Box::new(Expr::Binary {
                        left: Box::new(Expr::Identifier { name: target, span: start_span }),
                        op,
                        right: Box::new(rhs),
                        span: start_span,
                    }),
                    span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                })
            }
            TokenKind::While => {
                let start_span = self.current_token.span;
                self.advance();
                let cond = self.parse_expr_no_struct_lit(Precedence::Lowest)?;
                let body = self.parse_block_expr()?;
                let end_span = body.span;
                Some(Stmt::Expr {
                    expr: Expr::ForLoop {
                        init: None,
                        cond: Some(Box::new(cond)),
                        update: None,
                        body,
                        span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                    },
                    has_semicolon: false,
                    span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                })
            }
            TokenKind::For => self.parse_for_stmt(),
            TokenKind::Let | TokenKind::Const => self.parse_var_or_destructure_stmt(),
            TokenKind::Return => {
                let start_span = self.current_token.span;
                self.advance();
                let value = if self.current_token.kind != TokenKind::Semicolon
                    && self.current_token.kind != TokenKind::CloseBrace
                {
                    self.parse_expression(Precedence::Lowest)
                } else {
                    None
                };
                let end_span = self.current_token.span;
                if self.current_token.kind == TokenKind::Semicolon {
                    self.advance();
                }
                Some(Stmt::Return {
                    value,
                    span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                })
            }
            TokenKind::Defer => {
                let start_span = self.current_token.span;
                self.advance();
                let body = self.parse_expression(Precedence::Lowest)?;
                let end_span = body.span();
                if self.current_token.kind == TokenKind::Semicolon {
                    self.advance();
                }
                Some(Stmt::Defer {
                    body: Box::new(body),
                    span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                })
            }
            TokenKind::Break => {
                let span = self.current_token.span;
                self.advance();
                if self.current_token.kind == TokenKind::Semicolon {
                    self.advance();
                }
                Some(Stmt::Break { span })
            }
            TokenKind::Continue => {
                let span = self.current_token.span;
                self.advance();
                if self.current_token.kind == TokenKind::Semicolon {
                    self.advance();
                }
                Some(Stmt::Continue { span })
            }
            _ => {
                let expr = self.parse_expression(Precedence::Lowest)?;
                if self.current_token.kind == TokenKind::Assign {
                    if let Expr::MemberAccess { object, property, .. } = &expr {
                        if let Expr::Identifier { name, .. } = object.as_ref() {
                            let start_span = expr.span();
                            let target = format!("{}.{}", name, property);
                            self.advance();
                            let value = self.parse_expression(Precedence::Lowest)?;
                            let end_span = value.span();
                            if self.current_token.kind == TokenKind::Semicolon {
                                self.advance();
                            }
                            return Some(Stmt::Assign {
                                target,
                                value: Box::new(value),
                                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                            });
                        }
                    }
                }
                let has_semicolon = if self.current_token.kind == TokenKind::Semicolon {
                    self.advance();
                    true
                } else {
                    false
                };
                let span = expr.span();
                Some(Stmt::Expr { expr, has_semicolon, span })
            }
        }
    }
}
