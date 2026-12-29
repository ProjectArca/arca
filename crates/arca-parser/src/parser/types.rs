//! Parameter list and type annotation parsing.

use super::Parser;
use arca_ast::*;
use arca_lexer::TokenKind;

impl<'a> Parser<'a> {
    fn expect_closing_angle(&mut self) -> bool {
        if self.current_token.kind == TokenKind::Greater {
            self.advance();
            true
        } else if self.current_token.kind == TokenKind::Shr {
            self.current_token.kind = TokenKind::Greater;
            true
        } else {
            self.expect(TokenKind::Greater)
        }
    }

    pub(crate) fn parse_type_params(&mut self) -> Vec<String> {
        let mut params = Vec::new();
        if self.current_token.kind != TokenKind::Less {
            return params;
        }
        self.advance();
        while !matches!(self.current_token.kind, TokenKind::Greater | TokenKind::Shr | TokenKind::Eof) {
            if let TokenKind::Identifier(name) = &self.current_token.kind {
                params.push(name.clone());
                self.advance();
            } else {
                break;
            }
            if self.current_token.kind == TokenKind::Comma {
                self.advance();
            } else {
                break;
            }
        }
        self.expect_closing_angle();
        params
    }

    pub(crate) fn parse_generic_type_args(&mut self) -> Option<Vec<TypeAnnotation>> {
        if self.current_token.kind != TokenKind::Less {
            return None;
        }
        self.advance();
        let mut args = Vec::new();
        while !matches!(self.current_token.kind, TokenKind::Greater | TokenKind::Shr | TokenKind::Eof) {
            let pos = self.current_token.span.start;
            let ty = self.parse_type_annotation()?;
            args.push(ty);
            if self.current_token.kind == TokenKind::Comma {
                self.advance();
            } else if self.current_token.span.start == pos {
                return None;
            } else {
                break;
            }
        }
        if !matches!(self.current_token.kind, TokenKind::Greater | TokenKind::Shr) || args.is_empty() {
            return None;
        }
        self.expect_closing_angle();
        Some(args)
    }

    pub(crate) fn parse_fn_params(&mut self) -> Vec<ParamDef> {
        let (params, _, _) = self.parse_fn_params_full();
        params
    }

