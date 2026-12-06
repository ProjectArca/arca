//! HIR-to-SSA AIR lowering engine.

mod calls;
mod control;
mod expr;

use crate::nodes::*;
use arca_ast::TypeAnnotation;
use arca_hir::*;
use arca_typechecker::{PrimitiveType, Type};
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
pub(crate) struct BlockBuilder {
    pub(crate) id: BlockId,
    pub(crate) instrs: Vec<AirInstruction>,
}

impl BlockBuilder {
    fn new(id: BlockId) -> Self { Self { id, instrs: Vec::new() } }
    pub(crate) fn push(&mut self, instr: AirInstruction) { self.instrs.push(instr); }
    fn finish(self, terminator: AirTerminator) -> BasicBlock {
        BasicBlock { id: self.id, instructions: self.instrs, terminator }
    }
}

pub(crate) struct LoopFrame {
    pub(crate) header_block: BlockId,
    pub(crate) exit_block: BlockId,
    pub(crate) try_depth: usize,
}

pub(crate) struct LoweringCtx {
    pub(crate) blocks: Vec<BasicBlock>,
    pub(crate) current: BlockBuilder,
    pub(crate) loop_stack: Vec<LoopFrame>,
    pub(crate) try_depth: usize,
    pub(crate) param_regs: Vec<RegisterId>,
    pub(crate) last_expr_value: Option<AirValue>,
    pub(crate) defer_stack: Vec<HirExpr>,
    pub(crate) reg_structs: HashMap<RegisterId, String>,
    pub(crate) eu_ok_structs: HashMap<RegisterId, String>,
    pub(crate) reg_types: HashMap<RegisterId, Type>,
    pub(crate) slot_types: HashMap<RegisterId, Type>,
}

impl LoweringCtx {
    pub(crate) fn new(entry_id: BlockId) -> Self {
        Self {
            blocks: Vec::new(), current: BlockBuilder::new(entry_id),
            loop_stack: Vec::new(), try_depth: 0, param_regs: Vec::new(), last_expr_value: None,
            defer_stack: Vec::new(),
            reg_structs: HashMap::new(), eu_ok_structs: HashMap::new(),
            reg_types: HashMap::new(), slot_types: HashMap::new(),
        }
    }

    pub(crate) fn push_loop(&mut self, header: BlockId, exit: BlockId) {
        self.loop_stack.push(LoopFrame { header_block: header, exit_block: exit, try_depth: self.try_depth });
    }

    pub(crate) fn try_pops_for_loop_exit(&self) -> usize {
        self.loop_stack.last().map_or(0, |f| self.try_depth.saturating_sub(f.try_depth))
    }

    pub(crate) fn pop_loop(&mut self) { self.loop_stack.pop(); }
    pub(crate) fn loop_exit(&self) -> Option<BlockId> { self.loop_stack.last().map(|f| f.exit_block) }
    pub(crate) fn loop_header(&self) -> Option<BlockId> { self.loop_stack.last().map(|f| f.header_block) }

    pub(crate) fn set_terminator_and_switch(&mut self, terminator: AirTerminator, next_block: BlockId) {
        let new_current = BlockBuilder::new(next_block);
        let old = std::mem::replace(&mut self.current, new_current);
        self.blocks.push(old.finish(terminator));
    }

    pub(crate) fn finish_all(mut self, final_terminator: AirTerminator) -> Vec<BasicBlock> {
        self.blocks.push(self.current.finish(final_terminator));
        self.blocks
    }
}

#[derive(Clone)]
pub(crate) struct FnSig {
    pub(crate) ret: Option<TypeAnnotation>,
}

pub struct AirBuilder {
    next_reg: u32,
    next_block: u32,
    pub(crate) known_struct_vars: HashMap<String, String>,
    pub(crate) enum_map: HashMap<String, HashMap<String, i64>>,
    pub(crate) extra_functions: HashMap<String, AirFunction>,
    pub(crate) spawn_counter: u32,
    pub(crate) fn_sigs: HashMap<String, FnSig>,
    pub(crate) extern_sigs: HashMap<String, Option<TypeAnnotation>>,
    pub(crate) struct_names: HashSet<String>,
    pub(crate) struct_fields: HashMap<(String, String), String>,
    pub(crate) param_structs: HashMap<String, String>,
    pub(crate) current_struct: Option<String>,
    pub(crate) current_ret_ann: Option<TypeAnnotation>,
}

