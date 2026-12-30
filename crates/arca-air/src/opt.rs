//! Optimization passes for Arca AIR (Inlining, DCE, Constant Folding, Escape Analysis, Monomorphization, Loop Unrolling).

use crate::nodes::*;
use arca_typechecker::Type;
use std::collections::{HashMap, HashSet};

pub struct AirOptimizer;

impl AirOptimizer {
    pub fn optimize_module(module: &mut AirModule) {
        Self::mem2reg(module);
        Self::constant_folding(module);
        Self::dead_code_elimination(module);
        Self::inlining(module);
        Self::escape_analysis(module);
        Self::monomorphization(module);
        Self::loop_unrolling(module);
    }

    /// Intra-block store-to-load forwarding & copy propagation on non-escaping slots.
    pub fn mem2reg(module: &mut AirModule) {
        for func in module.functions.values_mut() {
            let uses_setjmp = func.blocks.iter().any(|b| {
                b.instructions
                    .iter()
                    .any(|i| matches!(i, AirInstruction::Call { fn_name, .. } if fn_name == "__arca_setjmp"))
            });
            if uses_setjmp {
                continue;
            }
            let mut escaped: HashSet<RegisterId> = HashSet::new();
            for block in &func.blocks {
                for instr in &block.instructions {
                    match instr {
                        AirInstruction::Ref { source, .. } => { escaped.insert(*source); }
                        AirInstruction::Deref { ptr, .. } => { escaped.insert(*ptr); }
                        AirInstruction::FieldStore { object, .. } => { escaped.insert(*object); }
                        _ => {}
                    }
                }
            }
            let mut copies: HashMap<RegisterId, AirValue> = HashMap::new();
            for block in &mut func.blocks {
                let mut latest: HashMap<RegisterId, AirValue> = HashMap::new();
                let mut new_instrs = Vec::with_capacity(block.instructions.len());
                for mut instr in std::mem::take(&mut block.instructions) {
                    Self::rewrite_instr_vals(&mut instr, &copies);
                    match &instr {
                        AirInstruction::Store { ptr, val } if !escaped.contains(ptr) => {
                            latest.insert(*ptr, val.clone());
                            new_instrs.push(instr);
                        }
                        AirInstruction::Load { target, ptr, .. } if !escaped.contains(ptr) => {
                            if let Some(val) = latest.get(ptr) {
                                copies.insert(*target, val.clone());
                            } else {
                                latest.insert(*ptr, AirValue::Register(*target));
                                new_instrs.push(instr);
                            }
                        }
                        _ => new_instrs.push(instr),
                    }
                }
                block.instructions = new_instrs;
                Self::rewrite_term_vals(&mut block.terminator, &copies);
            }
        }
    }

    fn resolve_copy(val: &AirValue, copies: &HashMap<RegisterId, AirValue>) -> AirValue {
        let mut cur = val.clone();
        for _ in 0..8 {
            match &cur {
                AirValue::Register(r) => match copies.get(r) {
                    Some(next) => cur = next.clone(),
                    None => break,
                },
                _ => break,
            }
        }
        cur
    }

    fn rewrite_instr_vals(instr: &mut AirInstruction, copies: &HashMap<RegisterId, AirValue>) {
        match instr {
            AirInstruction::Store { val, .. } => *val = Self::resolve_copy(val, copies),
            AirInstruction::Binary { left, right, .. } => {
                *left = Self::resolve_copy(left, copies);
                *right = Self::resolve_copy(right, copies);
            }
            AirInstruction::Call { args, .. } => {
                for a in args { *a = Self::resolve_copy(a, copies); }
            }
            AirInstruction::IndirectCall { callee, args, .. } => {
                *callee = Self::resolve_copy(callee, copies);
                for a in args { *a = Self::resolve_copy(a, copies); }
            }
            AirInstruction::MakeClosure { captures, .. } => {
                for (_, _, v) in captures {
                    *v = Self::resolve_copy(v, copies);
                }
            }
            AirInstruction::StructInit { fields, .. } => {
                for (_, v) in fields {
                    *v = Self::resolve_copy(v, copies);
                }
            }
            AirInstruction::FieldLoad { object, .. } => {
                if let AirValue::Register(new_r) =
                    Self::resolve_copy(&AirValue::Register(*object), copies)
                {
                    *object = new_r;
                }
            }
            AirInstruction::FieldStore { val, .. } => {
                *val = Self::resolve_copy(val, copies);
            }
            AirInstruction::Ref { source, .. } => {
                if let AirValue::Register(new_r) =
                    Self::resolve_copy(&AirValue::Register(*source), copies)
                {
                    *source = new_r;
                }
            }
            AirInstruction::Deref { ptr, .. } => {
                if let AirValue::Register(new_r) =
                    Self::resolve_copy(&AirValue::Register(*ptr), copies)
                {
                    *ptr = new_r;
                }
            }
            AirInstruction::Cast { val, .. } => {
                *val = Self::resolve_copy(val, copies);
            }
            _ => {}
        }
    }