    pub(crate) fn parse_fn_params_full(&mut self) -> (Vec<ParamDef>, Vec<(String, Expr)>, Vec<Stmt>) {
        let mut params = Vec::new();
        let mut defaults = Vec::new();
        let mut prelude_stmts = Vec::new();
        if !self.expect(TokenKind::OpenParen) {
            return (params, defaults, prelude_stmts);
        }

        let mut props_idx = 0usize;
        while self.current_token.kind != TokenKind::CloseParen
            && self.current_token.kind != TokenKind::Eof
        {
            if self.current_token.kind == TokenKind::OpenBrace {
                // React-style destructured props param: `fn Card({ title, onClose }: CardProps)`
                let pspan = self.current_token.span;
                self.advance(); // {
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
                let synth_name = format!("__props_{}", props_idx);
                props_idx += 1;
                if self.current_token.kind == TokenKind::Colon {
                    self.advance();
                    if let Some(t) = self.parse_type_annotation() {
                        params.push(ParamDef { name: synth_name.clone(), type_ann: t, span: pspan });
                        prelude_stmts.push(Stmt::Destructure {
                            struct_name: String::new(),
                            fields,
                            init: Box::new(Expr::Identifier { name: synth_name, span: pspan }),
                            span: pspan,
                        });
                    }
                }
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                }
            } else if self.current_token.kind == TokenKind::This {
                let pspan = self.current_token.span;
                self.advance();
                params.push(ParamDef {
                    name: "self".into(),
                    type_ann: TypeAnnotation::Named("Self".into()),
                    span: pspan,
                });
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                }
            } else if let TokenKind::Identifier(pname) = &self.current_token.kind {
                let pn = pname.clone();
                let pspan = self.current_token.span;
                self.advance();

                if self.current_token.kind == TokenKind::Colon {
                    self.advance();
                    if let Some(t) = self.parse_type_annotation() {
                        params.push(ParamDef { name: pn.clone(), type_ann: t, span: pspan });
                        if self.current_token.kind == TokenKind::Assign {
                            self.advance();
                            if let Some(def_expr) = self.parse_expression(crate::precedence::Precedence::Lowest) {
                                defaults.push((pn, def_expr));
                            }
                        }
                    }
                } else if pn == "self" {
                    params.push(ParamDef {
                        name: pn,
                        type_ann: TypeAnnotation::Named("Self".into()),
                        span: pspan,
                    });
                }
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                }
            } else {
                self.advance();
            }
        }

        self.expect(TokenKind::CloseParen);
        (params, defaults, prelude_stmts)
    }

    pub(crate) fn parse_type_annotation(&mut self) -> Option<TypeAnnotation> {
        self.with_depth(|p| p.parse_type_annotation_inner())
    }

    fn parse_type_annotation_inner(&mut self) -> Option<TypeAnnotation> {
        let first = self.parse_single_type()?;
        if self.current_token.kind == TokenKind::Not {
            self.advance();
            let err = self.parse_single_type()?;
            Some(TypeAnnotation::ErrorUnion {
                ok: Box::new(first),
                err: Box::new(err),
            })
        } else if self.current_token.kind == TokenKind::Pipe {
            let mut variants = vec![first];
            while self.current_token.kind == TokenKind::Pipe {
                self.advance();
                if let Some(t) = self.parse_single_type() {
                    variants.push(t);
                }
            }
            Some(TypeAnnotation::Union(variants))
        } else {
            Some(first)
        }
    }

    pub(crate) fn parse_single_type(&mut self) -> Option<TypeAnnotation> {
        if self.current_token.kind == TokenKind::Dyn {
            self.advance();
            let inner = self.parse_single_type()?;
            return Some(TypeAnnotation::Dyn(Box::new(inner)));
        }
        if self.current_token.kind == TokenKind::Fn || self.current_token.kind == TokenKind::OpenParen {
            let had_fn_kw = self.current_token.kind == TokenKind::Fn;
            if had_fn_kw {
                self.advance();
            }
            if !self.expect(TokenKind::OpenParen) {
                return None;
            }
            let mut params = Vec::new();
            while self.current_token.kind != TokenKind::CloseParen
                && self.current_token.kind != TokenKind::Eof
            {
                if let Some(t) = self.parse_type_annotation() {
                    params.push(t);
                } else {
                    break;
                }
                if self.current_token.kind == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
            self.expect(TokenKind::CloseParen);
            if self.current_token.kind == TokenKind::Arrow
                || self.current_token.kind == TokenKind::FatArrow
            {
                self.advance();
                let ret = self.parse_type_annotation()?;
                return Some(TypeAnnotation::Fn {
                    params,
                    return_type: Box::new(ret),
                });
            }
            if !had_fn_kw && params.len() == 1 {
                // Parenthesized grouping type, e.g. `(() -> void)`
                return Some(params.into_iter().next().unwrap());
            }
            return Some(TypeAnnotation::Fn {
                params,
                return_type: Box::new(TypeAnnotation::Named("void".into())),
            });
        }
        match &self.current_token.kind {
            TokenKind::Null | TokenKind::NoneKw => {
                self.advance();
                Some(TypeAnnotation::Named("null".into()))
            }
            TokenKind::Identifier(name) => {
                let n = name.clone();
                self.advance();

                let mut base = if self.current_token.kind == TokenKind::Less {
                    self.advance();
                    let mut args = Vec::new();
                    while !matches!(self.current_token.kind, TokenKind::Greater | TokenKind::Shr | TokenKind::Eof) {
                        let pos = self.current_token.span.start;
                        if let Some(t) = self.parse_type_annotation() {
                            args.push(t);
                        } else {
                            break;
                        }
                        if self.current_token.kind == TokenKind::Comma {
                            self.advance();
                        } else if self.current_token.span.start == pos {
                            break;
                        }
                    }
                    self.expect_closing_angle();
                    if n == "ref" && args.len() == 1 {
                        Some(TypeAnnotation::Ref { inner: Box::new(args.into_iter().next().unwrap()) })
                    } else if n == "ptr" && args.len() == 1 {
                        Some(TypeAnnotation::Ptr { inner: Box::new(args.into_iter().next().unwrap()) })
                    } else {
                        Some(TypeAnnotation::Generic { name: n, args })
                    }
                } else {
                    Some(TypeAnnotation::Named(n))
                };

                // Support TypeScript `T[]` array shorthand
                while self.current_token.kind == TokenKind::OpenBracket
                    && self.peek_token.kind == TokenKind::CloseBracket
                {
                    self.advance(); // [
                    self.advance(); // ]
                    let inner = base?;
                    base = Some(TypeAnnotation::Generic { name: "List".into(), args: vec![inner] });
                }

                if self.current_token.kind == TokenKind::Question {
                    self.advance();
                    let inner = base?;
                    Some(TypeAnnotation::Generic { name: "Option".into(), args: vec![inner] })
                } else {
                    base
                }
            }
            _ => None,
        }
    }
}
