//! Abstract Syntax Tree definitions for the Arca programming language.

pub mod decl;
pub use decl::*;

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Location {
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub start_loc: Location,
    pub end_loc: Location,
}

impl Span {
    pub fn new(start: usize, end: usize, start_loc: Location, end_loc: Location) -> Self {
        Self {
            start,
            end,
            start_loc,
            end_loc,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LiteralKind {
    Int(i64),
    Float(f64),
    String(String),
    Char(char),
    Bool(bool),
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TypeAnnotation {
    Named(String),
    Generic { name: String, args: Vec<TypeAnnotation> },
    Ref { inner: Box<TypeAnnotation> },
    Ptr { inner: Box<TypeAnnotation> },
    Fn { params: Vec<TypeAnnotation>, return_type: Box<TypeAnnotation> },
    Union(Vec<TypeAnnotation>),
    ErrorUnion { ok: Box<TypeAnnotation>, err: Box<TypeAnnotation> },
    Dyn(Box<TypeAnnotation>),
}

impl fmt::Display for TypeAnnotation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TypeAnnotation::Named(name) => write!(f, "{}", name),
            TypeAnnotation::Generic { name, args } => {
                let args_str: Vec<String> = args.iter().map(|a| format!("{}", a)).collect();
                write!(f, "{}<{}>", name, args_str.join(", "))
            }
            TypeAnnotation::Ref { inner } => {
                write!(f, "ref<{}>", inner)
            }
            TypeAnnotation::Ptr { inner } => {
                write!(f, "ptr<{}>", inner)
            }
            TypeAnnotation::Fn { params, return_type } => {
                let params_str: Vec<String> = params.iter().map(|p| format!("{}", p)).collect();
                write!(f, "({}) -> {}", params_str.join(", "), return_type)
            }
            TypeAnnotation::Union(variants) => {
                let strs: Vec<String> = variants.iter().map(|v| format!("{}", v)).collect();
                write!(f, "{}", strs.join(" | "))
            }
            TypeAnnotation::ErrorUnion { ok, err } => write!(f, "{} ! {}", ok, err),
            TypeAnnotation::Dyn(inner) => write!(f, "dyn {}", inner),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructFieldInit {
    pub name: String,
    pub value: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlockExpr {
    pub statements: Vec<Stmt>,
    pub final_expr: Option<Box<Expr>>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Pattern {
    Literal(LiteralKind),
    Identifier(String),
    Wildcard,
    Variant {
        enum_name: Option<String>,
        variant: String,
        inner: Vec<Pattern>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TemplateAstPart {
    Lit(String),
    Expr(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub enum JsxAttr {
    Named {
        name: String,
        value: Option<Expr>,
        span: Span,
    },
    Spread {
        expr: Expr,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum JsxChild {
    Text(String, Span),
    Expr(Expr),
    Element(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Literal {
        value: LiteralKind,
        span: Span,
    },
    Identifier {
        name: String,
        span: Span,
    },
    Binary {
        left: Box<Expr>,
        op: BinaryOp,
        right: Box<Expr>,
        span: Span,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        span: Span,
    },
    Cast {
        expr: Box<Expr>,
        to_type: TypeAnnotation,
        span: Span,
    },
    Call {
        callee: Box<Expr>,
        type_args: Vec<TypeAnnotation>,
        args: Vec<Expr>,
        arg_names: Vec<Option<String>>,
        span: Span,
    },
    MemberAccess {
        object: Box<Expr>,
        property: String,
        is_optional: bool,
        span: Span,
    },
    NullCoalesce {
        left: Box<Expr>,
        right: Box<Expr>,
        span: Span,
    },
    StructLiteral {
        name: String,
        type_args: Vec<TypeAnnotation>,
        fields: Vec<StructFieldInit>,
        span: Span,
    },
    If {
        cond: Box<Expr>,
        then_branch: BlockExpr,
        else_branch: Option<Box<Expr>>,
        span: Span,
    },
    Match {
        value: Box<Expr>,
        arms: Vec<MatchArm>,
        span: Span,
    },
    Block(BlockExpr),
    ComptimeBlock {
        body: BlockExpr,
        span: Span,
    },
    SpawnBlock {
        body: BlockExpr,
        span: Span,
    },
    /// `try { body } catch var { catch_body }`. Both catch parts are optional.
    TryBlock {
        body: BlockExpr,
        catch_var: Option<String>,
        catch_body: Option<BlockExpr>,
        span: Span,
    },
    TryPropagate {
        expr: Box<Expr>,
        span: Span,
    },
    GroupBlock {
        body: BlockExpr,
        span: Span,
    },
    Array(Vec<Expr>),
    Template {
        parts: Vec<TemplateAstPart>,
        span: Span,
    },
    Closure {
        params: Vec<ParamDef>,
        body: Box<Expr>,
        span: Span,
    },
    Loop {
        body: BlockExpr,
        span: Span,
    },
    IntrinsicCall {
        name: String,
        args: Vec<Expr>,
        span: Span,
    },
    Throw {
        value: Box<Expr>,
        span: Span,
    },
    ForLoop {
        init: Option<Box<Stmt>>,
        cond: Option<Box<Expr>>,
        update: Option<Box<Stmt>>,
        body: BlockExpr,
        span: Span,
    },
    ForIn {
        index_var: Option<String>,
        item_var: String,
        iterable: Box<Expr>,
        body: BlockExpr,
        span: Span,
    },
    Provide {
        layers: Vec<String>,
        body: BlockExpr,
        span: Span,
    },
    JsxElement {
        tag: String,
        attrs: Vec<JsxAttr>,
        children: Vec<JsxChild>,
        self_closing: bool,
        span: Span,
    },
    JsxFragment {
        children: Vec<JsxChild>,
        span: Span,
    },
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Expr::Literal { span, .. }
            | Expr::Identifier { span, .. }
            | Expr::Binary { span, .. }
            | Expr::Unary { span, .. }
            | Expr::Cast { span, .. }
            | Expr::Call { span, .. }
            | Expr::MemberAccess { span, .. }
            | Expr::NullCoalesce { span, .. }
            | Expr::StructLiteral { span, .. }
            | Expr::If { span, .. }
            | Expr::Match { span, .. }
            | Expr::ComptimeBlock { span, .. }
            | Expr::SpawnBlock { span, .. }
            | Expr::TryBlock { span, .. }
            | Expr::TryPropagate { span, .. }
            | Expr::GroupBlock { span, .. }
            | Expr::Closure { span, .. }
            | Expr::Loop { span, .. }
                | Expr::IntrinsicCall { span, .. }
                | Expr::Throw { span, .. }
                | Expr::ForLoop { span, .. }
                | Expr::ForIn { span, .. }
                | Expr::Provide { span, .. }
                | Expr::JsxElement { span, .. }
                | Expr::JsxFragment { span, .. } => *span,
            Expr::Template { span, .. } => *span,
            Expr::Array(..) => Span::default(),
            Expr::Block(b) => b.span,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    VarDecl {
        is_const: bool,
        is_mut: bool,
        name: String,
        type_ann: Option<TypeAnnotation>,
        init: Option<Expr>,
        span: Span,
    },
    Destructure {
        struct_name: String,
        fields: Vec<String>,
        init: Box<Expr>,
        span: Span,
    },
    ArrayDestructure {
        names: Vec<String>,
        init: Box<Expr>,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    Defer {
        body: Box<Expr>,
        span: Span,
    },
    Break {
        span: Span,
    },
    Continue {
        span: Span,
    },
    Expr {
        expr: Expr,
        has_semicolon: bool,
        span: Span,
    },
    Assign {
        target: String,
        value: Box<Expr>,
        span: Span,
    },
}