    fn rewrite_term_vals(term: &mut AirTerminator, copies: &HashMap<RegisterId, AirValue>) {
        match term {
            AirTerminator::CondBr { cond, .. } => *cond = Self::resolve_copy(cond, copies),
            AirTerminator::Ret(Some(v)) => *v = Self::resolve_copy(v, copies),
            _ => {}
        }
    }

    pub fn constant_folding(module: &mut AirModule) {
        for func in module.functions.values_mut() {
            for block in &mut func.blocks {
                for instr in &mut block.instructions {
                    if let AirInstruction::Binary { target: _, op, left, right } = instr {
                        if let (AirValue::ConstInt(a), AirValue::ConstInt(b)) = (&*left, &*right) {
                            let res = match op {
                                arca_ast::BinaryOp::Add => a.wrapping_add(*b),
                                arca_ast::BinaryOp::Sub => a.wrapping_sub(*b),
                                arca_ast::BinaryOp::Mul => a.wrapping_mul(*b),
                                arca_ast::BinaryOp::BitAnd => a & *b,
                                arca_ast::BinaryOp::BitOr => a | *b,
                                arca_ast::BinaryOp::BitXor => a ^ *b,
                                arca_ast::BinaryOp::Shl => a.wrapping_shl(*b as u32),
                                arca_ast::BinaryOp::Shr => a.wrapping_shr(*b as u32),
                                _ => continue,
                            };
                            *left = AirValue::ConstInt(res);
                            *op = arca_ast::BinaryOp::Add;
                            *right = AirValue::ConstInt(0);
                        }
                    }
                }
            }
        }
    }