impl AirBuilder {
    pub fn new() -> Self {
        Self {
            next_reg: 0, next_block: 0,
            known_struct_vars: HashMap::new(), enum_map: HashMap::new(),
            extra_functions: HashMap::new(), spawn_counter: 0,
            fn_sigs: HashMap::new(), extern_sigs: HashMap::new(),
            struct_names: HashSet::new(), struct_fields: HashMap::new(), param_structs: HashMap::new(),
            current_struct: None, current_ret_ann: None,
        }
    }

    pub(crate) fn struct_payload(&self, ann: &Option<TypeAnnotation>) -> Option<(String, bool)> {
        let payload = match ann {
            Some(TypeAnnotation::Named(inner)) => (inner, false),
            Some(TypeAnnotation::ErrorUnion { ok, .. }) => match &**ok {
                TypeAnnotation::Named(inner) => (inner, true),
                _ => return None,
            },
            _ => return None,
        };
        self.struct_names.contains(payload.0).then(|| (payload.0.clone(), payload.1))
    }

    fn collect_signatures(&mut self, hir: &HirProgram) {
        self.fn_sigs.clear();
        self.struct_names.clear();
        self.struct_fields.clear();
        for (name, f) in &hir.functions {
            self.fn_sigs.insert(name.clone(), FnSig { ret: f.return_type.clone() });
        }
        for sname in hir.structs.keys() {
            self.struct_names.insert(sname.clone());
        }
        for (sname, s) in &hir.structs {
            for f in &s.fields {
                if let TypeAnnotation::Named(ft) = &f.type_ann {
                    if self.struct_names.contains(ft) {
                        self.struct_fields.insert((sname.clone(), f.name.clone()), ft.clone());
                    }
                }
            }
            for (mname, m) in &s.methods {
                self.fn_sigs.insert(format!("{}.{}", sname, mname), FnSig { ret: m.return_type.clone() });
            }
        }
        self.extern_sigs.clear();
        for e in &hir.externs {
            self.extern_sigs.insert(e.name.clone(), e.return_type.clone());
        }
    }

    pub(crate) fn declared_return_type(&self, name: &str) -> Option<Type> {
        let ann = self.fn_sigs.get(name).and_then(|s| s.ret.as_ref())
            .or_else(|| self.extern_sigs.get(name).and_then(|r| r.as_ref()))?;
        Some(hir_type_to_air_type(ann))
    }

    fn slot_type(&self, ann: Option<&TypeAnnotation>, init: Option<&HirExpr>, lowered: Option<&AirValue>, ctx: &LoweringCtx) -> Type {
        if let Some(a) = ann {
            return hir_type_to_air_type(a);
        }
        let from_value = |v: &AirValue| match v {
            AirValue::ConstString(_) => Some(Type::Primitive(PrimitiveType::String)),
            AirValue::Register(r) => ctx.reg_types.get(r).cloned(),
            _ => None,
        };
        if let Some(v) = lowered.and_then(from_value) {
            return v;
        }
        match init {
            Some(HirExpr::StructInit { struct_name, .. }) => Some(Type::Struct {
                name: struct_name.clone(),
                fields: HashMap::new(),
                methods: HashMap::new(),
            }),
            Some(HirExpr::Call { callee, .. }) => match &**callee {
                HirExpr::VarRef(n) => self.declared_return_type(n),
                _ => None,
            },
            _ => None,
        }
        .unwrap_or(Type::Primitive(PrimitiveType::I64))
    }

    pub(crate) fn emit_user_call(&mut self, name: &str, args: Vec<AirValue>, ctx: &mut LoweringCtx) -> AirValue {
        let is_void = self.fn_sigs.get(name).map_or(false, |sig| {
            sig.ret.as_ref().map_or(true, |r| {
                matches!(hir_type_to_air_type(r), Type::Primitive(PrimitiveType::Void))
            })
        });
        let target = if is_void { None } else { Some(self.fresh_reg()) };
        ctx.current.push(AirInstruction::Call { target, fn_name: name.to_string(), args });
        if let Some(target) = target {
            if let Some(sig) = self.fn_sigs.get(name) {
                if let Some(ret) = &sig.ret {
                    ctx.reg_types.insert(target, hir_type_to_air_type(ret));
                }
                if let Some((sname, is_eu)) = self.struct_payload(&sig.ret) {
                    if is_eu { ctx.eu_ok_structs.insert(target, sname); }
                    else { ctx.reg_structs.insert(target, sname); }
                }
            }
            AirValue::Register(target)
        } else {
            AirValue::ConstInt(0)
        }
    }

