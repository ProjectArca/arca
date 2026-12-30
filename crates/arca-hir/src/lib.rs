//! High-level Intermediate Representation (HIR) and Lowering Engine for Arca.

mod call_args;
mod jsx_lower;
mod jsx_resolve;
mod lower;
pub mod mono;
mod rename;
pub mod tw_compile;

pub use call_args::resolve_call_args;
pub use lower::Lowerer;
pub use mono::monomorphize_program;
pub use tw_compile::{compile_tw_classes, validate_tw_classes, CompiledTw};

use arca_ast::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HirTemplatePart {
    Lit(String),
    Expr(HirExpr),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HirExpr {
    Literal(LiteralKind),
    VarRef(String),
    Binary {
        left: Box<HirExpr>,
        op: BinaryOp,
        right: Box<HirExpr>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<HirExpr>,
    },
    Cast {
        expr: Box<HirExpr>,
        to_type: TypeAnnotation,
    },
    Call {
        callee: Box<HirExpr>,
        #[serde(default)]
        type_args: Vec<TypeAnnotation>,
        args: Vec<HirExpr>,
        #[serde(default)]
        arg_names: Vec<Option<String>>,
    },
    Member {
        object: Box<HirExpr>,
        property: String,
        is_optional: bool,
    },
    StructInit {
        struct_name: String,
        #[serde(default)]
        type_args: Vec<TypeAnnotation>,
        fields: Vec<(String, HirExpr)>,
    },
    Array(Vec<HirExpr>),
    Template(Vec<HirTemplatePart>),
    If {
        cond: Box<HirExpr>,
        then_branch: HirBlock,
        else_branch: Option<Box<HirExpr>>,
    },
    Match {
        value: Box<HirExpr>,
        arms: Vec<HirMatchArm>,
    },
    Block(HirBlock),
    Borrow(Box<HirExpr>),
    Move(Box<HirExpr>),
    Comptime(HirBlock),
    Provide {
        layers: Vec<String>,
        body: HirBlock,
    },
    Spawn(HirBlock),
    TryBlock {
        body: HirBlock,
        catch_var: Option<String>,
        catch_body: Option<HirBlock>,
    },
    TryPropagate(Box<HirExpr>),
    GroupBlock(HirBlock),
    Closure {
        params: Vec<ParamDef>,
        body: Box<HirExpr>,
    },
    Loop(HirBlock),
    ForLoop {
        init: Option<Box<HirStmt>>,
        cond: Option<Box<HirExpr>>,
        update: Option<Box<HirStmt>>,
        body: HirBlock,
    },
    ForIn {
        index_var: Option<String>,
        item_var: String,
        iterable: Box<HirExpr>,
        body: HirBlock,
    },
    Throw(Box<HirExpr>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirBlock {
    pub statements: Vec<HirStmt>,
    pub final_expr: Option<Box<HirExpr>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirMatchArm {
    pub pattern: Pattern,
    pub guard: Option<HirExpr>,
    pub body: HirExpr,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HirStmt {
    VarDecl {
        is_const: bool,
        #[serde(default)]
        is_mut: bool,
        name: String,
        type_ann: Option<TypeAnnotation>,
        init: Option<HirExpr>,
    },
    Destructure {
        struct_name: String,
        fields: Vec<String>,
        init: Box<HirExpr>,
    },
    ArrayDestructure {
        names: Vec<String>,
        init: Box<HirExpr>,
    },
    Return(Option<HirExpr>),
    Defer(HirExpr),
    Break,
    Continue,
    Expr(HirExpr),
    Assign {
        target: String,
        value: Box<HirExpr>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirFn {
    pub name: String,
    #[serde(default)]
    pub is_exported: bool,
    #[serde(default)]
    pub type_params: Vec<String>,
    pub params: Vec<ParamDef>,
    #[serde(default)]
    pub param_defaults: Vec<(String, HirExpr)>,
    pub return_type: Option<TypeAnnotation>,
    pub throws_type: Option<TypeAnnotation>,
    #[serde(default)]
    pub needs: Vec<String>,
    pub body: HirBlock,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirStruct {
    pub name: String,
    #[serde(default)]
    pub type_params: Vec<String>,
    pub fields: Vec<FieldDef>,
    pub methods: HashMap<String, HirFn>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirExternFn {
    pub name: String,
    pub params: Vec<ParamDef>,
    pub return_type: Option<TypeAnnotation>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirConst {
    pub name: String,
    #[serde(default)]
    pub is_exported: bool,
    pub type_ann: Option<TypeAnnotation>,
    pub value: HirExpr,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HirProgram {
    pub structs: HashMap<String, HirStruct>,
    pub enums: HashMap<String, HashMap<String, i64>>,
    /// Payload type per payload-carrying variant: enum -> variant -> payload annotation.
    /// Variants absent here carry no payload and are represented by their tag alone.
    #[serde(default)]
    pub enum_payloads: HashMap<String, HashMap<String, TypeAnnotation>>,
    pub functions: HashMap<String, HirFn>,
    #[serde(default)]
    pub consts: HashMap<String, HirConst>,
    pub externs: Vec<HirExternFn>,
}
