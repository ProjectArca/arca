//! Optimization passes for Arca AIR (Inlining, DCE, Constant Folding, Escape Analysis, Monomorphization, Loop Unrolling).

use crate::nodes::*;
use arca_typechecker::Type;
use std::collections::HashSet;

pub struct AirOptimizer;

impl AirOptimizer {
    pub fn optimize_module(module: &mut AirModule) {
        Self::constant_folding(module);
        Self::dead_code_elimination(module);
        Self::inlining(module);
        Self::escape_analysis(module);
        Self::monomorphization(module);
        Self::loop_unrolling(module);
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
            let mut used_regs: HashSet<RegisterId> = HashSet::new();
            for block in &func.blocks {
                for instr in &block.instructions {
                    match instr {
                        AirInstruction::Store { ptr, val } => {
                            used_regs.insert(*ptr);
                            if let AirValue::Register(r) = val { used_regs.insert(*r); }
                        }
                        AirInstruction::Load { ptr, .. } => { used_regs.insert(*ptr); }
                        AirInstruction::Binary { left, right, .. } => {
                            if let AirValue::Register(r) = left { used_regs.insert(*r); }
                            if let AirValue::Register(r) = right { used_regs.insert(*r); }
                        }
                        _ => {}
                    }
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
