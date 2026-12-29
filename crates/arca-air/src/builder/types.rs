//! HIR type annotation conversion helpers for AIR lowering.

use arca_ast::TypeAnnotation;
use arca_typechecker::{FnType, PrimitiveType, Type};
use std::collections::HashMap;

pub fn annotation_to_type(ann: &TypeAnnotation) -> Type {
    hir_type_to_air_type(ann)
}

pub(crate) fn hir_type_to_air_type(ann: &TypeAnnotation) -> Type {
    match ann {
        TypeAnnotation::Named(name) => match name.as_str() {
            "i8" => Type::Primitive(PrimitiveType::I8),
            "i16" => Type::Primitive(PrimitiveType::I16),
            "i32" => Type::Primitive(PrimitiveType::I32),
            "i64" | "int" => Type::Primitive(PrimitiveType::I64),
            "u8" => Type::Primitive(PrimitiveType::U8),
            "u16" => Type::Primitive(PrimitiveType::U16),
            "u32" => Type::Primitive(PrimitiveType::U32),
            "u64" => Type::Primitive(PrimitiveType::U64),
            "f32" => Type::Primitive(PrimitiveType::F32),
            "f64" | "number" => Type::Primitive(PrimitiveType::F64),
            "bool" | "boolean" => Type::Primitive(PrimitiveType::Bool),
            "string" => Type::Primitive(PrimitiveType::String),
            "void" | "null" => Type::Primitive(PrimitiveType::Void),
            custom => Type::Struct {
                name: custom.to_string(),
                fields: HashMap::new(),
                methods: HashMap::new(),
            },
        },
        TypeAnnotation::Ref { inner } | TypeAnnotation::Ptr { inner } | TypeAnnotation::Dyn(inner) => {
            Type::Reference {
                inner: Box::new(hir_type_to_air_type(inner)),
                is_mut: false,
            }
        }
        TypeAnnotation::Fn { params, return_type } => Type::Fn(FnType {
            params: params.iter().map(hir_type_to_air_type).collect(),
            return_type: Box::new(hir_type_to_air_type(return_type)),
        }),
        TypeAnnotation::ErrorUnion { ok, err } => {
            Type::ErrorUnion(vec![hir_type_to_air_type(ok), hir_type_to_air_type(err)])
        }
        _ => Type::Primitive(PrimitiveType::I64),
    }
}

/// Which slot of the tagged-enum struct `{ tag, i, f, s }` holds this payload type.
pub(crate) fn enum_payload_slot(ann: &TypeAnnotation) -> &'static str {
    match ann {
        TypeAnnotation::Named(name) => match name.as_str() {
            "f32" | "f64" | "number" => "f",
            "string" => "s",
            _ => "i",
        },
        _ => "i",
    }
}

pub(crate) fn infer_binary_air_type(
    op: arca_ast::BinaryOp,
    left: &crate::nodes::AirValue,
    right: &crate::nodes::AirValue,
    ctx: &super::LoweringCtx,
) -> Option<Type> {
    use crate::nodes::AirValue;
    use arca_ast::BinaryOp;
    match op {
        BinaryOp::Equal | BinaryOp::NotEqual | BinaryOp::Less | BinaryOp::LessEqual
        | BinaryOp::Greater | BinaryOp::GreaterEqual | BinaryOp::And | BinaryOp::Or => {
            Some(Type::Primitive(PrimitiveType::Bool))
        }
        BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor | BinaryOp::Shl | BinaryOp::Shr => {
            Some(Type::Primitive(PrimitiveType::I64))
        }
        BinaryOp::Add => {
            let is_str = |v: &AirValue| {
                matches!(v, AirValue::ConstString(_))
                    || matches!(v, AirValue::Register(r) if matches!(ctx.reg_types.get(r), Some(Type::Primitive(PrimitiveType::String))))
            };
            let is_flt = |v: &AirValue| {
                matches!(v, AirValue::ConstFloat(_))
                    || matches!(v, AirValue::Register(r) if matches!(ctx.reg_types.get(r), Some(Type::Primitive(PrimitiveType::F32 | PrimitiveType::F64))))
            };
            if is_str(left) || is_str(right) {
                Some(Type::Primitive(PrimitiveType::String))
            } else if is_flt(left) || is_flt(right) {
                Some(Type::Primitive(PrimitiveType::F64))
            } else {
                None
            }
        }
        BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
            let is_flt = |v: &AirValue| {
                matches!(v, AirValue::ConstFloat(_))
                    || matches!(v, AirValue::Register(r) if matches!(ctx.reg_types.get(r), Some(Type::Primitive(PrimitiveType::F32 | PrimitiveType::F64))))
            };
            let is_i32 = |v: &AirValue| {
                matches!(v, AirValue::Register(r) if matches!(ctx.reg_types.get(r), Some(Type::Primitive(PrimitiveType::I32))))
            };
            let is_i64 = |v: &AirValue| {
                matches!(v, AirValue::Register(r) if matches!(ctx.reg_types.get(r), Some(Type::Primitive(PrimitiveType::I64))))
            };
            if is_flt(left) || is_flt(right) {
                Some(Type::Primitive(PrimitiveType::F64))
            } else if (is_i32(left) || is_i32(right)) && !is_i64(left) && !is_i64(right) {
                Some(Type::Primitive(PrimitiveType::I32))
            } else if is_i64(left) || is_i64(right) {
                Some(Type::Primitive(PrimitiveType::I64))
            } else {
                None
            }
        }
    }
}
