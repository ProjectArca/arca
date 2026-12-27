//! For-loop and let/const/destructure statement parsing.

use super::Parser;
use crate::precedence::Precedence;
use arca_ast::*;
use arca_diagnostics::Diagnostic;
use arca_lexer::TokenKind;

impl<'a> Parser<'a> {
    pub(crate) fn parse_for_stmt(&mut self) -> Option<Stmt> {
        let start_span = self.current_token.span;
        self.advance(); // for

        if self.current_token.kind == TokenKind::Let {
            self.advance();
            let name = match &self.current_token.kind {
                TokenKind::Identifier(id) => id.clone(),
                _ => return None,
            };
            let init_span = self.current_token.span;
            self.advance();
            self.expect(TokenKind::Assign);
            let init_val = self.parse_expression(Precedence::Lowest)?;
            self.expect(TokenKind::Semicolon);
            let cond = self.parse_expression(Precedence::Lowest)?;
            self.expect(TokenKind::Semicolon);

            let update_var = match &self.current_token.kind {
                TokenKind::Identifier(id) => id.clone(),
                _ => String::new(),
            };
            let update_stmt = if !update_var.is_empty() {
                let u_span = self.current_token.span;
                self.advance();
                match &self.current_token.kind {
                    TokenKind::PlusAssign => {
                        self.advance();
                        let rhs = self.parse_expression(Precedence::Lowest)?;
                        Some(Stmt::Assign {
                            target: update_var.clone(),
                            value: Box::new(Expr::Binary {
                                left: Box::new(Expr::Identifier { name: update_var, span: u_span }),
                                op: BinaryOp::Add,
                                right: Box::new(rhs),
                                span: u_span,
                            }),
                            span: u_span,
                        })
                    }
                    TokenKind::MinusAssign => {
                        self.advance();
                        let rhs = self.parse_expression(Precedence::Lowest)?;
                        Some(Stmt::Assign {
                            target: update_var.clone(),
                            value: Box::new(Expr::Binary {
                                left: Box::new(Expr::Identifier { name: update_var, span: u_span }),
                                op: BinaryOp::Sub,
                                right: Box::new(rhs),
                                span: u_span,
                            }),
                            span: u_span,
                        })
                    }
                    TokenKind::StarAssign => {
                        self.advance();
                        let rhs = self.parse_expression(Precedence::Lowest)?;
                        Some(Stmt::Assign {
                            target: update_var.clone(),
                            value: Box::new(Expr::Binary {
                                left: Box::new(Expr::Identifier { name: update_var, span: u_span }),
                                op: BinaryOp::Mul,
                                right: Box::new(rhs),
                                span: u_span,
                            }),
                            span: u_span,
                        })
                    }
                    TokenKind::SlashAssign => {
                        self.advance();
                        let rhs = self.parse_expression(Precedence::Lowest)?;
                        Some(Stmt::Assign {
                            target: update_var.clone(),
                            value: Box::new(Expr::Binary {
                                left: Box::new(Expr::Identifier { name: update_var, span: u_span }),
                                op: BinaryOp::Div,
                                right: Box::new(rhs),
                                span: u_span,
                            }),
                            span: u_span,
                        })
                    }
                    TokenKind::Assign => {
                        self.advance();
                        let rhs = self.parse_expression(Precedence::Lowest)?;
                        Some(Stmt::Assign {
                            target: update_var,
                            value: Box::new(rhs),
                            span: u_span,
                        })
                    }
                    _ => None,
                }
            } else {
                None
            };
            let body = self.parse_block_expr()?;
            let end_span = body.span;
            let init_stmt = Stmt::VarDecl {
                is_const: false,
                is_mut: true,
                name,
                type_ann: None,
                init: Some(init_val),
                span: init_span,
            };

            return Some(Stmt::Expr {
                expr: Expr::ForLoop {
                    init: Some(Box::new(init_stmt)),
                    cond: Some(Box::new(cond)),
                    update: update_stmt.map(Box::new),
                    body,
                    span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
                },
                has_semicolon: false,
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
            });
        }

        let first = match &self.current_token.kind {
            TokenKind::Identifier(id) => id.clone(),
            _ => return None,
        };
        self.advance();

        let (index_var, item_var) = if self.current_token.kind == TokenKind::Comma {
            self.advance();
            let second = match &self.current_token.kind {
                TokenKind::Identifier(id) => id.clone(),
                _ => return None,
            };
            self.advance();
            (Some(first), second)
        } else {
            (None, first)
        };

        if self.current_token.kind != TokenKind::Identifier("in".into()) {
            self.diagnostics.push(
                Diagnostic::error("Expected 'in' in for loop")
                    .with_code("E0108")
                    .with_span(self.current_token.span),
            );
            return None;
        }
        self.advance();

        let iterable = self.parse_expression(Precedence::Lowest)?;
        let body = self.parse_block_expr()?;
        let end_span = body.span;

        Some(Stmt::Expr {
            expr: Expr::ForIn {
                index_var,
                item_var,
                iterable: Box::new(iterable),
                body,
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
            },
            has_semicolon: false,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    pub(crate) fn parse_var_or_destructure_stmt(&mut self) -> Option<Stmt> {
        let is_const = self.current_token.kind == TokenKind::Const;
        let start_span = self.current_token.span;
        self.advance();

        let is_mut = if !is_const && self.current_token.kind == TokenKind::Mut {
            self.advance();
            true
        } else {
            false
        };

        // Array/tuple destructuring: `let [count, setCount] = useState(0)`
        if self.current_token.kind == TokenKind::OpenBracket {
            self.advance();
            let mut names = Vec::new();
            while self.current_token.kind != TokenKind::CloseBracket
                && self.current_token.kind != TokenKind::Eof
            {
                if let TokenKind::Identifier(n) = &self.current_token.kind {
                    names.push(n.clone());
                    self.advance();
                } else {
                    break;
                }
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                }
            }
            self.expect(TokenKind::CloseBracket);
            self.expect(TokenKind::Assign);
            let init = self.parse_expression(Precedence::Lowest)?;
            if self.current_token.kind == TokenKind::Semicolon {
                self.advance();
            }
            let end_span = self.current_token.span;
            return Some(Stmt::ArrayDestructure {
                names,
                init: Box::new(init),
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
            });
        }

        // Anonymous struct/object destructuring: `let { task, onClose } = props`
        if self.current_token.kind == TokenKind::OpenBrace {
            self.advance();
            let mut fields = Vec::new();
            while self.current_token.kind != TokenKind::CloseBrace
                && self.current_token.kind != TokenKind::Eof
            {
                if let TokenKind::Identifier(fname) = &self.current_token.kind {
                    fields.push(fname.clone());
                    self.advance();
                } else {
                    break;
                }
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                }
            }
            self.expect(TokenKind::CloseBrace);
            self.expect(TokenKind::Assign);
            let init = self.parse_expression(Precedence::Lowest)?;
            if self.current_token.kind == TokenKind::Semicolon {
                self.advance();
            }
            let end_span = self.current_token.span;
            return Some(Stmt::Destructure {
                struct_name: String::new(),
                fields,
                init: Box::new(init),
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
            });
        }

        let name = match &self.current_token.kind {
            TokenKind::Identifier(id) => id.clone(),
            _ => return None,
        };
        self.advance();

        if self.current_token.kind == TokenKind::OpenBrace
            && name.chars().next().map_or(false, |c| c.is_uppercase())
        {
            self.advance();
            let mut fields = Vec::new();
            while self.current_token.kind != TokenKind::CloseBrace
                && self.current_token.kind != TokenKind::Eof
            {
                if let TokenKind::Identifier(fname) = &self.current_token.kind {
                    fields.push(fname.clone());
                    self.advance();
                }
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                }
            }
            self.expect(TokenKind::CloseBrace);
            self.expect(TokenKind::Assign);
            let init = self.parse_expression(Precedence::Lowest)?;
            if self.current_token.kind == TokenKind::Semicolon {
                self.advance();
            }
            let end_span = self.current_token.span;
            return Some(Stmt::Destructure {
                struct_name: name,
                fields,
                init: Box::new(init),
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
            });
        }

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
        if self.current_token.kind == TokenKind::Semicolon {
            self.advance();
        }

        Some(Stmt::VarDecl {
            is_const,
            is_mut,
            name,
            type_ann,
            init,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }
}
