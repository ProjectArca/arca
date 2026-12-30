//! Instruction execution and binary arithmetic for the AIR reference evaluator.

use crate::{AirEvaluator, EvalError, Value};
use arca_air::{AirInstruction, RegisterId};
use arca_ast::BinaryOp;
use std::collections::HashMap;

impl<'a> AirEvaluator<'a> {
    pub(crate) fn exec_instruction(
        &mut self,
        instr: &AirInstruction,
        regs: &mut HashMap<RegisterId, Value>,
        depth: usize,
    ) -> Result<(), EvalError> {
        match instr {
            AirInstruction::Alloca { target, ty } => {
                let slot = self.memory.len();
                self.memory.push(Value::default_for_type(ty));
                regs.insert(*target, Value::Ptr(slot));
            }
            AirInstruction::Load { target, ptr, .. } => {
                let val = match regs.get(ptr) {
                    Some(Value::Ptr(slot)) => self
                        .memory
                        .get(*slot)
                        .cloned()
                        .ok_or_else(|| EvalError(format!("dangling ptr slot {}", slot)))?,
                    Some(other) => other.clone(),
                    None => return Err(EvalError(format!("load from uninitialized {:?}", ptr))),
                };
                regs.insert(*target, val);
            }
            AirInstruction::Store { ptr, val } => {
                let resolved = self.resolve_val(val, regs)?;
                match regs.get(ptr).cloned() {
                    Some(Value::Ptr(slot)) => {
                        if slot >= self.memory.len() {
                            return Err(EvalError(format!("out of bounds ptr slot {}", slot)));
                        }
                        self.memory[slot] = resolved;
                    }
                    _ => {
                        regs.insert(*ptr, resolved);
                    }
                }
            }
            AirInstruction::Binary { target, op, left, right } => {
                let l = self.resolve_val(left, regs)?;
                let r = self.resolve_val(right, regs)?;
                let out = eval_binary(*op, l, r)?;
                regs.insert(*target, out);
            }
            AirInstruction::Call { target, fn_name, args } => {
                let mut eval_args = Vec::with_capacity(args.len());
                for a in args {
                    eval_args.push(self.resolve_val(a, regs)?);
                }
                let result = self.exec_call(fn_name, &eval_args, depth)?;
                if let Some(t) = target {
                    regs.insert(*t, result);
                }
            }
            AirInstruction::IndirectCall { target, callee, args, .. } => {
                let callee_val = self.resolve_val(callee, regs)?;
                let mut eval_args = Vec::with_capacity(args.len() + 1);
                let fn_name = match callee_val {
                    Value::Closure { fn_name, env } => {
                        eval_args.push(Value::Closure { fn_name: fn_name.clone(), env });
                        fn_name
                    }
                    Value::Fn(name) => name,
                    other => return Err(EvalError(format!("indirect call on non-function {:?}", other))),
                };
                for a in args {
                    eval_args.push(self.resolve_val(a, regs)?);
                }
                let result = self.exec_call(&fn_name, &eval_args, depth)?;
                if let Some(t) = target {
                    regs.insert(*t, result);
                }
            }
            AirInstruction::MakeClosure { target, fn_name, captures, .. } => {
                let mut env = Vec::with_capacity(captures.len());
                for (_, _, cval) in captures {
                    env.push(self.resolve_val(cval, regs)?);
                }
                regs.insert(*target, Value::Closure { fn_name: fn_name.clone(), env });
            }
            AirInstruction::ClosureEnvUnpack { env_reg, fields } => {
                let env_vals = match regs.get(env_reg) {
                    Some(Value::Closure { env, .. }) => env.clone(),
                    _ => Vec::new(),
                };
                for (i, (r, _, _)) in fields.iter().enumerate() {
                    let v = env_vals.get(i).cloned().unwrap_or(Value::Void);
                    regs.insert(*r, v);
                }
            }
            AirInstruction::StructInit { target, struct_name, fields } => {
                let mut map = HashMap::new();
                for (fname, fval) in fields {
                    map.insert(fname.clone(), self.resolve_val(fval, regs)?);
                }
                regs.insert(*target, Value::Struct(struct_name.clone(), map));
            }
            AirInstruction::FieldStore { object, field, val } => {
                let v = self.resolve_val(val, regs)?;
                match regs.get(object).cloned() {
                    Some(Value::Ptr(slot)) => {
                        if let Some(Value::Struct(_, fields)) = self.memory.get_mut(slot) {
                            fields.insert(field.clone(), v);
                        }
                    }
                    Some(Value::Struct(sname, mut fields)) => {
                        fields.insert(field.clone(), v);
                        regs.insert(*object, Value::Struct(sname, fields));
                    }
                    _ => {}
                }
            }
            AirInstruction::FieldLoad { target, object, field } => {
                let obj_val = match regs.get(object) {
                    Some(Value::Ptr(slot)) => self
                        .memory
                        .get(*slot)
                        .cloned()
                        .ok_or_else(|| EvalError(format!("dangling ptr slot {}", slot)))?,
                    Some(other) => other.clone(),
                    None => return Err(EvalError(format!("field load on uninitialized {:?}", object))),
                };
                match obj_val {
                    Value::Struct(_, fields) => {
                        let fval = fields.get(field).cloned().unwrap_or(Value::Int(0));
                        regs.insert(*target, fval);
                    }
                    other => return Err(EvalError(format!("field '{}' access on non-struct {:?}", field, other))),
                }
            }
            AirInstruction::Ref { target, source } => {
                let val = regs
                    .get(source)
                    .cloned()
                    .ok_or_else(|| EvalError(format!("ref of uninitialized {:?}", source)))?;
                match val {
                    Value::Ptr(slot) => { regs.insert(*target, Value::Ptr(slot)); }
                    other => {
                        let slot = self.memory.len();
                        self.memory.push(other);
                        regs.insert(*target, Value::Ptr(slot));
                    }
                }
            }
            AirInstruction::Deref { target, ptr } => {
                let val = match regs.get(ptr) {
                    Some(Value::Ptr(slot)) => self
                        .memory
                        .get(*slot)
                        .cloned()
                        .ok_or_else(|| EvalError(format!("dangling ptr slot {}", slot)))?,
                    Some(other) => other.clone(),
                    None => return Err(EvalError(format!("deref of uninitialized {:?}", ptr))),
                };
                regs.insert(*target, val);
            }
            AirInstruction::Cast { target, val, to_ty } => {
                let v = self.resolve_val(val, regs)?;
                let cast_v = match (v, to_ty) {
                    (Value::Int(i), arca_typechecker::Type::Primitive(arca_typechecker::PrimitiveType::F64 | arca_typechecker::PrimitiveType::F32)) => Value::Float(i as f64),
                    (Value::Float(f), arca_typechecker::Type::Primitive(arca_typechecker::PrimitiveType::I8 | arca_typechecker::PrimitiveType::I16 | arca_typechecker::PrimitiveType::I32 | arca_typechecker::PrimitiveType::I64 | arca_typechecker::PrimitiveType::U8 | arca_typechecker::PrimitiveType::U16 | arca_typechecker::PrimitiveType::U32 | arca_typechecker::PrimitiveType::U64)) => Value::Int(f as i64),
                    (Value::Bool(b), arca_typechecker::Type::Primitive(arca_typechecker::PrimitiveType::I8 | arca_typechecker::PrimitiveType::I16 | arca_typechecker::PrimitiveType::I32 | arca_typechecker::PrimitiveType::I64)) => Value::Int(if b { 1 } else { 0 }),
                    (Value::Int(i), arca_typechecker::Type::Primitive(arca_typechecker::PrimitiveType::Bool)) => Value::Bool(i != 0),
                    (other, _) => other,
                };
                regs.insert(*target, cast_v);
            }
        }
        Ok(())
    }
}

