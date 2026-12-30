//! Operator precedence levels for the Arca Pratt Parser.

use arca_lexer::TokenKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Precedence {
    Lowest = 0,
    Assign,       // =
    Ternary,      // cond ? a : b
    NullCoalesce, // ??
    LogicalOr,    // ||
    LogicalAnd,   // &&
    BitOr,        // |
    BitXor,       // ^
    BitAnd,       // &
    Equality,     // ==, !=
    Relational,   // <, <=, >, >=
    Shift,        // <<, >>
    Additive,     // +, -
    Multiplicative, // *, /, %
    Cast, // as Type
    Unary,        // !, -
    CallMember,   // (), ., ?., []
    Primary,
}

impl Precedence {
    pub fn for_token(token_kind: &TokenKind) -> Precedence {
        match token_kind {
            TokenKind::Assign => Precedence::Assign,
            TokenKind::NullCoalesce => Precedence::NullCoalesce,
            TokenKind::Or => Precedence::LogicalOr,
            TokenKind::And => Precedence::LogicalAnd,
            TokenKind::Pipe => Precedence::BitOr,
            TokenKind::Caret => Precedence::BitXor,
            TokenKind::Ampersand => Precedence::BitAnd,

            TokenKind::Equal
            | TokenKind::StrictEqual
            | TokenKind::NotEqual
            | TokenKind::StrictNotEqual => Precedence::Equality,

            TokenKind::Less
            | TokenKind::LessEqual
            | TokenKind::Greater
            | TokenKind::GreaterEqual => Precedence::Relational,

            TokenKind::Shl | TokenKind::Shr => Precedence::Shift,

            TokenKind::Plus | TokenKind::Minus => Precedence::Additive,

            TokenKind::Star | TokenKind::Slash | TokenKind::Percent => Precedence::Multiplicative,

            TokenKind::OpenParen
            | TokenKind::Dot
            | TokenKind::OptionalChain
            | TokenKind::Question
            | TokenKind::OpenBracket => Precedence::CallMember,

            _ => Precedence::Lowest,
        }
    }
}
