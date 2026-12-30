//! HIR-to-SSA AIR lowering engine.

mod calls;
mod control;
mod ctx;
mod expr;
mod match_lower;
mod template;
mod types;

use ctx::LoweringCtx;
pub use types::annotation_to_type;
pub(crate) use types::{enum_payload_slot, hir_type_to_air_type, infer_binary_air_type};

use crate::nodes::*;
use arca_ast::TypeAnnotation;
use arca_hir::*;
use arca_typechecker::{PrimitiveType, Type};
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
pub(crate) struct FnSig {
    pub(crate) params: Vec<TypeAnnotation>,
    pub(crate) ret: Option<TypeAnnotation>,
}

pub struct AirBuilder {
    next_reg: u32,
    next_block: u32,
    pub(crate) known_struct_vars: HashMap<String, String>,
    pub(crate) enum_map: HashMap<String, HashMap<String, i64>>,
    pub(crate) enum_payloads: HashMap<String, HashMap<String, TypeAnnotation>>,
    pub(crate) extra_functions: HashMap<String, AirFunction>,
    pub(crate) spawn_counter: u32,
    pub(crate) fn_sigs: HashMap<String, FnSig>,
    pub(crate) consts: HashMap<String, HirConst>,
    pub(crate) extern_sigs: HashMap<String, Option<TypeAnnotation>>,
    pub(crate) struct_names: HashSet<String>,
    pub(crate) struct_fields: HashMap<(String, String), String>,
    pub(crate) struct_field_types: HashMap<(String, String), Type>,
    pub(crate) struct_field_order: HashMap<String, Vec<String>>,
    pub(crate) param_structs: HashMap<String, String>,
    pub(crate) current_struct: Option<String>,
    pub(crate) current_ret_ann: Option<TypeAnnotation>,
}

