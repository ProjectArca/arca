use crate::nodes::*;
use arca_ast::{BinaryOp, LiteralKind, Pattern, TypeAnnotation};
use arca_hir::*;
use arca_typechecker::{PrimitiveType, Type};
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
struct BlockBuilder {
    id: BlockId,
    instrs: Vec<AirInstruction>,
}

impl BlockBuilder {
    fn new(id: BlockId) -> Self {
        Self { id, instrs: Vec::new() }
    }
    fn push(&mut self, instr: AirInstruction) {
        self.instrs.push(instr);
    }
    fn finish(self, terminator: AirTerminator) -> BasicBlock {
        BasicBlock { id: self.id, instructions: self.instrs, terminator }
    }
}

struct LoopFrame {
    header_block: BlockId,
    exit_block: BlockId,
    /// `try_depth` when the loop was entered; `break`/`continue` must leave any
    /// `try` block opened inside the loop before jumping out.
    try_depth: usize,
}

struct LoweringCtx {
    blocks: Vec<BasicBlock>,
    current: BlockBuilder,
    loop_stack: Vec<LoopFrame>,
    /// Handlers pushed by `try` blocks that are still active on this path.
    try_depth: usize,
    param_regs: Vec<RegisterId>,
    last_expr_value: Option<AirValue>,
    defer_stack: Vec<HirExpr>,
    /// Registers holding a struct value (struct literals, struct-returning calls, `?` unwraps).
    reg_structs: HashMap<RegisterId, String>,
    /// Registers holding an error union whose ok side is a struct (`Server ! string` call results).
    eu_ok_structs: HashMap<RegisterId, String>,
    /// Type of every value register whose type is known from a declaration (call results).
    reg_types: HashMap<RegisterId, Type>,
    /// Type of every variable slot, so that loading a variable yields its declared type.
    slot_types: HashMap<RegisterId, Type>,
}

impl LoweringCtx {
    fn new(entry_id: BlockId) -> Self {
        Self {
            blocks: Vec::new(), current: BlockBuilder::new(entry_id),
            loop_stack: Vec::new(), try_depth: 0, param_regs: Vec::new(), last_expr_value: None,
            defer_stack: Vec::new(),
            reg_structs: HashMap::new(), eu_ok_structs: HashMap::new(),
            reg_types: HashMap::new(),
            slot_types: HashMap::new(),
        }
    }

    fn push_loop(&mut self, header: BlockId, exit: BlockId) {
        self.loop_stack.push(LoopFrame { header_block: header, exit_block: exit, try_depth: self.try_depth });
    }

    /// Pop every handler opened inside the loop before jumping out of it.
    fn try_pops_for_loop_exit(&self) -> usize {
        self.loop_stack.last().map_or(0, |f| self.try_depth.saturating_sub(f.try_depth))
    }

    fn pop_loop(&mut self) {
        self.loop_stack.pop();
    }

    fn loop_exit(&self) -> Option<BlockId> {
        self.loop_stack.last().map(|f| f.exit_block)
    }

    fn loop_header(&self) -> Option<BlockId> {
        self.loop_stack.last().map(|f| f.header_block)
    }

    fn set_terminator_and_switch(&mut self, terminator: AirTerminator, next_block: BlockId) {
        let new_current = BlockBuilder::new(next_block);
        let old = std::mem::replace(&mut self.current, new_current);
        self.blocks.push(old.finish(terminator));
    }

    fn finish_all(mut self, final_terminator: AirTerminator) -> Vec<BasicBlock> {
        self.blocks.push(self.current.finish(final_terminator));
        self.blocks
    }
}

/// Static signature of a user-defined function (`name`) or method (`Struct.method`).
#[derive(Clone)]
struct FnSig {
    ret: Option<TypeAnnotation>,
}

pub struct AirBuilder {
    next_reg: u32,
    next_block: u32,
    known_struct_vars: HashMap<String, String>,
    enum_map: HashMap<String, HashMap<String, i64>>,
    extra_functions: HashMap<String, AirFunction>,
    spawn_counter: u32,
    /// Every user-defined function and method, keyed `"name"` / `"Struct.method"`.
    fn_sigs: HashMap<String, FnSig>,
    /// Return type of every declared `extern fn`.
    extern_sigs: HashMap<String, Option<TypeAnnotation>>,
    struct_names: HashSet<String>,
    /// Current function only: parameter name -> struct type name (covers `self`).
    param_structs: HashMap<String, String>,
    /// Struct whose method body is currently being lowered (resolves `Self::method`).
    current_struct: Option<String>,
    /// Return type annotation of the function being lowered.
    current_ret_ann: Option<TypeAnnotation>,
}

impl AirBuilder {
    pub fn new() -> Self {
        Self {
            next_reg: 0,
            next_block: 0,
            known_struct_vars: HashMap::new(),
            enum_map: HashMap::new(),
            extra_functions: HashMap::new(),
            spawn_counter: 0,
            fn_sigs: HashMap::new(),
            extern_sigs: HashMap::new(),
            struct_names: HashSet::new(),
            param_structs: HashMap::new(),
            current_struct: None,
            current_ret_ann: None,
        }
    }

    /// Struct carried by a value typed `ann`: the named struct itself, or the
    /// ok side of an error union `Struct ! E`. Returns `(struct, is_error_union)`.
    fn struct_payload(&self, ann: &Option<TypeAnnotation>) -> Option<(String, bool)> {
        let payload = match ann {
            Some(TypeAnnotation::Named(inner)) => (inner, false),
            Some(TypeAnnotation::ErrorUnion { ok, .. }) => match &**ok {
                TypeAnnotation::Named(inner) => (inner, true),
                _ => return None,
            },
            _ => return None,
        };
        if self.struct_names.contains(payload.0) {
            Some((payload.0.clone(), payload.1))
        } else {
            None
        }
    }

    fn collect_signatures(&mut self, hir: &HirProgram) {
        self.fn_sigs.clear();
        self.struct_names.clear();
        for (name, f) in &hir.functions {
            self.fn_sigs.insert(name.clone(), FnSig { ret: f.return_type.clone() });
        }
        for (sname, s) in &hir.structs {
            self.struct_names.insert(sname.clone());
            for (mname, m) in &s.methods {
                self.fn_sigs.insert(format!("{}.{}", sname, mname), FnSig { ret: m.return_type.clone() });
            }
        }
        self.extern_sigs.clear();
        for e in &hir.externs {
            self.extern_sigs.insert(e.name.clone(), e.return_type.clone());
        }
    }

    /// Return type of `name` when it is declared in this program (function,
    /// method or `extern fn`); `None` for compiler built-ins.
    fn declared_return_type(&self, name: &str) -> Option<Type> {
        let ann = self
            .fn_sigs
            .get(name)
            .and_then(|s| s.ret.as_ref())
            .or_else(|| self.extern_sigs.get(name).and_then(|r| r.as_ref()))?;
        Some(hir_type_to_air_type(ann))
    }

