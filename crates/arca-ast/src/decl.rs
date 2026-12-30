//! Top-level declaration AST nodes for Arca.

use crate::{BlockExpr, Span, TypeAnnotation};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldDef {
    pub name: String,
    pub type_ann: TypeAnnotation,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParamDef {
    pub name: String,
    pub type_ann: TypeAnnotation,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FnDecl {
    pub name: String,
    pub type_params: Vec<String>,
    pub params: Vec<ParamDef>,
    pub param_defaults: Vec<(String, crate::Expr)>,
    pub return_type: Option<TypeAnnotation>,
    pub throws_type: Option<TypeAnnotation>,
    pub needs: Vec<String>,
    pub body: BlockExpr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariantDef {
    pub name: String,
    pub payload: Vec<TypeAnnotation>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CapabilityMethodDef {
    pub name: String,
    pub params: Vec<ParamDef>,
    pub return_type: Option<TypeAnnotation>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decl {
    Struct {
        name: String,
        type_params: Vec<String>,
        derives: Vec<String>,
        fields: Vec<FieldDef>,
        methods: Vec<FnDecl>,
        span: Span,
    },
    Extend {
        target_name: String,
        type_params: Vec<String>,
        methods: Vec<FnDecl>,
        span: Span,
    },
    Enum {
        name: String,
        variants: Vec<EnumVariantDef>,
        span: Span,
    },
    Capability {
        name: String,
        methods: Vec<CapabilityMethodDef>,
        span: Span,
    },
    Fn(FnDecl),
    Const {
        name: String,
        type_ann: Option<TypeAnnotation>,
        value: crate::Expr,
        span: Span,
    },
    Extern {
        name: String,
        params: Vec<ParamDef>,
        return_type: Option<TypeAnnotation>,
        body: String,
        span: Span,
    },
    Import {
        namespace: Option<String>,
        items: Vec<String>,
        source: String,
        span: Span,
    },
    Export {
        decl: Box<Decl>,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub declarations: Vec<Decl>,
}
