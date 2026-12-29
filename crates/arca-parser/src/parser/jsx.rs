//! JSX element and fragment parsing for `.arcax` files.

use super::Parser;
use crate::precedence::Precedence;
use arca_ast::*;
use arca_diagnostics::Diagnostic;
use arca_lexer::TokenKind;

impl<'a> Parser<'a> {
    pub(crate) fn parse_jsx_element(&mut self) -> Option<Expr> {
        let start_span = self.current_token.span;
        // Fragment: `<> ... </>`
        if self.current_token.kind == TokenKind::Less && self.peek_token.kind == TokenKind::Greater {
            self.advance(); // `<`
            let gt_span = self.current_token.span;
            let (children, end_span) = self.parse_jsx_children("", gt_span);
            return Some(Expr::JsxFragment {
                children,
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
            });
        }

        self.advance(); // consume `<`

        let tag = self.parse_jsx_tag_name()?;
        let attrs = self.parse_jsx_attributes();

        // Self-closing: `<Tag ... />`
        if self.current_token.kind == TokenKind::Slash {
            self.advance(); // `/`
            let end_span = self.current_token.span;
            self.expect(TokenKind::Greater);
            return Some(Expr::JsxElement {
                tag,
                attrs,
                children: Vec::new(),
                self_closing: true,
                span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
            });
        }

        if self.current_token.kind != TokenKind::Greater {
            self.diagnostics.push(
                Diagnostic::error(format!("Expected `>` or `/>` to close `<{}>` opening tag", tag))
                    .with_code("E0151")
                    .with_span(self.current_token.span),
            );
            return None;
        }
        let gt_span = self.current_token.span;
        let (children, end_span) = self.parse_jsx_children(&tag, gt_span);

        Some(Expr::JsxElement {
            tag,
            attrs,
            children,
            self_closing: false,
            span: Span::new(start_span.start, end_span.end, start_span.start_loc, end_span.end_loc),
        })
    }

    fn parse_jsx_tag_name(&mut self) -> Option<String> {
        let mut name = match &self.current_token.kind {
            TokenKind::Identifier(id) => id.clone(),
            _ => {
                self.diagnostics.push(
                    Diagnostic::error("Expected JSX tag name after `<`")
                        .with_code("E0152")
                        .with_span(self.current_token.span),
                );
                return None;
            }
        };
        self.advance();
        while self.current_token.kind == TokenKind::Dot {
            self.advance();
            match &self.current_token.kind {
                TokenKind::Identifier(part) => {
                    name.push('.');
                    name.push_str(part);
                    self.advance();
                }
                _ => break,
            }
        }
        Some(name)
    }

    fn jsx_attr_ident(&self) -> Option<String> {
        match &self.current_token.kind {
            TokenKind::Identifier(id) => Some(id.clone()),
            TokenKind::Type => Some("type".into()),
            TokenKind::Class => Some("class".into()),
            TokenKind::For => Some("for".into()),
            TokenKind::Match => Some("match".into()),
            TokenKind::Switch => Some("switch".into()),
            TokenKind::Case => Some("case".into()),
            TokenKind::DefaultKw => Some("default".into()),
            TokenKind::Readonly => Some("readonly".into()),
            TokenKind::Function => Some("function".into()),
            TokenKind::Group => Some("group".into()),
            TokenKind::ErrorKw => Some("error".into()),
            TokenKind::Loop => Some("loop".into()),
            TokenKind::Async => Some("async".into()),
            TokenKind::Move => Some("move".into()),
            _ => None,
        }
    }

