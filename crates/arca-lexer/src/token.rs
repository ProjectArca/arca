//! Token definitions for the Arca lexer.

use arca_ast::Span;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum TemplatePart {
    Lit(String),
    ExprSrc(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Keywords
    Let,
    Const,
    Fn,
    Function,
    Struct,
    Class,
    Enum,
    Impl,
    Extend,
    Capability,
    Import,
    Export,
    Borrow,
    Move,
    Unsafe,
    Comptime,
    Spawn,
    Defer,
    Match,
    Switch,
    Case,
    DefaultKw,
    If,
    Else,
    Return,
    For,
    While,
    Loop,
    Mut,
    Readonly,
    Type,
    Interface,
    Implements,
    Dyn,
    Async,
    Await,
    Actor,
    ErrorKw,
    Extern,
    True,
    False,
    NoneKw,
    Null,
    This,
    Break,
    Continue,
    ThrowKw,
    Try,
    Catch,
    Group,
    Test,
    Bench,

    // Identifiers & Literals
    Identifier(String),
    IntLiteral(i64),
    FloatLiteral(f64),
    StringLiteral(String),
    TemplateString(Vec<TemplatePart>),
    CharLiteral(char),

    // Operators & Punctuation
    Plus,          // +
    PlusPlus,      // ++
    PlusAssign,    // +=
    Minus,         // -
    MinusMinus,    // --
    MinusAssign,   // -=
    Star,          // *
    StarAssign,    // *=
    Slash,         // /
    SlashAssign,   // /=
    Percent,       // %
    Assign,        // =
    Equal,         // ==
    StrictEqual,   // ===
    NotEqual,      // !=
    StrictNotEqual,// !==
    Less,          // <
    LessEqual,     // <=
    Greater,       // >
    GreaterEqual,  // >=
    Shl,           // <<
    Shr,           // >>
    And,           // &&
    Or,            // ||
    Ampersand,     // &
    Pipe,          // |
    Caret,         // ^
    Not,           // !
    Question,      // ?
    OptionalChain, // ?.
    NullCoalesce,  // ??
    Arrow,         // ->
    FatArrow,      // =>
    ColonColon,    // ::
    Colon,         // :
    Semicolon,     // ;
    Comma,         // ,
    Dot,           // .
    At,            // @

    // Delimiters
    OpenParen,     // (
    CloseParen,    // )
    OpenBrace,     // {
    CloseBrace,    // }
    OpenBracket,   // [
    CloseBracket,  // ]

    // Special
    Eof,
    Error(String),
}

impl fmt::Display for TokenKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenKind::Let => write!(f, "let"),
            TokenKind::Const => write!(f, "const"),
            TokenKind::Fn => write!(f, "fn"),
            TokenKind::Function => write!(f, "function"),
            TokenKind::Struct => write!(f, "struct"),
            TokenKind::Class => write!(f, "class"),
            TokenKind::Enum => write!(f, "enum"),
            TokenKind::Impl => write!(f, "impl"),
            TokenKind::Extend => write!(f, "extend"),
            TokenKind::Capability => write!(f, "capability"),
            TokenKind::Import => write!(f, "import"),
            TokenKind::Export => write!(f, "export"),
            TokenKind::Borrow => write!(f, "borrow"),
            TokenKind::Move => write!(f, "move"),
            TokenKind::Unsafe => write!(f, "unsafe"),
            TokenKind::Comptime => write!(f, "comptime"),
            TokenKind::Spawn => write!(f, "spawn"),
            TokenKind::Defer => write!(f, "defer"),
            TokenKind::Match => write!(f, "match"),
            TokenKind::Switch => write!(f, "switch"),
            TokenKind::Case => write!(f, "case"),
            TokenKind::DefaultKw => write!(f, "default"),
            TokenKind::If => write!(f, "if"),
            TokenKind::Else => write!(f, "else"),
            TokenKind::Return => write!(f, "return"),
            TokenKind::For => write!(f, "for"),
            TokenKind::While => write!(f, "while"),
            TokenKind::Loop => write!(f, "loop"),
            TokenKind::Mut => write!(f, "mut"),
            TokenKind::Readonly => write!(f, "readonly"),
            TokenKind::Type => write!(f, "type"),
            TokenKind::Interface => write!(f, "interface"),
            TokenKind::Implements => write!(f, "implements"),
            TokenKind::Dyn => write!(f, "dyn"),
            TokenKind::Async => write!(f, "async"),
            TokenKind::Await => write!(f, "await"),
            TokenKind::Actor => write!(f, "actor"),
            TokenKind::ErrorKw => write!(f, "error"),
            TokenKind::Extern => write!(f, "extern"),
            TokenKind::True => write!(f, "true"),
            TokenKind::False => write!(f, "false"),
            TokenKind::NoneKw => write!(f, "none"),
            TokenKind::Null => write!(f, "null"),
            TokenKind::This => write!(f, "this"),
            TokenKind::Break => write!(f, "break"),
            TokenKind::Continue => write!(f, "continue"),
            TokenKind::ThrowKw => write!(f, "throw"),
            TokenKind::Try => write!(f, "try"),
            TokenKind::Catch => write!(f, "catch"),
            TokenKind::Group => write!(f, "group"),
            TokenKind::Test => write!(f, "test"),
            TokenKind::Bench => write!(f, "bench"),
            TokenKind::Identifier(id) => write!(f, "Identifier({})", id),
            TokenKind::IntLiteral(n) => write!(f, "IntLiteral({})", n),
            TokenKind::FloatLiteral(fl) => write!(f, "FloatLiteral({})", fl),
            TokenKind::StringLiteral(s) => write!(f, "StringLiteral(\"{}\")", s),
            TokenKind::TemplateString(parts) => {
                write!(f, "`")?;
                for p in parts {
                    match p {
                        TemplatePart::Lit(s) => write!(f, "{}", s)?,
                        TemplatePart::ExprSrc(e) => write!(f, "${{{}}}", e)?,
                    }
                }
                write!(f, "`")
            }
            TokenKind::CharLiteral(c) => write!(f, "CharLiteral('{}')", c),
            TokenKind::Plus => write!(f, "+"),
            TokenKind::PlusPlus => write!(f, "++"),
            TokenKind::PlusAssign => write!(f, "+="),
            TokenKind::Minus => write!(f, "-"),
            TokenKind::MinusMinus => write!(f, "--"),
            TokenKind::MinusAssign => write!(f, "-="),
            TokenKind::Star => write!(f, "*"),
            TokenKind::StarAssign => write!(f, "*="),
            TokenKind::Slash => write!(f, "/"),
            TokenKind::SlashAssign => write!(f, "/="),
            TokenKind::Percent => write!(f, "%"),
            TokenKind::Assign => write!(f, "="),
            TokenKind::Equal => write!(f, "=="),
            TokenKind::StrictEqual => write!(f, "==="),
            TokenKind::NotEqual => write!(f, "!="),
            TokenKind::StrictNotEqual => write!(f, "!=="),
            TokenKind::Less => write!(f, "<"),
            TokenKind::LessEqual => write!(f, "<="),
            TokenKind::Greater => write!(f, ">"),
            TokenKind::GreaterEqual => write!(f, ">="),
            TokenKind::Shl => write!(f, "<<"),
            TokenKind::Shr => write!(f, ">>"),
            TokenKind::And => write!(f, "&&"),
            TokenKind::Or => write!(f, "||"),
            TokenKind::Ampersand => write!(f, "&"),
            TokenKind::Pipe => write!(f, "|"),
            TokenKind::Caret => write!(f, "^"),
            TokenKind::Not => write!(f, "!"),
            TokenKind::Question => write!(f, "?"),
            TokenKind::OptionalChain => write!(f, "?."),
            TokenKind::NullCoalesce => write!(f, "??"),
            TokenKind::Arrow => write!(f, "->"),
            TokenKind::FatArrow => write!(f, "=>"),
            TokenKind::ColonColon => write!(f, "::"),
            TokenKind::Colon => write!(f, ":"),
            TokenKind::Semicolon => write!(f, ";"),
            TokenKind::Comma => write!(f, ","),
            TokenKind::Dot => write!(f, "."),
            TokenKind::OpenParen => write!(f, "("),
            TokenKind::CloseParen => write!(f, ")"),
            TokenKind::OpenBrace => write!(f, "{{"),
            TokenKind::CloseBrace => write!(f, "}}"),
            TokenKind::OpenBracket => write!(f, "["),
            TokenKind::CloseBracket => write!(f, "]"),
            TokenKind::At => write!(f, "@"),
            TokenKind::Eof => write!(f, "EOF"),
            TokenKind::Error(e) => write!(f, "Error({})", e),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

impl Token {
    pub fn new(kind: TokenKind, span: Span) -> Self {
        Self { kind, span }
    }
}