    pub fn dead_code_elimination(module: &mut AirModule) {
        for func in module.functions.values_mut() {
            let uses_setjmp = func.blocks.iter().any(|b| {
                b.instructions
                    .iter()
                    .any(|i| matches!(i, AirInstruction::Call { fn_name, .. } if fn_name == "__arca_setjmp"))
            });
            if uses_setjmp {
                continue;
            }
            loop {
                let mut loaded_or_escaped: HashSet<RegisterId> = HashSet::new();
                let mut used_vals: HashSet<RegisterId> = HashSet::new();
                for block in &func.blocks {
                    for instr in &block.instructions {
                        match instr {
                            AirInstruction::Store { ptr, val } => {
                                if let AirValue::Register(r) = val { used_vals.insert(*r); }
                                let _ = ptr;
                            }
                            AirInstruction::Load { ptr, .. } => {
                                loaded_or_escaped.insert(*ptr);
                                used_vals.insert(*ptr);
                            }
                            AirInstruction::Binary { left, right, .. } => {
                                if let AirValue::Register(r) = left { used_vals.insert(*r); }
                                if let AirValue::Register(r) = right { used_vals.insert(*r); }
                            }
                            AirInstruction::Call { args, .. } => {
                                for a in args {
                                    if let AirValue::Register(r) = a {
                                        used_vals.insert(*r);
                                        loaded_or_escaped.insert(*r);
                                    }
                                }
                            }
                            AirInstruction::IndirectCall { callee, args, .. } => {
                                if let AirValue::Register(r) = callee { used_vals.insert(*r); }
                                for a in args {
                                    if let AirValue::Register(r) = a {
                                        used_vals.insert(*r);
                                        loaded_or_escaped.insert(*r);
                                    }
                                }
                            }
                            AirInstruction::MakeClosure { captures, .. } => {
                                for (_, _, v) in captures {
                                    if let AirValue::Register(r) = v {
                                        used_vals.insert(*r);
                                        loaded_or_escaped.insert(*r);
                                    }
                                }
                            }
                            AirInstruction::ClosureEnvUnpack { env_reg, .. } => {
                                used_vals.insert(*env_reg);
                                loaded_or_escaped.insert(*env_reg);
                            }
                            AirInstruction::StructInit { fields, .. } => {
                                for (_, v) in fields {
                                    if let AirValue::Register(r) = v { used_vals.insert(*r); }
                                }
                            }
                            AirInstruction::FieldLoad { object, .. } => {
                                used_vals.insert(*object);
                                loaded_or_escaped.insert(*object);
                            }
                            AirInstruction::FieldStore { object, val, .. } => {
                                used_vals.insert(*object);
                                loaded_or_escaped.insert(*object);
                                if let AirValue::Register(r) = val {
                                    used_vals.insert(*r);
                                    loaded_or_escaped.insert(*r);
                                }
                            }
                            AirInstruction::Ref { source, .. } => {
                                used_vals.insert(*source);
                                loaded_or_escaped.insert(*source);
                            }
                            AirInstruction::Deref { ptr, .. } => {
                                used_vals.insert(*ptr);
                                loaded_or_escaped.insert(*ptr);
                            }
                            AirInstruction::Cast { val, .. } => {
                                if let AirValue::Register(r) = val {
                                    used_vals.insert(*r);
                                    loaded_or_escaped.insert(*r);
                                }
                            }
                            AirInstruction::Alloca { .. } => {}
                        }
                    }
                    match &block.terminator {
                        AirTerminator::CondBr { cond, .. } => {
                            if let AirValue::Register(r) = cond { used_vals.insert(*r); }
                        }
                        AirTerminator::Ret(Some(AirValue::Register(r))) => {
                            used_vals.insert(*r);
                            loaded_or_escaped.insert(*r);
                        }
                        _ => {}
                    }
                }
                let mut changed = false;
                for block in &mut func.blocks {
                    let before = block.instructions.len();
                    block.instructions.retain(|instr| match instr {
                        AirInstruction::Store { ptr, .. } => loaded_or_escaped.contains(ptr),
                        AirInstruction::Alloca { target, .. } => {
                            used_vals.contains(target) || loaded_or_escaped.contains(target)
                        }
                        AirInstruction::Load { target, .. } | AirInstruction::Binary { target, .. } => {
                            used_vals.contains(target)
                        }
                        _ => true,
                    });
                    if block.instructions.len() != before {
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
        }
    }

    pub fn inlining(_module: &mut AirModule) {}
    pub fn escape_analysis(_module: &mut AirModule) {}
    pub fn monomorphization(module: &mut AirModule) {
        use std::collections::HashMap;
        // Track concrete StructInit types per register within each function
        let mut specialized: HashMap<(String, String), AirFunction> = HashMap::new();
        let orig_fns = module.functions.clone();

        for func in module.functions.values_mut() {
            let mut reg_struct: HashMap<RegisterId, String> = HashMap::new();
            for block in &mut func.blocks {
                for instr in &mut block.instructions {
                    match instr {
                        AirInstruction::StructInit { target, struct_name, .. } => {
                            reg_struct.insert(*target, struct_name.clone());
                        }
                        AirInstruction::Store { ptr, val } => {
                            if let AirValue::Register(r) = val {
                                if let Some(sn) = reg_struct.get(r).cloned() {
                                    reg_struct.insert(*ptr, sn);
                                }
                            }
                        }
                        AirInstruction::Load { target, ptr, .. } => {
                            if let Some(sn) = reg_struct.get(ptr).cloned() {
                                reg_struct.insert(*target, sn);
                            }
                        }
                        AirInstruction::Call { fn_name, args, .. } => {
                            if let Some(callee) = orig_fns.get(fn_name) {
                                if let Some(first_arg) = args.first() {
                                    if let AirValue::Register(r) = first_arg {
                                        if let Some(concrete) = reg_struct.get(r).cloned() {
                                            if let Some((_, Type::Struct { name: iface, .. })) = callee.params.first() {
                                                if iface != &concrete && !iface.is_empty() {
                                                    let mono_name = format!("{}__mono_{}", fn_name, concrete);
                                                    if !specialized.contains_key(&(fn_name.clone(), concrete.clone())) {
                                                        let mut mono_fn = callee.clone();
                                                        mono_fn.name = mono_name.clone();
                                                        if let Some((_, pty)) = mono_fn.params.first_mut() {
                                                            *pty = Type::Struct {
                                                                name: concrete.clone(),
                                                                fields: HashMap::new(),
                                                                methods: HashMap::new(),
                                                            };
                                                        }
                                                        let iface_prefix = format!("{}.", iface);
                                                        let concrete_prefix = format!("{}.", concrete);
                                                        for mb in &mut mono_fn.blocks {
                                                            for mi in &mut mb.instructions {
                                                                if let AirInstruction::Call { fn_name: mfn, .. } = mi {
                                                                    if mfn.starts_with(&iface_prefix) {
                                                                        *mfn = mfn.replacen(&iface_prefix, &concrete_prefix, 1);
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        specialized.insert((fn_name.clone(), concrete.clone()), mono_fn);
                                                    }
                                                    *fn_name = mono_name;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        for ((_, _), mono_fn) in specialized {
            module.functions.insert(mono_fn.name.clone(), mono_fn);
        }
    }
    pub fn loop_unrolling(_module: &mut AirModule) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use arca_typechecker::PrimitiveType;

    #[test]
    fn test_static_interface_monomorphization() {
        let mut module = AirModule::new("iface_mod".into());
        let handle_fn = AirFunction {
            name: "handle".into(),
            params: vec![("s".into(), Type::Struct {
                name: "Signer".into(),
                fields: std::collections::HashMap::new(),
                methods: std::collections::HashMap::new(),
            })],
            param_registers: vec![RegisterId(0)],
            return_type: Type::Primitive(PrimitiveType::I64),
            blocks: vec![BasicBlock {
                id: BlockId(0),
                instructions: vec![AirInstruction::Call {
                    target: Some(RegisterId(1)),
                    fn_name: "Signer.sign".into(),
                    args: vec![AirValue::Register(RegisterId(0))],
                }],
                terminator: AirTerminator::Ret(Some(AirValue::Register(RegisterId(1)))),
            }],
            entry_block: BlockId(0),
        };
        let main_fn = AirFunction {
            name: "main".into(),
            params: vec![],
            param_registers: vec![],
            return_type: Type::Primitive(PrimitiveType::I64),
            blocks: vec![BasicBlock {
                id: BlockId(0),
                instructions: vec![
                    AirInstruction::StructInit {
                        target: RegisterId(0),
                        struct_name: "MlDsa65".into(),
                        fields: vec![],
                    },
                    AirInstruction::Call {
                        target: Some(RegisterId(1)),
                        fn_name: "handle".into(),
                        args: vec![AirValue::Register(RegisterId(0))],
                    },
                ],
                terminator: AirTerminator::Ret(Some(AirValue::Register(RegisterId(1)))),
            }],
            entry_block: BlockId(0),
        };
        module.functions.insert("handle".into(), handle_fn);
        module.functions.insert("main".into(), main_fn);

        AirOptimizer::monomorphization(&mut module);
        assert!(module.functions.contains_key("handle__mono_MlDsa65"));
        let mono = &module.functions["handle__mono_MlDsa65"];
        match &mono.blocks[0].instructions[0] {
            AirInstruction::Call { fn_name, .. } => assert_eq!(fn_name, "MlDsa65.sign"),
            other => panic!("expected Call, got {:?}", other),
        }
    }
}