    fn parse_jsx_attributes(&mut self) -> Vec<JsxAttr> {
        let mut attrs = Vec::new();
        while !matches!(
            self.current_token.kind,
            TokenKind::Greater | TokenKind::Slash | TokenKind::Eof
        ) {
            // Spread attribute: `{...props}`
            if self.current_token.kind == TokenKind::OpenBrace {
                let aspan = self.current_token.span;
                self.advance(); // `{`
                if self.current_token.kind == TokenKind::Dot
                    && self.peek_token.kind == TokenKind::Dot
                {
                    self.advance();
                    self.advance();
                    if self.current_token.kind == TokenKind::Dot {
                        self.advance();
                    }
                    if let Some(expr) = self.parse_expression(Precedence::Lowest) {
                        let end = self.current_token.span;
                        self.expect(TokenKind::CloseBrace);
                        attrs.push(JsxAttr::Spread {
                            expr,
                            span: Span::new(aspan.start, end.end, aspan.start_loc, end.end_loc),
                        });
                        continue;
                    }
                }
                // Recover from malformed spread
                while self.current_token.kind != TokenKind::CloseBrace
                    && self.current_token.kind != TokenKind::Eof
                {
                    self.advance();
                }
                self.expect(TokenKind::CloseBrace);
                continue;
            }

            let Some(mut name) = self.jsx_attr_ident() else {
                break;
            };
            let aspan = self.current_token.span;
            let mut end_span = aspan;
            self.advance();

            // Support hyphenated names like `data-id` or `aria-label`.
            while self.current_token.kind == TokenKind::Minus {
                self.advance();
                if let Some(part) = self.jsx_attr_ident() {
                    name.push('-');
                    name.push_str(&part);
                    end_span = self.current_token.span;
                    self.advance();
                } else {
                    break;
                }
            }

            if self.current_token.kind == TokenKind::Assign {
                self.advance(); // `=`
                match &self.current_token.kind {
                    TokenKind::StringLiteral(s) => {
                        let s = s.clone();
                        let vspan = self.current_token.span;
                        self.advance();
                        attrs.push(JsxAttr::Named {
                            name,
                            value: Some(Expr::Literal {
                                value: LiteralKind::String(s),
                                span: vspan,
                            }),
                            span: Span::new(aspan.start, vspan.end, aspan.start_loc, vspan.end_loc),
                        });
                    }
                    TokenKind::OpenBrace => {
                        self.advance(); // `{`
                        let val = self.parse_expression(Precedence::Lowest);
                        let cspan = self.current_token.span;
                        self.expect(TokenKind::CloseBrace);
                        attrs.push(JsxAttr::Named {
                            name,
                            value: val,
                            span: Span::new(aspan.start, cspan.end, aspan.start_loc, cspan.end_loc),
                        });
                    }
                    _ => {
                        self.diagnostics.push(
                            Diagnostic::error(format!(
                                "JSX attribute `{}` value must be a string literal or `{{expr}}`",
                                name
                            ))
                            .with_code("E0153")
                            .with_span(self.current_token.span),
                        );
                        self.advance();
                    }
                }
            } else {
                // Boolean shorthand: `disabled` => `true`
                attrs.push(JsxAttr::Named {
                    name,
                    value: None,
                    span: Span::new(aspan.start, end_span.end, aspan.start_loc, end_span.end_loc),
                });
            }
        }
        attrs
    }

    fn refill_from(&mut self, byte: usize, loc: Location) {
        self.lexer.restore((byte, loc.line, loc.column));
        self.current_token = self.lexer.next_token();
        self.peek_token = self.lexer.next_token();
    }