impl AirBuilder {
    pub fn new() -> Self {
        Self {
            next_reg: 0, next_block: 0,
            known_struct_vars: HashMap::new(), enum_map: HashMap::new(), enum_payloads: HashMap::new(),
            extra_functions: HashMap::new(), spawn_counter: 0,
            fn_sigs: HashMap::new(), consts: HashMap::new(), extern_sigs: HashMap::new(),
            struct_names: HashSet::new(), struct_fields: HashMap::new(),
            struct_field_types: HashMap::new(), struct_field_order: HashMap::new(),
            param_structs: HashMap::new(),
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
        self.struct_field_types.clear();
        self.struct_field_order.clear();
        for (name, f) in &hir.functions {
            let params = f.params.iter().map(|p| p.type_ann.clone()).collect();
            self.fn_sigs.insert(name.clone(), FnSig { params, ret: f.return_type.clone() });
        }
        for sname in hir.structs.keys() {
            self.struct_names.insert(sname.clone());
        }
        for (sname, s) in &hir.structs {
            let order: Vec<String> = s.fields.iter().map(|f| f.name.clone()).collect();
            self.struct_field_order.insert(sname.clone(), order);
            for f in &s.fields {
                self.struct_field_types.insert(
                    (sname.clone(), f.name.clone()),
                    hir_type_to_air_type(&f.type_ann),
                );
                if let TypeAnnotation::Named(ft) = &f.type_ann {
                    if self.struct_names.contains(ft) {
                        self.struct_fields.insert((sname.clone(), f.name.clone()), ft.clone());
                    }
                }
            }
            for (mname, m) in &s.methods {
                let params = m.params.iter().map(|p| p.type_ann.clone()).collect();
                self.fn_sigs.insert(format!("{}.{}", sname, mname), FnSig { params, ret: m.return_type.clone() });
            }
        }
        self.extern_sigs.clear();
        for e in &hir.externs {
            self.extern_sigs.insert(e.name.clone(), e.return_type.clone());
        }
    }

    pub(crate) fn declared_return_type(&self, name: &str) -> Option<Type> {
        if let Some(ann) = self.fn_sigs.get(name).and_then(|s| s.ret.as_ref())
            .or_else(|| self.extern_sigs.get(name).and_then(|r| r.as_ref()))
        {
            return Some(hir_type_to_air_type(ann));
        }
        match name {
            "__arca_int_to_str" | "__arca_to_string" | "__arca_f64_to_str" | "__arca_bool_to_str"
            | "f64_to_str" | "arca_strcat" | "arca_int_to_str" | "arca_str_slice"
            | "__arca_str_slice" | "__arca_str_trim" => Some(Type::Primitive(PrimitiveType::String)),
            "__arca_i64_to_f64" | "to_f64" | "parse_f64"
            | "f_sin" | "f_cos" | "f_tan" | "f_asin" | "f_acos" | "f_atan2" | "f_sqrt" | "f_pow"
            | "f_floor" | "f_ceil" | "f_round" | "f_abs" | "f_exp" | "f_log"
            | "f_min" | "f_max" | "f_clamp"
            | "arca_mem_load_f32" | "arca_mem_load_f64" => Some(Type::Primitive(PrimitiveType::F64)),
            "__arca_f64_to_i64" | "to_i64"
            | "arca_alloc" | "arca_arena_mark" | "arca_mem_heap_ptr"
            | "arca_mem_load_i32" | "arca_mem_load_u32" | "arca_mem_load_u8"
            | "arca_f32_bits" => Some(Type::Primitive(PrimitiveType::I64)),
            _ => None,
        }
    }

    fn slot_type(&self, ann: Option<&TypeAnnotation>, init: Option<&HirExpr>, lowered: Option<&AirValue>, ctx: &LoweringCtx) -> Type {
        if let Some(a) = ann {
            return hir_type_to_air_type(a);
        }
        let from_value = |v: &AirValue| match v {
            AirValue::ConstString(_) => Some(Type::Primitive(PrimitiveType::String)),
            AirValue::ConstFloat(_) => Some(Type::Primitive(PrimitiveType::F64)),
            AirValue::ConstBool(_) => Some(Type::Primitive(PrimitiveType::Bool)),
            AirValue::FnRef(name) => self.fn_sigs.get(name).map(|sig| {
                let params = sig.params.iter().map(hir_type_to_air_type).collect();
                let ret = sig.ret.as_ref().map(hir_type_to_air_type)
                    .unwrap_or(Type::Primitive(PrimitiveType::Void));
                Type::Fn(arca_typechecker::FnType { params, return_type: Box::new(ret) })
            }),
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
        self.enum_payloads = hir.enum_payloads.clone();
        self.consts = hir.consts.clone();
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
            let pty = hir_type_to_air_type(&param.type_ann);
            ctx.reg_types.insert(reg, pty.clone());
            ctx.slot_types.insert(reg, pty);
            if let TypeAnnotation::Named(t) = &param.type_ann {
                if self.struct_names.contains(t) {
                    self.param_structs.insert(param.name.clone(), t.clone());
                    ctx.reg_structs.insert(reg, t.clone());
                }
            }
        }

        for stmt in &hir_fn.body.statements {
            self.lower_stmt(stmt, &mut ctx, &mut var_map);
        }
        let ret_val = hir_fn.body.final_expr.as_ref().map(|e| self.lower_expr(e, &mut ctx, &mut var_map));
        let final_moved = match &hir_fn.body.final_expr {
            Some(fe) => match &**fe {
                HirExpr::VarRef(v) => Some(v.as_str()),
                _ => None,
            },
            None => None,
        };
        let defers = std::mem::take(&mut ctx.defer_stack);
        for d in defers.into_iter().rev() {
            self.lower_expr(&d, &mut ctx, &mut var_map);
        }
        self.emit_raii_drops(&mut ctx, final_moved);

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
                    // Arca v2 Automatic RAII: if this local holds a struct implementing `drop(self)`,
                    // register it for automatic deterministic cleanup at scope exit!
                    if let Some(sname) = self.known_struct_vars.get(name).cloned() {
                        if self.fn_sigs.contains_key(&format!("{}.drop", sname)) {
                            ctx.moved_vars.remove(name);
                            ctx.owned_drops.push((name.clone(), sname, ptr_reg));
                        }
                    }
                }
            }
            HirStmt::Return(opt_expr) => {
                let skip_var = opt_expr.as_ref().and_then(|e| match e {
                    HirExpr::VarRef(v) => Some(v.clone()),
                    _ => None,
                });
                let ret_val = opt_expr.as_ref().map(|e| self.lower_expr(e, ctx, var_map));
                self.emit_try_pops(ctx, ctx.try_depth);
                let defers = ctx.defer_stack.clone();
                for d in defers.into_iter().rev() {
                    self.lower_expr(&d, ctx, var_map);
                }
                self.emit_raii_drops(ctx, skip_var.as_deref());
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
                let (init_ty, mut init_sname) = self.value_type_and_struct(&init_val, ctx);
                if init_sname.is_none() {
                    if let Some(Type::Struct { name, .. }) = &init_ty {
                        init_sname = Some(name.clone());
                    }
                }
                let obj_reg = match init_val {
                    AirValue::Register(r) => r,
                    other => {
                        let tmp = self.fresh_reg();
                        let sty = init_ty.unwrap_or(Type::Primitive(PrimitiveType::I64));
                        ctx.current.push(AirInstruction::Alloca { target: tmp, ty: sty.clone() });
                        ctx.slot_types.insert(tmp, sty);
                        ctx.current.push(AirInstruction::Store { ptr: tmp, val: other });
                        tmp
                    }
                };
                for fname in fields {
                    let fty = init_sname
                        .as_ref()
                        .and_then(|sn| self.struct_field_types.get(&(sn.clone(), fname.clone())).cloned())
                        .unwrap_or(Type::Primitive(PrimitiveType::I64));
                    let loaded = self.fresh_reg();
                    ctx.current.push(AirInstruction::FieldLoad {
                        target: loaded,
                        object: obj_reg,
                        field: fname.clone(),
                    });
                    ctx.reg_types.insert(loaded, fty.clone());
                    let ptr_reg = self.fresh_reg();
                    ctx.current.push(AirInstruction::Alloca { target: ptr_reg, ty: fty.clone() });
                    ctx.slot_types.insert(ptr_reg, fty.clone());
                    if let Some(sn) = &init_sname {
                        if let Some(sub_s) = self.struct_fields.get(&(sn.clone(), fname.clone())).cloned() {
                            self.known_struct_vars.insert(fname.clone(), sub_s.clone());
                            ctx.reg_structs.insert(loaded, sub_s);
                        }
                    }
                    var_map.insert(fname.clone(), ptr_reg);
                    ctx.current.push(AirInstruction::Store { ptr: ptr_reg, val: AirValue::Register(loaded) });
                }
            }
            HirStmt::ArrayDestructure { names, init } => {
                let init_val = self.lower_expr(init, ctx, var_map);
                let (init_ty, mut init_sname) = self.value_type_and_struct(&init_val, ctx);
                if init_sname.is_none() {
                    if let Some(Type::Struct { name, .. }) = &init_ty {
                        init_sname = Some(name.clone());
                    }
                }
                let obj_reg = match init_val {
                    AirValue::Register(r) => r,
                    other => {
                        let tmp = self.fresh_reg();
                        let sty = init_ty.unwrap_or(Type::Primitive(PrimitiveType::I64));
                        ctx.current.push(AirInstruction::Alloca { target: tmp, ty: sty.clone() });
                        ctx.slot_types.insert(tmp, sty);
                        ctx.current.push(AirInstruction::Store { ptr: tmp, val: other });
                        tmp
                    }
                };
                let order = init_sname
                    .as_ref()
                    .and_then(|sn| self.struct_field_order.get(sn).cloned())
                    .unwrap_or_default();
                for (idx, vname) in names.iter().enumerate() {
                    if let Some(fname) = order.get(idx) {
                        let fty = init_sname
                            .as_ref()
                            .and_then(|sn| self.struct_field_types.get(&(sn.clone(), fname.clone())).cloned())
                            .unwrap_or(Type::Primitive(PrimitiveType::I64));
                        let loaded = self.fresh_reg();
                        ctx.current.push(AirInstruction::FieldLoad {
                            target: loaded,
                            object: obj_reg,
                            field: fname.clone(),
                        });
                        ctx.reg_types.insert(loaded, fty.clone());
                        let ptr_reg = self.fresh_reg();
                        ctx.current.push(AirInstruction::Alloca { target: ptr_reg, ty: fty.clone() });
                        ctx.slot_types.insert(ptr_reg, fty.clone());
                        if let Some(sn) = &init_sname {
                            if let Some(sub_s) = self.struct_fields.get(&(sn.clone(), fname.clone())).cloned() {
                                self.known_struct_vars.insert(vname.clone(), sub_s.clone());
                                ctx.reg_structs.insert(loaded, sub_s);
                            }
                        }
                        var_map.insert(vname.clone(), ptr_reg);
                        ctx.current.push(AirInstruction::Store { ptr: ptr_reg, val: AirValue::Register(loaded) });
                    }
                }
            }
            HirStmt::Assign { target, value } => {
                if let HirExpr::VarRef(src) = &**value {
                    ctx.moved_vars.insert(src.clone());
                }
                let val = self.lower_expr(value, ctx, var_map);
                if let AirValue::Register(r) = &val {
                    if let Some(sname) = ctx.reg_structs.get(r) {
                        self.known_struct_vars.insert(target.clone(), sname.clone());
                    }
                }
                if let Some(&reg) = var_map.get(target) {
                    ctx.current.push(AirInstruction::Store { ptr: reg, val });
                } else if let Some((obj_name, field_name)) = target.split_once('.') {
                    if let Some(&reg) = var_map.get(obj_name) {
                        ctx.current.push(AirInstruction::FieldStore {
                            object: reg,
                            field: field_name.to_string(),
                            val,
                        });
                    }
                }
            }
        }
    }

    pub(crate) fn drain_scope_drops(&mut self, base: usize, ctx: &mut LoweringCtx) {
        while ctx.owned_drops.len() > base {
            if let Some((vname, sname, ptr_reg)) = ctx.owned_drops.pop() {
                if ctx.moved_vars.contains(&vname) {
                    continue;
                }
                let drop_fn = format!("{}.drop", sname);
                if !self.fn_sigs.contains_key(&drop_fn) {
                    continue;
                }
                let ty = ctx
                    .slot_types
                    .get(&ptr_reg)
                    .cloned()
                    .unwrap_or(Type::Struct {
                        name: sname.clone(),
                        fields: HashMap::new(),
                        methods: HashMap::new(),
                    });
                let loaded = self.fresh_reg();
                ctx.current.push(AirInstruction::Load { target: loaded, ptr: ptr_reg, ty });
                ctx.reg_structs.insert(loaded, sname);
                let _ = self.emit_user_call(&drop_fn, vec![AirValue::Register(loaded)], ctx);
            }
        }
    }

    pub(crate) fn emit_raii_drops(&mut self, ctx: &mut LoweringCtx, skip_var: Option<&str>) {
        let drops = ctx.owned_drops.clone();
        for (vname, sname, ptr_reg) in drops.into_iter().rev() {
            if Some(vname.as_str()) == skip_var || ctx.moved_vars.contains(&vname) {
                continue;
            }
            let drop_fn = format!("{}.drop", sname);
            if !self.fn_sigs.contains_key(&drop_fn) {
                continue;
            }
            let ty = ctx
                .slot_types
                .get(&ptr_reg)
                .cloned()
                .unwrap_or(Type::Struct {
                    name: sname.clone(),
                    fields: HashMap::new(),
                    methods: HashMap::new(),
                });
            let loaded = self.fresh_reg();
            ctx.current.push(AirInstruction::Load { target: loaded, ptr: ptr_reg, ty });
            ctx.reg_structs.insert(loaded, sname);
            let _ = self.emit_user_call(&drop_fn, vec![AirValue::Register(loaded)], ctx);
        }
    }
}
