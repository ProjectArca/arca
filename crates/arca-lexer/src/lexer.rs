//! High-performance UTF-8 lexer for Arca.

use crate::scan::is_ident_start;
use crate::token::{Token, TokenKind};
use arca_ast::{Location, Span};
use std::iter::Peekable;
use std::str::CharIndices;

pub struct Lexer<'a> {
    source: &'a str,
    /// Iterator over the remaining source. It yields offsets RELATIVE to
    /// `chars_base`, so `current_byte` must always add the base back.
    pub(crate) chars: Peekable<CharIndices<'a>>,
    chars_base: usize,
    current_byte: usize,
    line: usize,
    column: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(source: &'a str) -> Self {
        // Strip UTF-8 BOM if present
        let source_clean = if source.starts_with('\u{FEFF}') {
            &source[3..]
        } else {
            source
        };

        Self {
            source: source_clean,
            chars: source_clean.char_indices().peekable(),
            chars_base: 0,
            current_byte: 0,
            line: 1,
            column: 1,
        }
    }

    pub fn source(&self) -> &'a str {
        self.source
    }

    pub fn save(&self) -> (usize, usize, usize) {
        (self.current_byte, self.line, self.column)
    }

    pub fn restore(&mut self, state: (usize, usize, usize)) {
        let (byte, line, column) = state;
        self.current_byte = byte;
        self.line = line;
        self.column = column;
        self.chars_base = byte;
        self.chars = self.source[byte..].char_indices().peekable();
    }

    pub(crate) fn peek_char(&mut self) -> Option<char> {
        self.chars.peek().map(|(_, c)| *c)
    }

    pub(crate) fn next_char(&mut self) -> Option<char> {
        if let Some((idx, c)) = self.chars.next() {
            self.current_byte = self.chars_base + idx + c.len_utf8();
            if c == '\n' {
                self.line += 1;
                self.column = 1;
            } else {
                self.column += 1;
            }
            Some(c)
        } else {
            None
        }
    }

    fn current_location(&self) -> Location {
        Location {
            line: self.line,
            column: self.column,
        }
    }

    pub fn tokenize_all(&mut self) -> Vec<Token> {
        let mut tokens = Vec::new();
        loop {
            let token = self.next_token();
            let is_eof = token.kind == TokenKind::Eof;
            tokens.push(token);
            if is_eof {
                break;
            }
        }
        tokens
    }

    pub fn next_token(&mut self) -> Token {
        self.skip_whitespace_and_comments();

        let start_byte = self.current_byte;
        let start_loc = self.current_location();

        let ch = match self.next_char() {
            Some(c) => c,
            None => {
                return Token::new(
                    TokenKind::Eof,
                    Span::new(start_byte, start_byte, start_loc, start_loc),
                );
            }
        };

        let kind = match ch {
            '(' => TokenKind::OpenParen,
            ')' => TokenKind::CloseParen,
            '{' => TokenKind::OpenBrace,
            '}' => TokenKind::CloseBrace,
            '[' => TokenKind::OpenBracket,
            ']' => TokenKind::CloseBracket,
            ';' => TokenKind::Semicolon,
            ',' => TokenKind::Comma,
            '+' => {
                if self.peek_char() == Some('=') {
                    self.next_char();
                    TokenKind::PlusAssign
                } else if self.peek_char() == Some('+') {
                    self.next_char();
                    TokenKind::PlusPlus
                } else {
                    TokenKind::Plus
                }
            }
            '*' => {
                if self.peek_char() == Some('=') {
                    self.next_char();
                    TokenKind::StarAssign
                } else {
                    TokenKind::Star
                }
            }
            '%' => TokenKind::Percent,
            '@' => TokenKind::At,

            '-' => {
                if self.peek_char() == Some('=') {
                    self.next_char();
                    TokenKind::MinusAssign
                } else if self.peek_char() == Some('-') {
                    self.next_char();
                    TokenKind::MinusMinus
                } else if self.peek_char() == Some('>') {
                    self.next_char();
                    TokenKind::Arrow
                } else {
                    TokenKind::Minus
                }
            }

            '/' => {
                if self.peek_char() == Some('=') {
                    self.next_char();
                    TokenKind::SlashAssign
                } else {
                    TokenKind::Slash
                }
            }

            '=' => {
                if self.peek_char() == Some('=') {
                    self.next_char();
                    if self.peek_char() == Some('=') {
                        self.next_char();
                        TokenKind::StrictEqual
                    } else {
                        TokenKind::Equal
                    }
                } else if self.peek_char() == Some('>') {
                    self.next_char();
                    TokenKind::FatArrow
                } else {
                    TokenKind::Assign
                }
            }

            '!' => {
                if self.peek_char() == Some('=') {
                    self.next_char();
                    if self.peek_char() == Some('=') {
                        self.next_char();
                        TokenKind::StrictNotEqual
                    } else {
                        TokenKind::NotEqual
                    }
                } else {
                    TokenKind::Not
                }
            }

            '<' => {
                if self.peek_char() == Some('=') {
                    self.next_char();
                    TokenKind::LessEqual
                } else if self.peek_char() == Some('<') {
                    self.next_char();
                    TokenKind::Shl
                } else {
                    TokenKind::Less
                }
            }

            '>' => {
                if self.peek_char() == Some('=') {
                    self.next_char();
                    TokenKind::GreaterEqual
                } else if self.peek_char() == Some('>') {
                    self.next_char();
                    TokenKind::Shr
                } else {
                    TokenKind::Greater
                }
            }

            '&' => {
                if self.peek_char() == Some('&') {
                    self.next_char();
                    TokenKind::And
                } else {
                    TokenKind::Ampersand
                }
            }

            '^' => TokenKind::Caret,

            '|' => {
                if self.peek_char() == Some('|') {
                    self.next_char();
                    TokenKind::Or
                } else {
                    TokenKind::Pipe
                }
            }

            '?' => {
                if self.peek_char() == Some('.') {
                    self.next_char();
                    TokenKind::OptionalChain
                } else if self.peek_char() == Some('?') {
                    self.next_char();
                    TokenKind::NullCoalesce
                } else {
                    TokenKind::Question
                }
            }

            ':' => {
                if self.peek_char() == Some(':') {
                    self.next_char();
                    TokenKind::ColonColon
                } else {
                    TokenKind::Colon
                }
            }

            '.' => TokenKind::Dot,

            '"' => self.scan_string(start_byte),
            '`' => self.scan_template_string(),
            '\'' => self.scan_char(),

            c if c.is_ascii_digit() => self.scan_number(c),
            c if is_ident_start(c) => self.scan_identifier_or_keyword(c),

            unsupported => TokenKind::Error(format!("Illegal character: '{}'", unsupported)),
        };

        let end_byte = self.current_byte;
        let end_loc = self.current_location();

        Token::new(kind, Span::new(start_byte, end_byte, start_loc, end_loc))
    }

    fn skip_whitespace_and_comments(&mut self) {
        while let Some(c) = self.peek_char() {
            if c.is_whitespace() {
                self.next_char();
            } else if c == '/' {
                // Peek ahead for comment
                let mut clone = self.chars.clone();
                clone.next(); // skip current '/'
                if let Some((_, next_c)) = clone.next() {
                    if next_c == '/' {
                        // Line comment
                        self.next_char(); // '/'
                        self.next_char(); // '/'
                        while let Some(ch) = self.peek_char() {
                            if ch == '\n' {
                                break;
                            }
                            self.next_char();
                        }
                    } else if next_c == '*' {
                        // Block comment
                        self.next_char(); // '/'
                        self.next_char(); // '*'
                        while let Some(ch) = self.next_char() {
                            if ch == '*' && self.peek_char() == Some('/') {
                                self.next_char();
                                break;
                            }
                        }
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
    }
}
