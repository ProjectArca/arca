//! Prefix expression parsing (literals, identifiers, parens/closures, arrays, unary).

use super::Parser;
use crate::precedence::Precedence;
use arca_ast::*;
use arca_diagnostics::Diagnostic;
use arca_lexer::{Lexer, TemplatePart, TokenKind};

impl<'a> Parser<'a> {
    pub(crate) fn parse_prefix_expression(&mut self) -> Option<Expr> {
        let token = self.current_token.clone();
        match &token.kind {
            TokenKind::IntLiteral(n) => {
                self.advance();
                Some(Expr::Literal { value: LiteralKind::Int(*n), span: token.span })
            }
            TokenKind::FloatLiteral(f) => {
                self.advance();
                Some(Expr::Literal { value: LiteralKind::Float(*f), span: token.span })
            }
            TokenKind::StringLiteral(s) => {
                self.advance();
                Some(Expr::Literal { value: LiteralKind::String(s.clone()), span: token.span })
            }
            TokenKind::TemplateString(parts) => {
                let parts = parts.clone();
                self.advance();
                let mut ast_parts = Vec::with_capacity(parts.len());
                for p in parts {
                    match p {
                        TemplatePart::Lit(s) => ast_parts.push(TemplateAstPart::Lit(s)),
                        TemplatePart::ExprSrc(src) => {
                            let mut sub = Parser::new(Lexer::new(&src)).with_jsx(self.jsx_mode);
                            match sub.parse_expression(Precedence::Lowest) {
                                Some(expr) => {
                                    self.diagnostics.extend(sub.diagnostics);
                                    ast_parts.push(TemplateAstPart::Expr(expr));
                                }
                                None => {
                                    self.diagnostics.extend(sub.diagnostics);
                                    self.diagnostics.push(
                                        Diagnostic::error("Invalid expression inside `${...}` template literal")
                                            .with_code("E0106")
                                            .with_span(token.span),
                                    );
                                    return None;
                                }
                            }
                        }
                    }
                }
                Some(Expr::Template { parts: ast_parts, span: token.span })
            }
            TokenKind::CharLiteral(c) => {
                self.advance();
                Some(Expr::Literal { value: LiteralKind::Char(*c), span: token.span })
            }
            TokenKind::True => {
                self.advance();
                Some(Expr::Literal { value: LiteralKind::Bool(true), span: token.span })
            }
            TokenKind::False => {
                self.advance();
                Some(Expr::Literal { value: LiteralKind::Bool(false), span: token.span })
            }
            TokenKind::NoneKw | TokenKind::Null => {
                self.advance();
                Some(Expr::Literal { value: LiteralKind::None, span: token.span })
            }
            TokenKind::This => {
                self.advance();
                Some(Expr::Identifier { name: "self".into(), span: token.span })
            }
            TokenKind::Identifier(id) => self.parse_ident_prefix(id.clone(), token.span),
            TokenKind::OpenParen => self.parse_paren_or_closure(token.span),
            TokenKind::OpenBracket => {
                self.advance();
                let prev_allow_struct = self.allow_struct_lit;
                self.allow_struct_lit = true;
                let mut elements = Vec::new();
                while self.current_token.kind != TokenKind::CloseBracket && self.current_token.kind != TokenKind::Eof {
                    if let Some(elem) = self.parse_expression(Precedence::Lowest) {
                        elements.push(elem);
                    }
                    if self.current_token.kind == TokenKind::Comma {
                        self.advance();
                    } else {
                        break;
                    }
                }
                self.allow_struct_lit = prev_allow_struct;
                self.expect(TokenKind::CloseBracket);
                Some(Expr::Array(elements))
            }
            TokenKind::Minus => {
                self.advance();
                let right = self.parse_expression(Precedence::Unary)?;
                let end_span = right.span();
                Some(Expr::Unary {
                    op: UnaryOp::Neg,
                    span: Span::new(token.span.start, end_span.end, token.span.start_loc, end_span.end_loc),
                    expr: Box::new(right),
                })
            }
            TokenKind::Not => {
                self.advance();
                let right = self.parse_expression(Precedence::Unary)?;
                let end_span = right.span();
                Some(Expr::Unary {
                    op: UnaryOp::Not,
                    span: Span::new(token.span.start, end_span.end, token.span.start_loc, end_span.end_loc),
                    expr: Box::new(right),
                })
            }
            TokenKind::If => self.parse_if_expr(),
            TokenKind::Match => self.parse_match_expr(),
            TokenKind::Switch => self.parse_switch_expr(),
            TokenKind::Comptime => self.parse_comptime_expr(token.span),
            TokenKind::Loop => self.parse_loop_expr(token.span),
            TokenKind::Move | TokenKind::Borrow => self.parse_ownership_expr(token.kind, token.span),
            TokenKind::Spawn => self.parse_spawn_expr(token.span),
            TokenKind::Try => self.parse_try_expr(token.span),
            TokenKind::Group => self.parse_group_expr(token.span),
            TokenKind::ThrowKw => self.parse_throw_expr(),
            TokenKind::OpenBrace => self.parse_block_expr().map(Expr::Block),
            TokenKind::Less if self.jsx_mode => self.parse_jsx_element(),
            _ => None,
        }
    }

