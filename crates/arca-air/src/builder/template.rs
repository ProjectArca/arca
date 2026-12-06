//! Template string (`...${expr}...`) lowering to AIR string concatenation.

use super::{AirBuilder, LoweringCtx};
use crate::nodes::*;
use arca_ast::BinaryOp;
use arca_hir::{HirExpr, HirTemplatePart};
use arca_typechecker::{PrimitiveType, Type};
use std::collections::HashMap;

impl AirBuilder {
    pub(crate) fn lower_template(
        &mut self,
        parts: &[HirTemplatePart],
        ctx: &mut LoweringCtx,
        var_map: &mut HashMap<String, RegisterId>,
    ) -> AirValue {
        let mut segments = Vec::new();
        for part in parts {
            match part {
                HirTemplatePart::Lit(s) if !s.is_empty() => {
                    segments.push(AirValue::ConstString(s.clone()));
                }
                HirTemplatePart::Lit(_) => {}
                HirTemplatePart::Expr(expr) => {
                    let val = self.lower_expr(expr, ctx, var_map);
                    segments.push(self.coerce_to_string(val, expr, ctx));
                }
            }
        }
        if segments.is_empty() {
            return AirValue::ConstString(String::new());
        }
        let mut iter = segments.into_iter();
        let mut acc = iter.next().unwrap();
        for next in iter {
            let target = self.fresh_reg();
            ctx.current.push(AirInstruction::Binary {
                target,
                op: BinaryOp::Add,
                left: acc,
                right: next,
            });
            ctx.reg_types.insert(target, Type::Primitive(PrimitiveType::String));
            acc = AirValue::Register(target);
        }
        acc
    }

    fn coerce_to_string(&mut self, val: AirValue, expr: &HirExpr, ctx: &mut LoweringCtx) -> AirValue {
        let helper = match &val {
            AirValue::ConstString(_) => return val,
            AirValue::ConstBool(_) => "__arca_bool_to_str",
            AirValue::ConstFloat(_) => "__arca_f64_to_str",
            AirValue::ConstInt(_) => "__arca_int_to_str",
            AirValue::FnRef(_) => "__arca_int_to_str",
            AirValue::Register(r) => match ctx.reg_types.get(r) {
                Some(Type::Primitive(PrimitiveType::String)) => return val,
                Some(Type::Primitive(PrimitiveType::Bool)) => "__arca_bool_to_str",
                Some(Type::Primitive(PrimitiveType::F32 | PrimitiveType::F64)) => "__arca_f64_to_str",
                _ if matches!(expr, HirExpr::Literal(arca_ast::LiteralKind::Bool(_))) => "__arca_bool_to_str",
                _ => "__arca_int_to_str",
            },
        };
        let target = self.fresh_reg();
        ctx.current.push(AirInstruction::Call {
            target: Some(target),
            fn_name: helper.to_string(),
            args: vec![val],
        });
        ctx.reg_types.insert(target, Type::Primitive(PrimitiveType::String));
        AirValue::Register(target)
    }
}