    pub(crate) fn fresh_reg(&mut self) -> RegisterId {
        let id = self.next_reg; self.next_reg += 1; RegisterId(id)
    }

    pub(crate) fn fresh_block(&mut self) -> BlockId {
        let id = self.next_block; self.next_block += 1; BlockId(id)
    }

    pub fn build_module(&mut self, hir: &HirProgram) -> AirModule {
        self.enum_map = hir.enums.clone();
        self.collect_signatures(hir);
        let mut functions = HashMap::new();
        for (name, hir_fn) in &hir.functions {
            functions.insert(name.clone(), self.build_function(hir_fn));
        }
        for hir_struct in hir.structs.values() {
            for (mname, mfn) in &hir_struct.methods {
                let mut method_fn = mfn.clone();
                if let Some(first_param) = method_fn.params.first_mut() {
                    if first_param.name == "self" {
                        first_param.type_ann = TypeAnnotation::Named(hir_struct.name.clone());
                    }
                }
                self.current_struct = Some(hir_struct.name.clone());
                let air_fn = self.build_function(&method_fn);
                self.current_struct = None;
                functions.insert(format!("{}.{}", hir_struct.name, mname), air_fn);
            }
        }
        for (k, v) in self.extra_functions.drain() {
            functions.insert(k, v);
        }
        AirModule { name: "main_module".to_string(), functions }
    }

    pub fn build_function(&mut self, hir_fn: &HirFn) -> AirFunction {
        let entry_id = self.fresh_block();
        let mut var_map: HashMap<String, RegisterId> = HashMap::new();
        let mut ctx = LoweringCtx::new(entry_id);

        self.known_struct_vars.clear();
        self.param_structs.clear();
        self.current_ret_ann = hir_fn.return_type.clone();
        for param in &hir_fn.params {
            let reg = self.fresh_reg();
            ctx.param_regs.push(reg);
            var_map.insert(param.name.clone(), reg);
            if let TypeAnnotation::Named(t) = &param.type_ann {
                if self.struct_names.contains(t) {
                    self.param_structs.insert(param.name.clone(), t.clone());
                }
            }
        }

        for stmt in &hir_fn.body.statements {
            self.lower_stmt(stmt, &mut ctx, &mut var_map);
        }
        let ret_val = hir_fn.body.final_expr.as_ref().map(|e| self.lower_expr(e, &mut ctx, &mut var_map));
        let defers = std::mem::take(&mut ctx.defer_stack);
        for d in defers.into_iter().rev() {
            self.lower_expr(&d, &mut ctx, &mut var_map);
        }

        let return_type = hir_fn.return_type.as_ref().map(hir_type_to_air_type)
            .unwrap_or(Type::Primitive(PrimitiveType::Void));
        let air_params: Vec<(String, Type)> = hir_fn.params.iter()
            .map(|p| (p.name.clone(), hir_type_to_air_type(&p.type_ann)))
            .collect();
        let param_registers = ctx.param_regs.clone();

        AirFunction {
            name: hir_fn.name.clone(),
            params: air_params,
            param_registers,
            return_type,
            blocks: ctx.finish_all(AirTerminator::Ret(ret_val)),
            entry_block: entry_id,
        }
    }