    /// Type of the slot of a new variable: its annotation, else the type of the
    /// initialiser when that is known (a string literal, a struct value or the
    /// declared result of a call), else `i64`.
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
                fields: std::collections::HashMap::new(),
                methods: std::collections::HashMap::new(),
            }),
            Some(HirExpr::Call { callee, .. }) => match &**callee {
                HirExpr::VarRef(n) => self.declared_return_type(n),
                _ => None,
            },
            _ => None,
        }
        .unwrap_or(Type::Primitive(PrimitiveType::I64))
    }

    /// Emit a call to a user-defined function and remember what its result register holds.
    fn emit_user_call(&mut self, name: &str, args: Vec<AirValue>, ctx: &mut LoweringCtx) -> AirValue {
        let target = self.fresh_reg();
        ctx.current.push(AirInstruction::Call { target: Some(target), fn_name: name.to_string(), args });
        if let Some(sig) = self.fn_sigs.get(name) {
            if let Some(ret) = &sig.ret {
                ctx.reg_types.insert(target, hir_type_to_air_type(ret));
            }
            if let Some((sname, is_eu)) = self.struct_payload(&sig.ret) {
                if is_eu {
                    ctx.eu_ok_structs.insert(target, sname);
                } else {
                    ctx.reg_structs.insert(target, sname);
                }
            }
        }
        AirValue::Register(target)
    }

    fn fresh_reg(&mut self) -> RegisterId {
        let id = self.next_reg; self.next_reg += 1; RegisterId(id)
    }

    fn fresh_block(&mut self) -> BlockId {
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
                        first_param.type_ann = arca_ast::TypeAnnotation::Named(hir_struct.name.clone());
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

        // Variable-to-struct knowledge is per function; never inherit it from the previous one.
        self.known_struct_vars.clear();
        self.param_structs.clear();
        self.current_ret_ann = hir_fn.return_type.clone();
        for param in &hir_fn.params {
            let reg = self.fresh_reg();
            ctx.param_regs.push(reg);
            var_map.insert(param.name.clone(), reg);
            if let arca_ast::TypeAnnotation::Named(t) = &param.type_ann {
                if self.struct_names.contains(t) {
                    self.param_structs.insert(param.name.clone(), t.clone());
                }
            }
        }

        for stmt in &hir_fn.body.statements {
            self.lower_stmt(stmt, &mut ctx, &mut var_map);
        }

        let ret_val = hir_fn.body.final_expr.as_ref()
            .map(|e| self.lower_expr(e, &mut ctx, &mut var_map));

        let defers = std::mem::take(&mut ctx.defer_stack);
        for d in defers.into_iter().rev() {
            self.lower_expr(&d, &mut ctx, &mut var_map);
        }

        let return_type = hir_fn
            .return_type
            .as_ref()
            .map(|t| hir_type_to_air_type(t))
            .unwrap_or(Type::Primitive(PrimitiveType::Void));

        let air_params: Vec<(String, Type)> = hir_fn
            .params
            .iter()
            .map(|p| (p.name.clone(), hir_type_to_air_type(&p.type_ann)))
            .collect();

        let param_registers: Vec<RegisterId> = ctx.param_regs.clone();

        AirFunction {
            name: hir_fn.name.clone(),
            params: air_params,
            param_registers,
            return_type,
            blocks: ctx.finish_all(AirTerminator::Ret(ret_val)),
            entry_block: entry_id,
        }
    }

    fn lower_stmt(&mut self, stmt: &HirStmt, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) {
        match stmt {
            HirStmt::VarDecl { name, type_ann, init, .. } => {
                // The slot is typed before the initialiser runs so that a
                // variable never refers to itself.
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
                    // Give the slot its type when the initialiser left it in this block.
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
                let defers = std::mem::take(&mut ctx.defer_stack);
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
            HirStmt::Defer(expr) => { ctx.defer_stack.push(expr.clone()); }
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

    fn lower_expr(&mut self, expr: &HirExpr, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        match expr {
            HirExpr::Literal(lit) => match lit {
                LiteralKind::Int(n) => AirValue::ConstInt(*n),
                LiteralKind::Float(f) => AirValue::ConstFloat(*f),
                LiteralKind::String(s) => AirValue::ConstString(s.clone()),
                LiteralKind::Bool(b) => AirValue::ConstBool(*b),
                LiteralKind::Char(c) => AirValue::ConstString(c.to_string()),
                LiteralKind::None => AirValue::ConstInt(0),
            },
            HirExpr::VarRef(name) => {
                if let Some(reg) = var_map.get(name) {
                    if ctx.param_regs.contains(reg) {
                        AirValue::Register(*reg)
                    } else {
                        let loaded_reg = self.fresh_reg();
                        let ty = ctx.slot_types.get(reg).cloned().unwrap_or(Type::Primitive(PrimitiveType::I64));
                        ctx.current.push(AirInstruction::Load { target: loaded_reg, ptr: *reg, ty });
                        AirValue::Register(loaded_reg)
                    }
                } else {
                    AirValue::ConstString(name.clone())
                }
            }
            HirExpr::Binary { left, op, right } => {
                let lval = self.lower_expr(left, ctx, var_map);
                let rval = self.lower_expr(right, ctx, var_map);
                let target = self.fresh_reg();
                ctx.current.push(AirInstruction::Binary { target, op: *op, left: lval, right: rval });
                AirValue::Register(target)
            }
            HirExpr::Unary { op, expr } => {
                let val = self.lower_expr(expr, ctx, var_map);
                let target = self.fresh_reg();
                let (left, right, air_op) = match op {
                    arca_ast::UnaryOp::Not => (val, AirValue::ConstBool(false), BinaryOp::Equal),
                    arca_ast::UnaryOp::Neg => (AirValue::ConstInt(0), val, BinaryOp::Sub),
                };
                ctx.current.push(AirInstruction::Binary { target, op: air_op, left, right });
                AirValue::Register(target)
            }
            HirExpr::Call { callee, args } => {
                let mut arg_vals = Vec::new();
                for a in args { arg_vals.push(self.lower_expr(a, ctx, var_map)); }
                let (callee_name, method_obj) = match &**callee {
                    HirExpr::VarRef(n) => {
                        // A user-defined function always wins over the name-based
                        // built-in normalisation below.
                        if self.fn_sigs.contains_key(n) {
                            return self.emit_user_call(n, arg_vals, ctx);
                        }
                        (n.clone(), None)
                    }
                    HirExpr::Literal(LiteralKind::Int(tag)) => {
                        // Enum variant construction: tag + args = payload variant
                        let mut found = String::new();
                        for (ename, vmap) in &self.enum_map {
                            for (vname, &vt) in vmap {
                                if vt == *tag && !arg_vals.is_empty() {
                                    found = format!("{}.{}", ename, vname);
                                    break;
                                }
                            }
                            if !found.is_empty() { break; }
                        }
                        if !found.is_empty() { (found, None) } else { ("unknown_callee".to_string(), None) }
                    }
                    HirExpr::Member { object, property, .. } => {
                        let obj_val = self.lower_expr(object, ctx, var_map);
                        let is_variable = matches!(&**object, HirExpr::VarRef(n) if var_map.contains_key(n.as_str()));

                        // 1. Instance method on a typed receiver: `srv.next_request()`.
                        //    Resolved from the receiver's static struct type, so a user
                        //    method named like a built-in (get/set/contains/...) is never hijacked.
                        let receiver = match &**object {
                            HirExpr::VarRef(n) if is_variable => self
                                .known_struct_vars
                                .get(n)
                                .or_else(|| self.param_structs.get(n))
                                .cloned(),
                            HirExpr::VarRef(_) => None,
                            _ => match obj_val {
                                AirValue::Register(r) => ctx.reg_structs.get(&r).cloned(),
                                _ => None,
                            },
                        };
                        if let Some(sname) = receiver {
                            let method = format!("{}.{}", sname, property);
                            if self.fn_sigs.contains_key(&method) {
                                let mut full = vec![obj_val];
                                full.append(&mut arg_vals);
                                return self.emit_user_call(&method, full, ctx);
                            }
                        }

                        // 2. Associated method on the type itself: `Server.bind(port)`,
                        //    `Server::bind(port)`, or `Self::bind(port)` inside a method.
                        //    The type name is NOT passed as an argument.
                        if let HirExpr::VarRef(n) = &**object {
                            if !is_variable {
                                let owner = if n == "Self" {
                                    self.current_struct.clone().unwrap_or_default()
                                } else {
                                    n.clone()
                                };
                                let method = format!("{}.{}", owner, property);
                                if self.fn_sigs.contains_key(&method) {
                                    return self.emit_user_call(&method, arg_vals, ctx);
                                }
                            }
                        }

                        let fn_name = match &**object {
                            HirExpr::VarRef(n) => {
                                if let Some(sname) = self.known_struct_vars.get(n) {
                                    format!("{}.{}", sname, property)
                                } else {
                                    format!("{}.{}", n, property)
                                }
                            }
                            _ => property.clone(),
                        };
                        (fn_name, Some(obj_val))
                    }
                    _ => ("unknown_callee".to_string(), None),
                };
                // Normalize built-in method calls to known runtime function names
                let (normalized_name, final_args) = self.normalize_call(&callee_name, method_obj, &arg_vals);
                if normalized_name == "println" || normalized_name == "print" {
                    let target = self.fresh_reg();
                    ctx.current.push(AirInstruction::Call { target: Some(target), fn_name: normalized_name, args: final_args });
                    AirValue::ConstInt(0)
                } else {
                    let target = self.fresh_reg();
                    ctx.current.push(AirInstruction::Call { target: Some(target), fn_name: normalized_name.clone(), args: final_args });
                    if let Some(ret) = self.declared_return_type(&normalized_name) {
                        ctx.reg_types.insert(target, ret);
                    }
                    AirValue::Register(target)
                }
            }
            HirExpr::StructInit { struct_name, fields } => {
                let mut field_vals = Vec::new();
                for (fname, fexpr) in fields { field_vals.push((fname.clone(), self.lower_expr(fexpr, ctx, var_map))); }
                let target = self.fresh_reg();
                if !struct_name.is_empty() {
                    ctx.reg_structs.insert(target, struct_name.clone());
                }
                ctx.current.push(AirInstruction::StructInit { target, struct_name: struct_name.clone(), fields: field_vals });
                AirValue::Register(target)
            }
            HirExpr::Member { object, property, .. } => {
                let obj_val = self.lower_expr(object, ctx, var_map);
                let obj_reg = match obj_val {
                    AirValue::Register(r) => r,
                    _ => {
                        let r = self.fresh_reg();
                        ctx.current.push(AirInstruction::Alloca { target: r, ty: Type::Primitive(PrimitiveType::I64) });
                        ctx.current.push(AirInstruction::Store { ptr: r, val: obj_val });
                        r
                    }
                };
                let target = self.fresh_reg();
                ctx.current.push(AirInstruction::FieldLoad { target, object: obj_reg, field: property.clone() });
                AirValue::Register(target)
            }
            HirExpr::If { cond, then_branch, else_branch } =>
                self.lower_if(cond, then_branch, else_branch.as_deref(), ctx, var_map),
            HirExpr::Match { value, arms } => self.lower_match(value, arms, ctx, var_map),
            HirExpr::Loop(body) => self.lower_loop(body, ctx, var_map),
            HirExpr::Block(b) => {
                for stmt in &b.statements { self.lower_stmt(stmt, ctx, var_map); }
                b.final_expr.as_ref().map(|fe| self.lower_expr(fe, ctx, var_map))
                    .or_else(|| ctx.last_expr_value.take())
                    .unwrap_or(AirValue::ConstInt(0))
            }
            HirExpr::Borrow(inner) => {
                let inner_reg = if let HirExpr::VarRef(name) = &**inner {
                    if let Some(&reg) = var_map.get(name) {
                        reg
                    } else {
                        let r = self.fresh_reg();
                        ctx.current.push(AirInstruction::Alloca { target: r, ty: Type::Primitive(PrimitiveType::I64) });
                        r
                    }
                } else {
                    let inner_val = self.lower_expr(inner, ctx, var_map);
                    let r = self.fresh_reg();
                    ctx.current.push(AirInstruction::Alloca { target: r, ty: Type::Primitive(PrimitiveType::I64) });
                    ctx.current.push(AirInstruction::Store { ptr: r, val: inner_val });
                    r
                };
                let target = self.fresh_reg();
                ctx.current.push(AirInstruction::Ref { target, source: inner_reg });
                AirValue::Register(target)
            }
            HirExpr::Move(inner) => self.lower_expr(inner, ctx, var_map),
            HirExpr::Comptime(b) => {
                for stmt in &b.statements { self.lower_stmt(stmt, ctx, var_map); }
                b.final_expr.as_ref().map(|fe| self.lower_expr(fe, ctx, var_map)).unwrap_or(AirValue::ConstInt(0))
            }
            HirExpr::GroupBlock(b) => {
                for stmt in &b.statements { self.lower_stmt(stmt, ctx, var_map); }
                b.final_expr.as_ref().map(|fe| self.lower_expr(fe, ctx, var_map)).unwrap_or(AirValue::ConstInt(0))
            }
            HirExpr::Closure { body, .. } => self.lower_expr(body, ctx, var_map),
            HirExpr::TryBlock { body, catch_var, catch_body } =>
                self.lower_try(body, catch_var.as_deref(), catch_body.as_ref(), ctx, var_map),
            HirExpr::TryPropagate(inner) => {
                let val = self.lower_expr(inner, ctx, var_map);
                let is_err_reg = self.fresh_reg();
                ctx.current.push(AirInstruction::Call {
                    target: Some(is_err_reg),
                    fn_name: "__arca_eu_is_err".to_string(),
                    args: vec![val.clone()],
                });
                let err_bb = self.fresh_block();
                let ok_bb = self.fresh_block();
                ctx.set_terminator_and_switch(
                    AirTerminator::CondBr {
                        cond: AirValue::Register(is_err_reg),
                        then_block: err_bb,
                        else_block: ok_bb,
                    },
                    err_bb,
                );
                // The error leaves the function in this function's own error
                // union, whatever union the inner call used. Close any `try` we
                // are inside.
                let propagated = self.fresh_reg();
                ctx.current.push(AirInstruction::Call {
                    target: Some(propagated),
                    fn_name: "__arca_eu_into_err".to_string(),
                    args: vec![val.clone()],
                });
                if let Some(ret) = &self.current_ret_ann {
                    ctx.reg_types.insert(propagated, hir_type_to_air_type(ret));
                }
                self.emit_try_pops(ctx, ctx.try_depth);
                ctx.set_terminator_and_switch(AirTerminator::Ret(Some(AirValue::Register(propagated))), ok_bb);
                let unwrapped = self.fresh_reg();
                if let AirValue::Register(r) = &val {
                    if let Some(sname) = ctx.eu_ok_structs.get(r) {
                        ctx.reg_structs.insert(unwrapped, sname.clone());
                    }
                }
                ctx.current.push(AirInstruction::Call {
                    target: Some(unwrapped),
                    fn_name: "__arca_eu_unwrap".to_string(),
                    args: vec![val],
                });
                AirValue::Register(unwrapped)
            }
            HirExpr::Spawn(b) => self.lower_spawn(b, ctx, var_map),
            HirExpr::ForLoop { init, cond, update, body } => self.lower_for_loop(init.as_deref(), cond.as_deref(), update.as_deref(), body, ctx, var_map),
            HirExpr::ForIn { index_var, item_var, iterable, body } => self.lower_for_in(index_var, item_var, iterable, body, ctx, var_map),
            HirExpr::Throw(value) => {
                // `__arca_throw` never returns: it unwinds to the innermost
                // handler of this thread or aborts the program. Whatever is
                // lowered next lands in an unreachable block.
                let val = self.lower_expr(value, ctx, var_map);
                ctx.current.push(AirInstruction::Call {
                    target: None,
                    fn_name: "__arca_throw".to_string(),
                    args: vec![val],
                });
                let dead = self.fresh_block();
                ctx.set_terminator_and_switch(AirTerminator::Unreachable, dead);
                AirValue::ConstInt(0)
            }
            HirExpr::Array(elements) => {
                let handle = self.fresh_reg();
                ctx.current.push(AirInstruction::Alloca { target: handle, ty: Type::Primitive(PrimitiveType::I64) });
                ctx.current.push(AirInstruction::Call {
                    target: Some(handle),
                    fn_name: "arca_vec_new".to_string(),
                    args: vec![],
                });
                for elem in elements {
                    let ev = self.lower_expr(elem, ctx, var_map);
                    ctx.current.push(AirInstruction::Call {
                        target: None,
                        fn_name: "arca_vec_push".to_string(),
                        args: vec![AirValue::Register(handle), ev],
                    });
                }
                let result = self.fresh_reg();
                ctx.current.push(AirInstruction::Alloca { target: result, ty: Type::Primitive(PrimitiveType::I64) });
                ctx.current.push(AirInstruction::Store { ptr: result, val: AirValue::Register(handle) });
                let load = self.fresh_reg();
                ctx.current.push(AirInstruction::Load { target: load, ptr: result, ty: Type::Primitive(PrimitiveType::I64) });
                AirValue::Register(load)
            }
        }
    }

    fn emit_try_pops(&mut self, ctx: &mut LoweringCtx, count: usize) {
        for _ in 0..count {
            ctx.current.push(AirInstruction::Call {
                target: None,
                fn_name: "__arca_try_pop".to_string(),
                args: vec![],
            });
        }
    }

    /// `try { .. } catch e { .. }`.
    ///
    /// A handler is pushed on the runtime stack of the current thread and armed
    /// with `setjmp`. A `throw` anywhere below it (in this function or in a
    /// callee) jumps straight to the handler block with its value; nothing after
    /// the `throw` runs. The handler is popped on the normal path, on `return`,
    /// `break`, `continue` and on `?`, so a stale handler can never be entered.
    fn lower_try(&mut self, body: &HirBlock, catch_var: Option<&str>, catch_body: Option<&HirBlock>,
                 ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let int64 = Type::Primitive(PrimitiveType::I64);
        let err_slot = self.fresh_reg();
        ctx.current.push(AirInstruction::Alloca { target: err_slot, ty: int64.clone() });
        ctx.current.push(AirInstruction::Store { ptr: err_slot, val: AirValue::ConstInt(0) });
        let result_slot = self.fresh_reg();
        ctx.current.push(AirInstruction::Alloca { target: result_slot, ty: int64.clone() });

        let try_block = self.fresh_block();
        let handler_block = self.fresh_block();
        let merge_block = self.fresh_block();

        ctx.current.push(AirInstruction::Call {
            target: Some(self.fresh_reg()),
            fn_name: "__arca_try_push".to_string(),
            args: vec![AirValue::ConstInt(handler_block.0 as i64), AirValue::Register(err_slot)],
        });
        let armed = self.fresh_reg();
        ctx.current.push(AirInstruction::Call {
            target: Some(armed),
            fn_name: "__arca_setjmp".to_string(),
            args: vec![],
        });
        // First evaluation takes the body; arriving here through `longjmp` takes the handler.
        ctx.set_terminator_and_switch(
            AirTerminator::CondBr {
                cond: AirValue::Register(armed),
                then_block: try_block,
                else_block: handler_block,
            },
            try_block,
        );

        let body_map = var_map.clone();
        ctx.try_depth += 1;
        for stmt in &body.statements { self.lower_stmt(stmt, ctx, var_map); }
        let body_val = body.final_expr
            .as_ref()
            .map(|fe| self.lower_expr(fe, ctx, var_map))
            .unwrap_or(AirValue::ConstInt(0));
        ctx.try_depth -= 1;
        ctx.current.push(AirInstruction::Store { ptr: result_slot, val: body_val });
        self.emit_try_pops(ctx, 1);
        ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), handler_block);
        *var_map = body_map;

        // Handler: entered only by a throw. Read the value, then pop the handler.
        let thrown = self.fresh_reg();
        ctx.current.push(AirInstruction::Call {
            target: Some(thrown),
            fn_name: "__arca_try_value".to_string(),
            args: vec![],
        });
        ctx.current.push(AirInstruction::Store { ptr: err_slot, val: AirValue::Register(thrown) });
        self.emit_try_pops(ctx, 1);

        if let Some(handler) = catch_body {
            let handler_map = var_map.clone();
            if let Some(name) = catch_var {
                let slot = self.fresh_reg();
                ctx.current.push(AirInstruction::Alloca { target: slot, ty: int64.clone() });
                var_map.insert(name.to_string(), slot);
                let value = self.fresh_reg();
                ctx.current.push(AirInstruction::Load { target: value, ptr: err_slot, ty: int64.clone() });
                ctx.current.push(AirInstruction::Store { ptr: slot, val: AirValue::Register(value) });
            }
            for stmt in &handler.statements { self.lower_stmt(stmt, ctx, var_map); }
            let handler_val = handler.final_expr
                .as_ref()
                .map(|fe| self.lower_expr(fe, ctx, var_map))
                .unwrap_or(AirValue::ConstInt(0));
            ctx.current.push(AirInstruction::Store { ptr: result_slot, val: handler_val });
            ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), merge_block);
            *var_map = handler_map;
        } else {
            // `try` without a handler: rethrow for an enclosing handler.
            let value = self.fresh_reg();
            ctx.current.push(AirInstruction::Load { target: value, ptr: err_slot, ty: int64.clone() });
            ctx.current.push(AirInstruction::Call {
                target: None,
                fn_name: "__arca_throw".to_string(),
                args: vec![AirValue::Register(value)],
            });
            ctx.set_terminator_and_switch(AirTerminator::Unreachable, merge_block);
        }

        let loaded = self.fresh_reg();
        ctx.current.push(AirInstruction::Load { target: loaded, ptr: result_slot, ty: int64 });
        AirValue::Register(loaded)
    }

    fn lower_spawn(&mut self, body: &HirBlock, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let wrapper_name = format!("__arca_spawn_wrapper_{}", self.spawn_counter);
        self.spawn_counter += 1;

        // Find captured variables used in spawn body
        let mut captured_var: Option<(String, AirValue)> = None;
        let mut exprs_to_check: Vec<&HirExpr> = Vec::new();
        for stmt in &body.statements {
            if let HirStmt::Expr(expr) = stmt {
                exprs_to_check.push(expr);
            }
        }
        if let Some(fe) = &body.final_expr {
            exprs_to_check.push(fe);
        }

        for expr in exprs_to_check {
            if let HirExpr::Call { callee, .. } = expr {
                if let HirExpr::Member { object, .. } = &**callee {
                    if let HirExpr::VarRef(vname) = &**object {
                        if var_map.contains_key(vname) && captured_var.is_none() {
                            let val = self.lower_expr(object, ctx, var_map);
                            captured_var = Some((vname.clone(), val));
                        }
                    }
                }
            }
        }

        let entry_id = self.fresh_block();
        let mut wrapper_ctx = LoweringCtx::new(entry_id);
        let mut wrapper_var_map = HashMap::new();

        let arg_val = if let Some((vname, val)) = captured_var {
            let p0 = self.fresh_reg();
            wrapper_ctx.param_regs.push(p0);
            wrapper_var_map.insert(vname, p0);
            val
        } else {
            AirValue::ConstInt(0)
        };

        for stmt in &body.statements {
            self.lower_stmt(stmt, &mut wrapper_ctx, &mut wrapper_var_map);
        }
        let ret_val = body.final_expr.as_ref()
            .map(|fe| self.lower_expr(fe, &mut wrapper_ctx, &mut wrapper_var_map))
            .unwrap_or(AirValue::ConstInt(0));

        let param_regs = wrapper_ctx.param_regs.clone();
        let blocks = wrapper_ctx.finish_all(AirTerminator::Ret(Some(ret_val)));
        let wrapper_fn = AirFunction {
            name: wrapper_name.clone(),
            params: vec![("arg".to_string(), Type::Primitive(PrimitiveType::I64))],
            param_registers: param_regs,
            return_type: Type::Primitive(PrimitiveType::Void),
            blocks,
            entry_block: entry_id,
        };
        self.extra_functions.insert(wrapper_name.clone(), wrapper_fn);

        let target = self.fresh_reg();
        ctx.current.push(AirInstruction::Call {
            target: Some(target),
            fn_name: "arca_scheduler_spawn".to_string(),
            args: vec![AirValue::ConstString(wrapper_name), arg_val],
        });
        AirValue::Register(target)
    }

    fn lower_if(&mut self, cond: &HirExpr, then_branch: &HirBlock, else_branch: Option<&HirExpr>,
                 ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let cond_val = self.lower_expr(cond, ctx, var_map);
        let result_slot = self.fresh_reg();
        ctx.current.push(AirInstruction::Alloca { target: result_slot, ty: Type::Primitive(PrimitiveType::I64) });
        let then_block = self.fresh_block();
        let else_block = self.fresh_block();
        let merge_block = self.fresh_block();
        ctx.set_terminator_and_switch(AirTerminator::CondBr { cond: cond_val, then_block, else_block }, then_block);

        let then_var_map = var_map.clone();
        for stmt in &then_branch.statements { self.lower_stmt(stmt, ctx, var_map); }
        let then_val = then_branch.final_expr.as_ref()
            .map(|fe| self.lower_expr(fe, ctx, var_map))
            .unwrap_or(AirValue::ConstInt(0));
        ctx.current.push(AirInstruction::Store { ptr: result_slot, val: then_val });
        ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), else_block);

        *var_map = then_var_map;
        if let Some(eb) = else_branch {
            match eb {
                HirExpr::Block(b) => {
                    for stmt in &b.statements { self.lower_stmt(stmt, ctx, var_map); }
                    let else_val = b.final_expr.as_ref()
                        .map(|fe| self.lower_expr(fe, ctx, var_map))
                        .unwrap_or(AirValue::ConstInt(0));
                    ctx.current.push(AirInstruction::Store { ptr: result_slot, val: else_val });
                }
                _ => {
                    let else_val = self.lower_expr(eb, ctx, var_map);
                    ctx.current.push(AirInstruction::Store { ptr: result_slot, val: else_val });
                }
            }
        } else {
            ctx.current.push(AirInstruction::Store { ptr: result_slot, val: AirValue::ConstInt(0) });
        }
        ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), merge_block);
        let loaded = self.fresh_reg();
        ctx.current.push(AirInstruction::Load { target: loaded, ptr: result_slot, ty: Type::Primitive(PrimitiveType::I64) });
        AirValue::Register(loaded)
    }

    fn lower_match(&mut self, value: &HirExpr, arms: &[HirMatchArm],
                    ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let match_val = self.lower_expr(value, ctx, var_map);
        let result_slot = self.fresh_reg();
        ctx.current.push(AirInstruction::Alloca { target: result_slot, ty: Type::Primitive(PrimitiveType::I64) });
        let merge_block = self.fresh_block();

        if arms.is_empty() {
            ctx.current.push(AirInstruction::Store { ptr: result_slot, val: AirValue::ConstInt(0) });
            ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), merge_block);
        } else {
            for (i, arm) in arms.iter().enumerate() {
                let body_block = self.fresh_block();
                let next_test_block = if i + 1 < arms.len() { self.fresh_block() } else { merge_block };

                match &arm.pattern {
                    Pattern::Literal(lit) => {
                        let lit_val = match lit {
                            LiteralKind::Int(n) => AirValue::ConstInt(*n),
                            LiteralKind::Bool(b) => AirValue::ConstBool(*b),
                            LiteralKind::String(s) => AirValue::ConstString(s.clone()),
                            _ => AirValue::ConstInt(0),
                        };
                        let cmp_reg = self.fresh_reg();
                        ctx.current.push(AirInstruction::Binary {
                            target: cmp_reg,
                            op: arca_ast::BinaryOp::Equal,
                            left: match_val.clone(),
                            right: lit_val,
                        });
                        ctx.set_terminator_and_switch(
                            AirTerminator::CondBr {
                                cond: AirValue::Register(cmp_reg),
                                then_block: body_block,
                                else_block: next_test_block,
                            },
                            body_block,
                        );
                    }
                    Pattern::Variant { enum_name, variant, inner } => {
                        let tag = if let Some(ename) = enum_name {
                            self.enum_map.get(ename).and_then(|vmap| vmap.get(variant)).copied()
                        } else {
                            self.enum_map.values().find_map(|vmap| vmap.get(variant).copied())
                        }.unwrap_or(0);
                        let has_payload = !inner.is_empty();
                        let cmp_reg = self.fresh_reg();
                        if has_payload {
                            // Payload variants use pointer comparison (0 = None, non-zero = Some)
                            if tag == 0 {
                                // Some/Ok: non-zero pointer means matches
                                ctx.current.push(AirInstruction::Binary {
                                    target: cmp_reg,
                                    op: arca_ast::BinaryOp::NotEqual,
                                    left: match_val.clone(),
                                    right: AirValue::ConstInt(0),
                                });
                            } else {
                                // Non-Some with payload: should not happen in 2-variant payload enums
                                ctx.current.push(AirInstruction::Binary {
                                    target: cmp_reg,
                                    op: arca_ast::BinaryOp::Equal,
                                    left: match_val.clone(),
                                    right: AirValue::ConstInt(0),
                                });
                            }
                        } else {
                            ctx.current.push(AirInstruction::Binary {
                                target: cmp_reg,
                                op: arca_ast::BinaryOp::Equal,
                                left: match_val.clone(),
                                right: AirValue::ConstInt(tag),
                            });
                        }
                        ctx.set_terminator_and_switch(
                            AirTerminator::CondBr {
                                cond: AirValue::Register(cmp_reg),
                                then_block: body_block,
                                else_block: next_test_block,
                            },
                            body_block,
                        );
                        // Extract payload from result struct for inner patterns
                        for pat in inner {
                            if let Pattern::Identifier(pname) = pat {
                                if pname != "_" {
                                    let unwrap_target = self.fresh_reg();
                                    ctx.current.push(AirInstruction::Call {
                                        target: Some(unwrap_target),
                                        fn_name: "arca_result_unwrap".to_string(),
                                        args: vec![match_val.clone()],
                                    });
                                    let ptr_reg = self.fresh_reg();
                                    ctx.current.push(AirInstruction::Alloca { target: ptr_reg, ty: Type::Primitive(PrimitiveType::I64) });
                                    ctx.current.push(AirInstruction::Store { ptr: ptr_reg, val: AirValue::Register(unwrap_target) });
                                    var_map.insert(pname.clone(), ptr_reg);
                                }
                            }
                        }
                    }
                    Pattern::Identifier(name) if name != "_" => {
                        let enum_tag = self.enum_map.values().find_map(|vmap| vmap.get(name).copied());
                        if let Some(tag) = enum_tag {
                            let cmp_reg = self.fresh_reg();
                            ctx.current.push(AirInstruction::Binary {
                                target: cmp_reg,
                                op: arca_ast::BinaryOp::Equal,
                                left: match_val.clone(),
                                right: AirValue::ConstInt(tag),
                            });
                            ctx.set_terminator_and_switch(
                                AirTerminator::CondBr {
                                    cond: AirValue::Register(cmp_reg),
                                    then_block: body_block,
                                    else_block: next_test_block,
                                },
                                body_block,
                            );
                        } else {
                            let ptr_reg = self.fresh_reg();
                            ctx.current.push(AirInstruction::Alloca { target: ptr_reg, ty: Type::Primitive(PrimitiveType::I64) });
                            ctx.current.push(AirInstruction::Store { ptr: ptr_reg, val: match_val.clone() });
                            var_map.insert(name.clone(), ptr_reg);
                            ctx.set_terminator_and_switch(AirTerminator::Br(body_block), body_block);
                        }
                    }
                    _ => {
                        ctx.set_terminator_and_switch(AirTerminator::Br(body_block), body_block);
                    }
                }

                let arm_val = self.lower_expr(&arm.body, ctx, var_map);
                ctx.current.push(AirInstruction::Store { ptr: result_slot, val: arm_val });
                ctx.set_terminator_and_switch(AirTerminator::Br(merge_block), next_test_block);
            }
        }
        let loaded = self.fresh_reg();
        ctx.current.push(AirInstruction::Load { target: loaded, ptr: result_slot, ty: Type::Primitive(PrimitiveType::I64) });
        AirValue::Register(loaded)
    }

    /// Normalize method calls to well-known runtime function names.
    /// Maps x.to_string() → __arca_int_to_str(x), req.path.starts_with(p) → __arca_starts_with(req.path, p), etc.
    fn normalize_call(&mut self, callee_name: &str, method_obj: Option<AirValue>, args: &[AirValue]) -> (String, Vec<AirValue>) {
        // Helper to check if callee matches a method name (with or without object prefix)
        let is_method = |name: &str| -> bool {
            callee_name == name || callee_name.ends_with(&format!(".{}", name))
        };
        let with_obj = |args2: &[AirValue], obj_ref: &Option<AirValue>| -> Vec<AirValue> {
            let mut v = Vec::new();
            if let Some(ref obj) = *obj_ref { v.push(obj.clone()); }
            v.extend_from_slice(args2);
            v
        };

        if is_method("to_string") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_int_to_str".to_string(), new_args);
        }
        if is_method("starts_with") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_starts_with".to_string(), new_args);
        }
        if is_method("parse_int") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_parse_int".to_string(), new_args);
        }
        if is_method("rfind") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_rfind".to_string(), new_args);
        }
        if is_method("slice") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_slice".to_string(), new_args);
        }
        if is_method("trim") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_trim".to_string(), new_args);
        }
        if is_method("contains") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_contains".to_string(), new_args);
        }
        if is_method("ends_with") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_ends_with".to_string(), new_args);
        }

        // ===== PATCH 1: std/string methods =====
        if is_method("len") && !callee_name.contains("Vec.") && !callee_name.contains("File.") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("arca_str_len".to_string(), new_args);
        }
        if is_method("is_empty") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_is_empty".to_string(), new_args);
        }
        if is_method("at") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_at".to_string(), new_args);
        }
        if is_method("to_i32") || is_method("to_i64") {
            // same as parse_int
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_parse_int".to_string(), new_args);
        }
        if is_method("split") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_split".to_string(), new_args);
        }
        if is_method("lines") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_lines".to_string(), new_args);
        }
        if is_method("find") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_find".to_string(), new_args);
        }
        if is_method("lower") || is_method("to_lower") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_lower".to_string(), new_args);
        }
        if is_method("upper") || is_method("to_upper") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_upper".to_string(), new_args);
        }
        if is_method("repeat") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_repeat".to_string(), new_args);
        }
        if is_method("count") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_str_count".to_string(), new_args);
        }

        // ===== Vec namespace API (for raw handles) — must come before is_method("push") etc =====
        if callee_name == "Vec.get" { return ("arca_vec_get".to_string(), args.to_vec()); }
        if callee_name == "Vec.len" { return ("arca_vec_len".to_string(), args.to_vec()); }
        if callee_name == "Vec.push" { return ("arca_vec_push".to_string(), args.to_vec()); }

        // ===== Future namespace API =====
        if callee_name == "Future.create" { return ("arca_future_create".to_string(), args.to_vec()); }
        if callee_name == "Future.complete" { return ("arca_future_complete".to_string(), args.to_vec()); }
        if callee_name == "Future.wait" { return ("arca_future_await".to_string(), args.to_vec()); }

        // ===== PATCH 2: std/collections methods =====
        // Vec methods: vec.val -> arca_vec_func(vec.handle, ...)
        // But the method_obj is the Vec STRUCT, not the handle.
        // These are handled in the backend's emit_air_call by extracting the handle.
        if is_method("push") { return ("vec_push_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("pop") && !callee_name.contains("Vec.") { return ("vec_pop_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("get") && !callee_name.contains("Vec.") && !callee_name.contains("Router.") && !callee_name.contains("env_get")
            { return ("vec_get_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("insert") { return ("vec_insert_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("remove") && !callee_name.contains("File.") { return ("vec_remove_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("clear") { return ("vec_clear_m".to_string(), with_obj(args, &method_obj)); }
        // Map methods
        if is_method("set") { return ("map_set_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("has") { return ("map_has_m".to_string(), with_obj(args, &method_obj)); }
        // Set methods
        if is_method("insert") { return ("set_insert_m".to_string(), with_obj(args, &method_obj)); }

        // ===== PATCH 7: std/json methods =====
        if is_method("parse") { return ("arca_json_parse".to_string(), with_obj(args, &method_obj)); }
        if is_method("stringify") { return ("json_stringify".to_string(), with_obj(args, &method_obj)); }

        // ===== PATCH 8: std/http methods =====
        // Router methods
        if is_method("post") { return ("router_post_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("get") && !callee_name.contains("env_get")
            { return ("router_get_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("put") && !callee_name.contains("env_get")
            { return ("router_put_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("delete") { return ("router_delete_m".to_string(), with_obj(args, &method_obj)); }

        // ===== PATCH 10-13: std/time, std/process, std/env, std/os methods =====
        if is_method("now") { return ("arca_time_ns".to_string(), vec![]); }
        if is_method("pid") { return ("arca_process_pid".to_string(), with_obj(args, &method_obj)); }
        if is_method("cwd") { return ("current_dir".to_string(), with_obj(args, &method_obj)); }
        if is_method("home") { return ("arca_env_get".to_string(), vec![AirValue::ConstString("HOME".to_string())]); }
        if is_method("arch") { return ("arch".to_string(), with_obj(args, &method_obj)); }
        if is_method("cpu_count") { return ("cpu_count".to_string(), with_obj(args, &method_obj)); }
        if is_method("hostname") { return ("__arca_hostname".to_string(), with_obj(args, &method_obj)); }
        if is_method("username") { return ("__arca_username".to_string(), with_obj(args, &method_obj)); }

        // ===== PATCH 7: std/json method mappings =====
        if is_method("value") { return ("arca_json_parse".to_string(), with_obj(args, &method_obj)); }
        if is_method("pretty") { return ("json_stringify".to_string(), with_obj(args, &method_obj)); }

        // ===== Namespaced API mappings (File, Path, Result) =====
        if callee_name == "File.read" { return ("file_read".to_string(), args.to_vec()); }
        if callee_name == "File.write" { return ("file_write".to_string(), args.to_vec()); }
        if callee_name == "File.copy" { return ("file_copy".to_string(), args.to_vec()); }
        if callee_name == "File.exists" { return ("file_exists".to_string(), args.to_vec()); }
        if callee_name == "File.remove" { return ("file_remove".to_string(), args.to_vec()); }
        if callee_name == "File.mkdir" { return ("file_mkdir".to_string(), args.to_vec()); }
        if callee_name == "File.rename" { return ("file_rename".to_string(), args.to_vec()); }
        if callee_name == "File.append" { return ("file_append".to_string(), args.to_vec()); }
        if callee_name == "File.metadata" { return ("fs_metadata".to_string(), args.to_vec()); }

        if callee_name == "Path.join" { return ("path_join".to_string(), args.to_vec()); }
        if callee_name == "Path.parent" { return ("path_parent".to_string(), args.to_vec()); }
        if callee_name == "Path.filename" { return ("path_filename".to_string(), args.to_vec()); }
        if callee_name == "Path.extension" { return ("path_extension".to_string(), args.to_vec()); }

        if callee_name == "Result.ok" { return ("arca_result_ok".to_string(), args.to_vec()); }
        if callee_name == "Result.err" { return ("arca_result_err".to_string(), args.to_vec()); }
        if callee_name == "Result.is_ok" { return ("arca_result_is_ok".to_string(), args.to_vec()); }
        if callee_name == "Result.unwrap" { return ("arca_result_unwrap".to_string(), args.to_vec()); }
        if callee_name == "Option.is_some" { return ("arca_option_is_some".to_string(), args.to_vec()); }
        if callee_name == "Option.unwrap" { return ("arca_result_unwrap".to_string(), args.to_vec()); }

        // ===== Assertion API (expect, to_be, to_equal, to_throw) =====
        if is_method("to_be") || is_method("to_equal") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("__arca_assert_eq".to_string(), new_args);
        }
        if is_method("to_throw") {
            return ("__arca_assert_throw".to_string(), with_obj(args, &method_obj));
        }
        if is_method("to_match_snapshot") {
            return ("__arca_match_snapshot".to_string(), with_obj(args, &method_obj));
        }

        // ===== Vec namespace API (for raw handles) =====

        if callee_name == "Channel.new" {
            return ("arca_channel_create".to_string(), args.to_vec());
        }
        if is_method("send") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("arca_channel_send".to_string(), new_args);
        }
        if is_method("recv") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return ("arca_channel_recv".to_string(), new_args);
        }
        if callee_name == "Ok" {
            return ("arca_result_ok".to_string(), args.to_vec());
        }
        if callee_name == "Err" {
            return ("arca_result_err".to_string(), args.to_vec());
        }
        if callee_name == "Some" {
            return ("arca_option_some".to_string(), args.to_vec());
        }
        // Enum variant construction: EnumName.Variant(payload)
        if let Some(dot) = callee_name.rfind('.') {
            let enum_name = &callee_name[..dot];
            let variant = &callee_name[dot + 1..];
            if let Some(vmap) = self.enum_map.get(enum_name) {
                if let Some(&tag) = vmap.get(variant) {
                    if !args.is_empty() {
                        return ("arca_result_ok".to_string(), args.to_vec());
                    } else {
                        return ("__enum_tag".to_string(), vec![AirValue::ConstInt(tag)]);
                    }
                }
            }
        }
        if callee_name.ends_with("elapsed_ms") || callee_name.ends_with("elapsed_ns") {
            let mut new_args = Vec::new();
            if let Some(obj) = method_obj { new_args.push(obj); }
            new_args.extend_from_slice(args);
            return (callee_name.to_string(), new_args);
        }
        let mut final_args = Vec::new();
        if let Some(obj) = method_obj {
            final_args.push(obj);
        }
        final_args.extend_from_slice(args);
        (callee_name.to_string(), final_args)
    }

    fn lower_for_loop(&mut self, init: Option<&HirStmt>, cond: Option<&HirExpr>, update: Option<&HirStmt>,
                       body: &HirBlock, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let header_block = self.fresh_block();
        let _cond_block = self.fresh_block();
        let body_block = self.fresh_block();
        let update_block = self.fresh_block();
        let exit_block = self.fresh_block();

        // Init
        if let Some(init_stmt) = init {
            self.lower_stmt(init_stmt, ctx, var_map);
        }
        ctx.set_terminator_and_switch(AirTerminator::Br(header_block), header_block);

        // Header: cond check
        let cond_val = if let Some(c) = cond {
            self.lower_expr(c, ctx, var_map)
        } else {
            AirValue::ConstBool(true)
        };
        ctx.set_terminator_and_switch(
            AirTerminator::CondBr { cond: cond_val, then_block: body_block, else_block: exit_block },
            body_block,
        );

        // Body
        ctx.push_loop(update_block, exit_block);
        let body_var_map = var_map.clone();
        for stmt in &body.statements { self.lower_stmt(stmt, ctx, var_map); }
        if let Some(ref fe) = body.final_expr { self.lower_expr(fe, ctx, var_map); }
        ctx.set_terminator_and_switch(AirTerminator::Br(update_block), update_block);

        // Update
        if let Some(u) = update { self.lower_stmt(u, ctx, var_map); }
        ctx.set_terminator_and_switch(AirTerminator::Br(header_block), exit_block);
        ctx.pop_loop();
        *var_map = body_var_map;
        AirValue::ConstInt(0)
    }

    fn lower_for_in(&mut self, index_var: &Option<String>, item_var: &str, iterable: &HirExpr,
                     body: &HirBlock, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let _iter_val = self.lower_expr(iterable, ctx, var_map);
        let _header_block = self.fresh_block();
        let _body_block = self.fresh_block();
        let _exit_block = self.fresh_block();

        let _idx_ptr = self.fresh_reg();
        ctx.current.push(AirInstruction::Alloca { target: _idx_ptr, ty: Type::Primitive(PrimitiveType::I64) });
        ctx.current.push(AirInstruction::Call {
            target: Some(_idx_ptr),
            fn_name: "__arca_for_in_iter".to_string(),
            args: vec![],
        });

        let item_ptr = self.fresh_reg();
        ctx.current.push(AirInstruction::Alloca { target: item_ptr, ty: Type::Primitive(PrimitiveType::I64) });
        var_map.insert(item_var.to_string(), item_ptr);

        if let Some(idx_var) = index_var {
            let idx_ptr = self.fresh_reg();
            ctx.current.push(AirInstruction::Alloca { target: idx_ptr, ty: Type::Primitive(PrimitiveType::I64) });
            var_map.insert(idx_var.clone(), idx_ptr);
        }

        for stmt in &body.statements { self.lower_stmt(stmt, ctx, var_map); }
        if let Some(ref fe) = body.final_expr { self.lower_expr(fe, ctx, var_map); }
        AirValue::ConstInt(0)
    }

    fn lower_loop(&mut self, body: &HirBlock, ctx: &mut LoweringCtx, var_map: &mut HashMap<String, RegisterId>) -> AirValue {
        let header_block = self.fresh_block();
        let body_block = self.fresh_block();
        let exit_block = self.fresh_block();

        ctx.push_loop(header_block, exit_block);
        ctx.set_terminator_and_switch(AirTerminator::Br(header_block), header_block);
        ctx.set_terminator_and_switch(
            AirTerminator::CondBr { cond: AirValue::ConstBool(true), then_block: body_block, else_block: exit_block },
            body_block,
        );

        let body_var_map = var_map.clone();
        for stmt in &body.statements { self.lower_stmt(stmt, ctx, var_map); }
        if let Some(ref fe) = body.final_expr { self.lower_expr(fe, ctx, var_map); }
        ctx.set_terminator_and_switch(AirTerminator::Br(header_block), exit_block);
        ctx.pop_loop();
        *var_map = body_var_map;
        AirValue::ConstInt(0)
    }
}

/// The checker's `Type` of a written type annotation.
pub fn annotation_to_type(ann: &arca_ast::TypeAnnotation) -> Type {
    hir_type_to_air_type(ann)
}

fn hir_type_to_air_type(ann: &arca_ast::TypeAnnotation) -> Type {
    match ann {
        arca_ast::TypeAnnotation::Named(name) => match name.as_str() {
            "i8" => Type::Primitive(PrimitiveType::I8),
            "i16" => Type::Primitive(PrimitiveType::I16),
            "i32" => Type::Primitive(PrimitiveType::I32),
            "i64" | "int" => Type::Primitive(PrimitiveType::I64),
            "u8" => Type::Primitive(PrimitiveType::U8),
            "u16" => Type::Primitive(PrimitiveType::U16),
            "u32" => Type::Primitive(PrimitiveType::U32),
            "u64" => Type::Primitive(PrimitiveType::U64),
            "f32" => Type::Primitive(PrimitiveType::F32),
            "f64" => Type::Primitive(PrimitiveType::F64),
            "bool" => Type::Primitive(PrimitiveType::Bool),
            "string" => Type::Primitive(PrimitiveType::String),
            "void" => Type::Primitive(PrimitiveType::Void),
            custom => Type::Struct {
                name: custom.to_string(),
                fields: std::collections::HashMap::new(),
                methods: std::collections::HashMap::new(),
            },
        },
        arca_ast::TypeAnnotation::Ref { inner } | arca_ast::TypeAnnotation::Ptr { inner } => {
            Type::Reference { inner: Box::new(hir_type_to_air_type(inner)), is_mut: false }
        }
        arca_ast::TypeAnnotation::ErrorUnion { ok, err } => {
            Type::ErrorUnion(vec![hir_type_to_air_type(ok), hir_type_to_air_type(err)])
        }
        arca_ast::TypeAnnotation::Dyn(inner) => {
            Type::Reference { inner: Box::new(hir_type_to_air_type(inner)), is_mut: false }
        }
        _ => Type::Primitive(PrimitiveType::I64),
    }
}
