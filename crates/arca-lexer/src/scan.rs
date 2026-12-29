//! Literal and identifier scanning helpers for the Arca lexer.

use crate::lexer::Lexer;
use crate::token::{TemplatePart, TokenKind};

impl<'a> Lexer<'a> {
    pub(crate) fn scan_identifier_or_keyword(&mut self, first: char) -> TokenKind {
        let mut text = String::new();
        text.push(first);

        while let Some(c) = self.peek_char() {
            if is_ident_continue(c) {
                text.push(c);
                self.next_char();
            } else {
                break;
            }
        }

        match text.as_str() {
            "let" => TokenKind::Let,
            "const" => TokenKind::Const,
            "fn" => TokenKind::Fn,
            "function" => TokenKind::Function,
            "struct" => TokenKind::Struct,
            "class" => TokenKind::Class,
            "enum" => TokenKind::Enum,
            "impl" => TokenKind::Impl,
            "extend" => TokenKind::Extend,
            "capability" => TokenKind::Capability,
            "import" => TokenKind::Import,
            "export" => TokenKind::Export,
            "borrow" => TokenKind::Borrow,
            "move" => TokenKind::Move,
            "unsafe" => TokenKind::Unsafe,
            "comptime" => TokenKind::Comptime,
            "spawn" => TokenKind::Spawn,
            "defer" => TokenKind::Defer,
            "match" => TokenKind::Match,
            "switch" => TokenKind::Switch,
            "case" => TokenKind::Case,
            "default" => TokenKind::DefaultKw,
            "if" => TokenKind::If,
            "else" => TokenKind::Else,
            "return" => TokenKind::Return,
            "for" => TokenKind::For,
            "while" => TokenKind::While,
            "loop" => TokenKind::Loop,
            "mut" => TokenKind::Mut,
            "readonly" => TokenKind::Readonly,
            "type" => TokenKind::Type,
            "interface" => TokenKind::Interface,
            "implements" => TokenKind::Implements,
            "dyn" => TokenKind::Dyn,
            "async" => TokenKind::Async,
            "await" => TokenKind::Await,
            "actor" => TokenKind::Actor,
            "error" => TokenKind::ErrorKw,
            "extern" => TokenKind::Extern,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            "none" => TokenKind::NoneKw,
            "null" => TokenKind::Null,
            "this" => TokenKind::This,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "throw" => TokenKind::ThrowKw,
            "try" => TokenKind::Try,
            "catch" => TokenKind::Catch,
            "group" => TokenKind::Group,
            "test" => TokenKind::Test,
            "bench" => TokenKind::Bench,
            _ => TokenKind::Identifier(text),
        }
    }