    fn parse_ident_prefix(&mut self, name: String, span: Span) -> Option<Expr> {
        self.advance();

        // Single-parameter arrow closure shorthand: `x => expr`
        if self.current_token.kind == TokenKind::FatArrow {
            self.advance();
            let body = self.parse_expression(Precedence::Lowest)?;
            let end_span = body.span();
            return Some(Expr::Closure {
                params: vec![ParamDef {
                    name,
                    type_ann: TypeAnnotation::Named("i64".into()),
                    span,
                }],
                body: Box::new(body),
                span: Span::new(span.start, end_span.end, span.start_loc, end_span.end_loc),
            });
        }

        if name.starts_with('@') && self.current_token.kind == TokenKind::OpenParen {
            self.advance();
            let mut args = Vec::new();
            while self.current_token.kind != TokenKind::CloseParen
                && self.current_token.kind != TokenKind::Eof
            {
                if let Some(arg) = self.parse_expression(Precedence::Lowest) {
                    args.push(arg);
                } else {
                    self.advance();
                }
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                }
            }
            let end_span = self.current_token.span;
            self.expect(TokenKind::CloseParen);
            return Some(Expr::IntrinsicCall {
                name,
                args,
                span: Span::new(span.start, end_span.end, span.start_loc, end_span.end_loc),
            });
        }

        if self.allow_struct_lit
            && self.current_token.kind == TokenKind::OpenBrace
            && name.chars().next().map_or(false, |c| c.is_uppercase())
        {
            return self.parse_struct_literal(name, span);
        }

        if self.current_token.kind == TokenKind::Less {
            let saved_lex = self.lexer.save();
            let saved_cur = self.current_token.clone();
            let saved_peek = self.peek_token.clone();
            let diag_len = self.diagnostics.len();

            if let Some(type_args) = self.parse_generic_type_args() {
                if self.diagnostics.len() == diag_len {
                    if self.allow_struct_lit
                        && self.current_token.kind == TokenKind::OpenBrace
                        && name.chars().next().map_or(false, |c| c.is_uppercase())
                    {
                        return self.parse_struct_literal_with_types(name, type_args, span);
                    }
                    if self.current_token.kind == TokenKind::OpenParen {
                        let (args, arg_names, end_span) = self.parse_call_args();
                        return Some(Expr::Call {
                            callee: Box::new(Expr::Identifier { name, span }),
                            type_args,
                            args,
                            arg_names,
                            span: Span::new(span.start, end_span.end, span.start_loc, end_span.end_loc),
                        });
                    }
                    if self.current_token.kind == TokenKind::Dot
                        && name.chars().next().map_or(false, |c| c.is_uppercase())
                    {
                        if let TokenKind::Identifier(method) = self.peek_token.kind.clone() {
                            self.advance(); // .
                            let mspan = self.current_token.span;
                            self.advance(); // method
                            if self.current_token.kind == TokenKind::OpenParen {
                                let (args, arg_names, end_span) = self.parse_call_args();
                                return Some(Expr::Call {
                                    callee: Box::new(Expr::MemberAccess {
                                        object: Box::new(Expr::Identifier { name, span }),
                                        property: method,
                                        is_optional: false,
                                        span: Span::new(span.start, mspan.end, span.start_loc, mspan.end_loc),
                                    }),
                                    type_args,
                                    args,
                                    arg_names,
                                    span: Span::new(span.start, end_span.end, span.start_loc, end_span.end_loc),
                                });
                            }
                        }
                    }
                }
            }

            self.lexer.restore(saved_lex);
            self.current_token = saved_cur;
            self.peek_token = saved_peek;
            self.diagnostics.truncate(diag_len);
        }

        Some(Expr::Identifier { name, span })
    }

    fn parse_paren_or_closure(&mut self, start_span: Span) -> Option<Expr> {
        let saved_lex = self.lexer.save();
        let saved_current = self.current_token.clone();
        let saved_peek = self.peek_token.clone();

        self.advance();
        if self.current_token.kind == TokenKind::CloseParen
            && self.peek_token.kind == TokenKind::FatArrow
        {
            self.advance();
            self.advance();
            let body = self.parse_expression(Precedence::Lowest)?;
            let end_span = body.span();
            return Some(Expr::Closure {
                params: Vec::new(),
                body: Box::new(body),
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
            });
        }

        let mut params = Vec::new();
        let mut ok = true;
        loop {
            match &self.current_token.kind {
                TokenKind::CloseParen => {
                    self.advance();
                    break;
                }
                TokenKind::Identifier(pname) => {
                    let pn = pname.clone();
                    let pspan = self.current_token.span;
                    self.advance();
                    let type_ann = if self.current_token.kind == TokenKind::Colon {
                        self.advance();
                        self.parse_type_annotation()
                    } else {
                        None
                    };
                    params.push(ParamDef {
                        name: pn,
                        type_ann: type_ann.unwrap_or(TypeAnnotation::Named("i64".into())),
                        span: pspan,
                    });
                    if self.current_token.kind == TokenKind::Comma {
                        self.advance();
                    }
                }
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok && self.current_token.kind == TokenKind::FatArrow {
            self.advance();
            let body = self.parse_expression(Precedence::Lowest)?;
            let end_span = body.span();
            return Some(Expr::Closure {
                params,
                body: Box::new(body),
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
            });
        }

        self.lexer.restore(saved_lex);
        self.current_token = saved_current;
        self.peek_token = saved_peek;
        self.advance();
        let prev = self.allow_struct_lit;
        self.allow_struct_lit = true;
        let expr = self.parse_expression(Precedence::Lowest);
        self.allow_struct_lit = prev;
        let expr = expr?;
        self.expect(TokenKind::CloseParen);
        Some(expr)
    }
}
