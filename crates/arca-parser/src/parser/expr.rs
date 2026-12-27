//! Pratt expression loop and infix operator parsing.

use super::{binary_operator_text, Parser};
use crate::precedence::Precedence;
use arca_ast::*;
use arca_diagnostics::Diagnostic;
use arca_lexer::TokenKind;

impl<'a> Parser<'a> {
    pub fn parse_expression(&mut self, precedence: Precedence) -> Option<Expr> {
        self.with_depth(|p| p.parse_expression_inner(precedence))
    }

    fn parse_expression_inner(&mut self, precedence: Precedence) -> Option<Expr> {
        let mut left = self.parse_prefix_expression()?;

        while self.current_token.kind != TokenKind::Semicolon
            && precedence < Precedence::for_token(&self.current_token.kind)
        {
            let operator = self.current_token.clone();
            left = match self.parse_infix_expression(left.clone()) {
                Some(expr) => expr,
                None if binary_operator_text(&operator.kind).is_some() => {
                    self.diagnostics.push(
                        Diagnostic::error(format!(
                            "Expected an expression after `{}`",
                            binary_operator_text(&operator.kind).unwrap_or_default()
                        ))
                        .with_code("E0106")
                        .with_span(operator.span),
                    );
                    return None;
                }
                None => return Some(left),
            };
        }

        Some(left)
    }

    pub(crate) fn parse_infix_expression(&mut self, left: Expr) -> Option<Expr> {
        let op_token = self.current_token.clone();
        let precedence = Precedence::for_token(&op_token.kind);

        match op_token.kind {
            TokenKind::Plus
            | TokenKind::Minus
            | TokenKind::Star
            | TokenKind::Slash
            | TokenKind::Percent
            | TokenKind::Ampersand
            | TokenKind::Pipe
            | TokenKind::Caret
            | TokenKind::Shl
            | TokenKind::Shr
            | TokenKind::Equal
            | TokenKind::NotEqual
            | TokenKind::Less
            | TokenKind::LessEqual
            | TokenKind::Greater
            | TokenKind::GreaterEqual
            | TokenKind::And
            | TokenKind::Or => {
                self.advance();
                let right = self.parse_expression(precedence)?;
                let end_span = right.span();
                let bop = match op_token.kind {
                    TokenKind::Plus => BinaryOp::Add,
                    TokenKind::Minus => BinaryOp::Sub,
                    TokenKind::Star => BinaryOp::Mul,
                    TokenKind::Slash => BinaryOp::Div,
                    TokenKind::Percent => BinaryOp::Rem,
                    TokenKind::Ampersand => BinaryOp::BitAnd,
                    TokenKind::Pipe => BinaryOp::BitOr,
                    TokenKind::Caret => BinaryOp::BitXor,
                    TokenKind::Shl => BinaryOp::Shl,
                    TokenKind::Shr => BinaryOp::Shr,
                    TokenKind::Equal => BinaryOp::Equal,
                    TokenKind::NotEqual => BinaryOp::NotEqual,
                    TokenKind::Less => BinaryOp::Less,
                    TokenKind::LessEqual => BinaryOp::LessEqual,
                    TokenKind::Greater => BinaryOp::Greater,
                    TokenKind::GreaterEqual => BinaryOp::GreaterEqual,
                    TokenKind::And => BinaryOp::And,
                    TokenKind::Or => BinaryOp::Or,
                    _ => unreachable!(),
                };
                Some(Expr::Binary {
                    span: Span::new(left.span().start, end_span.end, left.span().start_loc, end_span.end_loc),
                    left: Box::new(left),
                    op: bop,
                    right: Box::new(right),
                })
            }
            TokenKind::Question => {
                self.advance();
                Some(Expr::TryPropagate {
                    span: Span::new(left.span().start, op_token.span.end, left.span().start_loc, op_token.span.end_loc),
                    expr: Box::new(left),
                })
            }
            TokenKind::NullCoalesce => {
                self.advance();
                let right = self.parse_expression(precedence)?;
                let end_span = right.span();
                Some(Expr::NullCoalesce {
                    span: Span::new(left.span().start, end_span.end, left.span().start_loc, end_span.end_loc),
                    left: Box::new(left),
                    right: Box::new(right),
                })
            }
            TokenKind::Dot | TokenKind::OptionalChain => {
                let is_optional = op_token.kind == TokenKind::OptionalChain;
                self.advance();
                let prop = match &self.current_token.kind {
                    TokenKind::Identifier(p) => p.clone(),
                    TokenKind::Spawn => "spawn".to_string(),
                    TokenKind::Move => "move".to_string(),
                    TokenKind::Borrow => "borrow".to_string(),
                    TokenKind::Match => "match".to_string(),
                    TokenKind::Type => "type".to_string(),
                    _ => return None,
                };
                let end_span = self.current_token.span;
                self.advance();

                Some(Expr::MemberAccess {
                    span: Span::new(left.span().start, end_span.end, left.span().start_loc, end_span.end_loc),
                    object: Box::new(left),
                    property: prop,
                    is_optional,
                })
            }
            TokenKind::OpenParen => {
                let (args, arg_names, end_span) = self.parse_call_args();
                Some(Expr::Call {
                    span: Span::new(left.span().start, end_span.end, left.span().start_loc, end_span.end_loc),
                    callee: Box::new(left),
                    type_args: Vec::new(),
                    args,
                    arg_names,
                })
            }
            _ => None,
        }
    }

    pub(crate) fn parse_call_args(&mut self) -> (Vec<Expr>, Vec<Option<String>>, Span) {
        self.advance();
        let mut args = Vec::new();
        let mut arg_names = Vec::new();
        while self.current_token.kind != TokenKind::CloseParen
            && self.current_token.kind != TokenKind::Eof
        {
            let mut label: Option<String> = None;
            if let TokenKind::Identifier(id) = &self.current_token.kind {
                if self.peek_token.kind == TokenKind::Colon {
                    label = Some(id.clone());
                    self.advance(); // name
                    self.advance(); // :
                }
            }
            if let Some(arg) = self.parse_expression(Precedence::Lowest) {
                args.push(arg);
                arg_names.push(label);
            } else {
                self.advance();
            }
            if self.current_token.kind == TokenKind::Comma {
                self.advance();
            }
        }
        let end_span = self.current_token.span;
        self.expect(TokenKind::CloseParen);
        (args, arg_names, end_span)
    }
}