    pub(crate) fn scan_number(&mut self, first: char) -> TokenKind {
        let mut raw = String::new();
        raw.push(first);

        if first == '0' {
            if let Some('x') | Some('X') = self.peek_char() {
                raw.push(self.next_char().unwrap());
                while let Some(c) = self.peek_char() {
                    if c.is_ascii_hexdigit() || c == '_' {
                        if c != '_' {
                            raw.push(c);
                        }
                        self.next_char();
                    } else {
                        break;
                    }
                }
                return match i64::from_str_radix(&raw[2..], 16) {
                    Ok(val) => TokenKind::IntLiteral(val),
                    Err(_) => TokenKind::Error("Invalid hexadecimal literal".into()),
                };
            } else if let Some('b') | Some('B') = self.peek_char() {
                raw.push(self.next_char().unwrap());
                while let Some(c) = self.peek_char() {
                    if c == '0' || c == '1' || c == '_' {
                        if c != '_' {
                            raw.push(c);
                        }
                        self.next_char();
                    } else {
                        break;
                    }
                }
                return match i64::from_str_radix(&raw[2..], 2) {
                    Ok(val) => TokenKind::IntLiteral(val),
                    Err(_) => TokenKind::Error("Invalid binary literal".into()),
                };
            }
        }

        let mut is_float = false;

        while let Some(c) = self.peek_char() {
            if c.is_ascii_digit() || c == '_' {
                if c != '_' {
                    raw.push(c);
                }
                self.next_char();
            } else if c == '.' && !is_float {
                let mut clone = self.chars.clone();
                clone.next();
                if let Some((_, next_c)) = clone.next() {
                    if next_c.is_ascii_digit() {
                        is_float = true;
                        raw.push(c);
                        self.next_char();
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            } else {
                break;
            }
        }

        if is_float {
            match raw.parse::<f64>() {
                Ok(val) => TokenKind::FloatLiteral(val),
                Err(_) => TokenKind::Error("Invalid floating point literal".into()),
            }
        } else {
            match raw.parse::<i64>() {
                Ok(val) => TokenKind::IntLiteral(val),
                Err(_) => TokenKind::Error("Invalid integer literal".into()),
            }
        }
    }

    pub(crate) fn scan_string(&mut self, _start_byte: usize) -> TokenKind {
        let mut s = String::new();
        while let Some(c) = self.next_char() {
            match c {
                '"' => return TokenKind::StringLiteral(s),
                '\\' => {
                    if let Some(escaped) = self.next_char() {
                        match escaped {
                            'n' => s.push('\n'),
                            't' => s.push('\t'),
                            'r' => s.push('\r'),
                            'e' => s.push('\x1b'),
                            '\\' => s.push('\\'),
                            '"' => s.push('"'),
                            '0' => s.push('\0'),
                            'x' => {
                                let d1 = self.next_char();
                                let d2 = self.next_char();
                                if let (Some(h1), Some(h2)) = (d1, d2) {
                                    if let (Some(v1), Some(v2)) = (h1.to_digit(16), h2.to_digit(16)) {
                                        s.push((v1 * 16 + v2) as u8 as char);
                                    } else {
                                        return TokenKind::Error("Invalid \\xHH hex escape in string".into());
                                    }
                                } else {
                                    return TokenKind::Error("Unterminated \\xHH escape in string".into());
                                }
                            }
                            other => s.push(other),
                        }
                    } else {
                        return TokenKind::Error("Unterminated escape sequence in string".into());
                    }
                }
                ch => s.push(ch),
            }
        }
        TokenKind::Error("Unterminated string literal".into())
    }

    pub(crate) fn scan_template_string(&mut self) -> TokenKind {
        let mut parts = Vec::new();
        let mut lit = String::new();
        while let Some(c) = self.next_char() {
            match c {
                '`' => {
                    if !lit.is_empty() {
                        parts.push(TemplatePart::Lit(lit));
                    }
                    return TokenKind::TemplateString(parts);
                }
                '\\' => {
                    let Some(esc) = self.next_char() else {
                        return TokenKind::Error("Unterminated escape in template literal".into());
                    };
                    match esc {
                        '`' => lit.push('`'),
                        '\\' => lit.push('\\'),
                        '$' => lit.push('$'),
                        'n' => lit.push('\n'),
                        't' => lit.push('\t'),
                        'r' => lit.push('\r'),
                        'e' => lit.push('\x1b'),
                        '0' => lit.push('\0'),
                        '"' => lit.push('"'),
                        'x' => {
                            let d1 = self.next_char();
                            let d2 = self.next_char();
                            if let (Some(h1), Some(h2)) = (d1, d2) {
                                if let (Some(v1), Some(v2)) = (h1.to_digit(16), h2.to_digit(16)) {
                                    lit.push((v1 * 16 + v2) as u8 as char);
                                } else {
                                    return TokenKind::Error("Invalid \\xHH hex escape in template literal".into());
                                }
                            } else {
                                return TokenKind::Error("Unterminated \\xHH escape in template literal".into());
                            }
                        }
                        other => lit.push(other),
                    }
                }
                '$' if self.peek_char() == Some('{') => {
                    self.next_char();
                    if !lit.is_empty() {
                        parts.push(TemplatePart::Lit(std::mem::take(&mut lit)));
                    }
                    match self.scan_template_expr() {
                        Some(expr_src) => parts.push(TemplatePart::ExprSrc(expr_src)),
                        None => return TokenKind::Error("Unterminated `${...}` in template literal".into()),
                    }
                }
                ch => lit.push(ch),
            }
        }
        TokenKind::Error("Unterminated template literal".into())
    }

    fn scan_template_expr(&mut self) -> Option<String> {
        let mut expr = String::new();
        let mut depth = 1usize;
        let mut in_dq = false;
        let mut in_sq = false;
        let mut bt_depth = 0usize;
        while let Some(c) = self.next_char() {
            if in_dq {
                expr.push(c);
                if c == '\\' {
                    if let Some(e) = self.next_char() { expr.push(e); }
                } else if c == '"' {
                    in_dq = false;
                }
                continue;
            }
            if in_sq {
                expr.push(c);
                if c == '\\' {
                    if let Some(e) = self.next_char() { expr.push(e); }
                } else if c == '\'' {
                    in_sq = false;
                }
                continue;
            }
            if bt_depth > 0 {
                expr.push(c);
                if c == '\\' {
                    if let Some(e) = self.next_char() { expr.push(e); }
                } else if c == '`' {
                    bt_depth -= 1;
                }
                continue;
            }
            match c {
                '"' => { in_dq = true; expr.push(c); }
                '\'' => { in_sq = true; expr.push(c); }
                '`' => { bt_depth += 1; expr.push(c); }
                '{' => { depth += 1; expr.push(c); }
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(expr);
                    }
                    expr.push(c);
                }
                _ => expr.push(c),
            }
        }
        None
    }

    pub(crate) fn scan_char(&mut self) -> TokenKind {
        let ch = match self.next_char() {
            Some('\'') => return TokenKind::Error("Empty character literal".into()),
            Some('\\') => match self.next_char() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some('\\') => '\\',
                Some('\'') => '\'',
                Some(other) => other,
                None => return TokenKind::Error("Unterminated escape in character literal".into()),
            },
            Some(c) => c,
            None => return TokenKind::Error("Unterminated character literal".into()),
        };

        if self.next_char() == Some('\'') {
            TokenKind::CharLiteral(ch)
        } else {
            TokenKind::Error("Unterminated character literal".into())
        }
    }
}

pub(crate) fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

pub(crate) fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}