pub(crate) fn eval_binary(op: BinaryOp, left: Value, right: Value) -> Result<Value, EvalError> {
    if let (Value::Str(ls), Value::Str(rs)) = (&left, &right) {
        return match op {
            BinaryOp::Add => Ok(Value::Str(format!("{}{}", ls, rs))),
            BinaryOp::Equal => Ok(Value::Bool(ls == rs)),
            BinaryOp::NotEqual => Ok(Value::Bool(ls != rs)),
            _ => Err(EvalError(format!("unsupported string binary op {:?}", op))),
        };
    }

    if let (Value::Float(lf), Value::Float(rf)) = (&left, &right) {
        return match op {
            BinaryOp::Add => Ok(Value::Float(lf + rf)),
            BinaryOp::Sub => Ok(Value::Float(lf - rf)),
            BinaryOp::Mul => Ok(Value::Float(lf * rf)),
            BinaryOp::Div => Ok(Value::Float(lf / rf)),
            BinaryOp::Rem => Ok(Value::Float(lf % rf)),
            BinaryOp::Equal => Ok(Value::Bool(lf == rf)),
            BinaryOp::NotEqual => Ok(Value::Bool(lf != rf)),
            BinaryOp::Less => Ok(Value::Bool(lf < rf)),
            BinaryOp::LessEqual => Ok(Value::Bool(lf <= rf)),
            BinaryOp::Greater => Ok(Value::Bool(lf > rf)),
            BinaryOp::GreaterEqual => Ok(Value::Bool(lf >= rf)),
            _ => Err(EvalError(format!("unsupported float binary op {:?}", op))),
        };
    }

    let l = left.as_int()?;
    let r = right.as_int()?;
    Ok(match op {
        BinaryOp::Add => Value::Int(l.wrapping_add(r)),
        BinaryOp::Sub => Value::Int(l.wrapping_sub(r)),
        BinaryOp::Mul => Value::Int(l.wrapping_mul(r)),
        BinaryOp::Div => {
            if r == 0 { return Err(EvalError("division by zero".to_string())); }
            Value::Int(l.wrapping_div(r))
        }
        BinaryOp::Rem => {
            if r == 0 { return Err(EvalError("modulo by zero".to_string())); }
            Value::Int(l.wrapping_rem(r))
        }
        BinaryOp::BitAnd => Value::Int(l & r),
        BinaryOp::BitOr => Value::Int(l | r),
        BinaryOp::BitXor => Value::Int(l ^ r),
        BinaryOp::Shl => Value::Int(l.wrapping_shl(r as u32)),
        BinaryOp::Shr => Value::Int(l.wrapping_shr(r as u32)),
        BinaryOp::Equal => Value::Bool(l == r),
        BinaryOp::NotEqual => Value::Bool(l != r),
        BinaryOp::Less => Value::Bool(l < r),
        BinaryOp::LessEqual => Value::Bool(l <= r),
        BinaryOp::Greater => Value::Bool(l > r),
        BinaryOp::GreaterEqual => Value::Bool(l >= r),
        BinaryOp::And => Value::Bool((l != 0) && (r != 0)),
        BinaryOp::Or => Value::Bool((l != 0) || (r != 0)),
    })
}
