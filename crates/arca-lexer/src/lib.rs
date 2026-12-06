//! Lexer library for the Arca programming language.

pub mod lexer;
mod scan;
pub mod token;

pub use lexer::Lexer;
pub use token::{TemplatePart, Token, TokenKind};