    /// Scans JSX children starting immediately after the opening `>` (`gt_span`).
    /// Leaves `self.current_token` and `self.peek_token` positioned cleanly after the closing `>`.
    fn parse_jsx_children(&mut self, open_tag: &str, gt_span: Span) -> (Vec<JsxChild>, Span) {
        let mut children = Vec::new();
        let src = self.lexer.source();
        let mut byte = gt_span.end;
        let mut line = gt_span.end_loc.line;
        let mut col = gt_span.end_loc.column;

        loop {
            if byte >= src.len() {
                self.diagnostics.push(
                    Diagnostic::error(if open_tag.is_empty() {
                        "Unclosed JSX fragment `<>` (expected `</>`)".to_string()
                    } else {
                        format!("Unclosed JSX element `<{}>` (expected `</{}>`)", open_tag, open_tag)
                    })
                    .with_code("E0150")
                    .with_span(gt_span),
                );
                self.refill_from(byte, Location { line, column: col });
                return (children, gt_span);
            }

            // Collect raw text until `<` or `{`
            let text_start = byte;
            let text_start_loc = Location { line, column: col };
            let mut slice_iter = src[byte..].char_indices();
            while let Some((off, ch)) = slice_iter.next() {
                if ch == '<' || ch == '{' {
                    byte = text_start + off;
                    break;
                }
                if ch == '\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                byte = text_start + off + ch.len_utf8();
            }

            if byte > text_start {
                let raw = &src[text_start..byte];
                let cleaned = clean_jsx_text(raw);
                if !cleaned.is_empty() {
                    let tspan = Span::new(text_start, byte, text_start_loc, Location { line, column: col });
                    children.push(JsxChild::Text(cleaned, tspan));
                }
            }

            if byte >= src.len() {
                continue;
            }

            let next_ch = src[byte..].chars().next().unwrap();
            if next_ch == '{' {
                // Expression interpolation `{expr}` or `{/* comment */}` or `{for item in xs { ... }}`
                self.refill_from(byte, Location { line, column: col });
                self.advance(); // consume `{`
                if self.current_token.kind == TokenKind::CloseBrace {
                    // Empty `{}` or `{/* comment */}`
                    let rspan = self.current_token.span;
                    byte = rspan.end;
                    line = rspan.end_loc.line;
                    col = rspan.end_loc.column;
                    continue;
                }
                let expr = if self.current_token.kind == TokenKind::For {
                    self.parse_for_expr_in_jsx()
                } else {
                    self.parse_expression(Precedence::Lowest)
                };
                if let Some(e) = expr {
                    children.push(JsxChild::Expr(e));
                }
                if self.current_token.kind != TokenKind::CloseBrace {
                    self.diagnostics.push(
                        Diagnostic::error("Expected `}` to close JSX expression")
                            .with_code("E0154")
                            .with_span(self.current_token.span),
                    );
                    while self.current_token.kind != TokenKind::CloseBrace
                        && self.current_token.kind != TokenKind::Eof
                    {
                        self.advance();
                    }
                }
                let rspan = self.current_token.span;
                byte = rspan.end;
                line = rspan.end_loc.line;
                col = rspan.end_loc.column;
            } else if next_ch == '<' {
                if src[byte..].starts_with("</") {
                    // Closing tag `</Tag>` or `</>`
                    self.refill_from(byte, Location { line, column: col });
                    let close_start = self.current_token.span;
                    self.advance(); // `<`
                    self.advance(); // `/`
                    let close_tag = if self.current_token.kind == TokenKind::Greater {
                        String::new()
                    } else {
                        self.parse_jsx_tag_name().unwrap_or_default()
                    };
                    if close_tag != open_tag {
                        let expected = if open_tag.is_empty() { "</>".to_string() } else { format!("</{}>", open_tag) };
                        let found = if close_tag.is_empty() { "</>".to_string() } else { format!("</{}>", close_tag) };
                        self.diagnostics.push(
                            Diagnostic::error(format!(
                                "Mismatched JSX closing tag: expected `{}`, found `{}`",
                                expected, found
                            ))
                            .with_code("E0150")
                            .with_span(close_start),
                        );
                    }
                    let end_span = self.current_token.span;
                    self.expect(TokenKind::Greater);
                    return (children, end_span);
                } else {
                    // Nested JSX element or fragment
                    self.refill_from(byte, Location { line, column: col });
                    if let Some(child_el) = self.parse_jsx_element() {
                        let cspan = child_el.span();
                        children.push(JsxChild::Element(child_el));
                        byte = cspan.end;
                        line = cspan.end_loc.line;
                        col = cspan.end_loc.column;
                    } else {
                        // Advance past `<` to avoid infinite loop on syntax error
                        byte += 1;
                        col += 1;
                    }
                }
            }
        }
    }

    fn parse_for_expr_in_jsx(&mut self) -> Option<Expr> {
        // Reuse statement `for` parsing (`for item in list { <Tag /> }`), which returns `Stmt::Expr`.
        match self.parse_for_stmt()? {
            Stmt::Expr { expr, .. } => Some(expr),
            _ => None,
        }
    }
}

/// Apply standard JSX whitespace collapsing rules:
/// - If text contains a newline, trim leading/trailing blank lines and collapse
///   each newline + indentation sequence into a single space.
/// - Single-line text preserves internal spacing (e.g. `"Count: "` before `{count}`).
fn clean_jsx_text(raw: &str) -> String {
    if !raw.contains('\n') {
        return raw.to_string();
    }
    let lines: Vec<&str> = raw.split('\n').collect();
    let mut parts: Vec<&str> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut s = *line;
        if i > 0 {
            s = s.trim_start();
        }
        if i + 1 < lines.len() {
            s = s.trim_end();
        }
        if !s.is_empty() {
            parts.push(s);
        }
    }
    parts.join(" ")
}