    pub(crate) fn lower_stmt(&mut self, stmt: &HirStmt, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) {
        match stmt {
            HirStmt::VarDecl { name, type_ann, init, .. } => {
                let declared = type_ann.as_ref().map(hir_type_to_air_type);
                let ptr_reg = self.fresh_reg();
                let alloca_idx = ctx.current.instrs.len();
                let slot_ty = declared.clone().unwrap_or(Type::Primitive(PrimitiveType::I64));
                ctx.current.push(AirInstruction::Alloca { target: ptr_reg, ty: slot_ty });
                var_map.insert(name.clone(), ptr_reg);
                if let Some(init_expr) = init {
                    if let HirExpr::StructInit { struct_name, .. } = init_expr {
                        self.known_struct_vars.insert(name.clone(), struct_name.clone());
                    }
                    let val = self.lower_expr(init_expr, ctx, var_map);
                    let ty = self.slot_type(type_ann.as_ref(), Some(init_expr), Some(&val), ctx);
                    ctx.slot_types.insert(ptr_reg, ty.clone());
                    if let Some(AirInstruction::Alloca { ty: aty, .. }) = ctx.current.instrs.get_mut(alloca_idx) {
                        *aty = ty;
                    }
                    if let AirValue::Register(r) = &val {
                        if let Some(sname) = ctx.reg_structs.get(r) {
                            self.known_struct_vars.insert(name.clone(), sname.clone());
                        }
                    }
                    ctx.current.push(AirInstruction::Store { ptr: ptr_reg, val });
                }
            }
            HirStmt::Return(opt_expr) => {
                let ret_val = opt_expr.as_ref().map(|e| self.lower_expr(e, ctx, var_map));
                self.emit_try_pops(ctx, ctx.try_depth);
                let defers = ctx.defer_stack.clone();
                for d in defers.into_iter().rev() {
                    self.lower_expr(&d, ctx, var_map);
                }
                let next = self.fresh_block();
                ctx.set_terminator_and_switch(AirTerminator::Ret(ret_val), next);
            }
            HirStmt::Expr(expr) => {
                let val = self.lower_expr(expr, ctx, var_map);
                ctx.last_expr_value = Some(val);
            }
            HirStmt::Defer(expr) => ctx.defer_stack.push(expr.clone()),
            HirStmt::Break => {
                if let Some(exit) = ctx.loop_exit() {
                    let pops = ctx.try_pops_for_loop_exit();
                    self.emit_try_pops(ctx, pops);
                    let next = self.fresh_block();
                    ctx.set_terminator_and_switch(AirTerminator::Br(exit), next);
                }
            }
            HirStmt::Continue => {
                if let Some(header) = ctx.loop_header() {
                    let pops = ctx.try_pops_for_loop_exit();
                    self.emit_try_pops(ctx, pops);
                    let next = self.fresh_block();
                    ctx.set_terminator_and_switch(AirTerminator::Br(header), next);
                }
            }
            HirStmt::Destructure { fields, init, .. } => {
                let init_val = self.lower_expr(init, ctx, var_map);
                for fname in fields {
                    let ptr_reg = self.fresh_reg();
                    ctx.current.push(AirInstruction::Alloca { target: ptr_reg, ty: Type::Primitive(PrimitiveType::I64) });
                    var_map.insert(fname.clone(), ptr_reg);
                    ctx.current.push(AirInstruction::Store { ptr: ptr_reg, val: init_val.clone() });
                }
            }
            HirStmt::Assign { target, value } => {
                let val = self.lower_expr(value, ctx, var_map);
                if let AirValue::Register(r) = &val {
                    if let Some(sname) = ctx.reg_structs.get(r) {
                        self.known_struct_vars.insert(target.clone(), sname.clone());
                    }
                }
                if let Some(&reg) = var_map.get(target) {
                    ctx.current.push(AirInstruction::Store { ptr: reg, val });
                }
            }
        }
    }
}

pub fn annotation_to_type(ann: &TypeAnnotation) -> Type {
    hir_type_to_air_type(ann)
}

pub(crate) fn hir_type_to_air_type(ann: &TypeAnnotation) -> Type {
    match ann {
        TypeAnnotation::Named(name) => match name.as_str() {
            "i8" => Type::Primitive(PrimitiveType::I8), "i16" => Type::Primitive(PrimitiveType::I16),
            "i32" => Type::Primitive(PrimitiveType::I32), "i64" | "int" => Type::Primitive(PrimitiveType::I64),
            "u8" => Type::Primitive(PrimitiveType::U8), "u16" => Type::Primitive(PrimitiveType::U16),
            "u32" => Type::Primitive(PrimitiveType::U32), "u64" => Type::Primitive(PrimitiveType::U64),
            "f32" => Type::Primitive(PrimitiveType::F32), "f64" => Type::Primitive(PrimitiveType::F64),
            "bool" => Type::Primitive(PrimitiveType::Bool), "string" => Type::Primitive(PrimitiveType::String),
            "void" => Type::Primitive(PrimitiveType::Void),
            custom => Type::Struct { name: custom.to_string(), fields: HashMap::new(), methods: HashMap::new() },
        },
        TypeAnnotation::Ref { inner } | TypeAnnotation::Ptr { inner } | TypeAnnotation::Dyn(inner) => {
            Type::Reference { inner: Box::new(hir_type_to_air_type(inner)), is_mut: false }
        }
        TypeAnnotation::ErrorUnion { ok, err } => {
            Type::ErrorUnion(vec![hir_type_to_air_type(ok), hir_type_to_air_type(err)])
        }
        _ => Type::Primitive(PrimitiveType::I64),
    }
}
