//! Function and basic-block terminator emission for the C backend.

use super::is_string_value;
use crate::CodeGenerator;
use arca_air::{AirFunction, AirInstruction, AirTerminator, AirValue, BlockId, RegisterId};
use arca_typechecker::{PrimitiveType, Type};
use std::collections::{HashMap, HashSet};

impl CodeGenerator {
    pub(crate) fn emit_function(&mut self, name: &str, func: &AirFunction) {
        self.var_names.clear();
        self.var_types.clear();
        self.copy_sources.clear();
        self.struct_inits.clear();
        self.next_v = 0;
        self.next_block_label = 0;
        self.setjmp_regs.clear();
        self.return_type_is_void = matches!(&func.return_type, Type::Primitive(PrimitiveType::Void));
        self.return_type_is_error_union = matches!(&func.return_type, Type::ErrorUnion(_));
        self.return_type_is_string = matches!(&func.return_type, Type::Primitive(PrimitiveType::String));
        self.current_eu = if self.return_type_is_error_union {
            self.type_to_c(&func.return_type)
        } else {
            String::new()
        };

        let safe = name.replace('.', "_");
        let safe_name = if name == "main" {
            self.p("arca_main")
        } else if name.starts_with("__arca_") {
            safe
        } else {
            self.p(&safe)
        };
        let ret_c = self.type_to_c(&func.return_type);

        let mut param_reg_names: HashMap<RegisterId, String> = HashMap::new();
        for (i, (pname, _)) in func.params.iter().enumerate() {
            if i < func.param_registers.len() {
                let cname = super::sanitize_c_param(pname);
                param_reg_names.insert(func.param_registers[i], cname.clone());
                self.var_names.insert(func.param_registers[i], cname);
            }
        }

        // Functions using `setjmp` must mark locals volatile so values modified
        // before `longjmp` stay deterministic under optimization.
        let uses_try = func.blocks.iter().any(|b| {
            b.instructions
                .iter()
                .any(|i| matches!(i, AirInstruction::Call { fn_name, .. } if fn_name == "__arca_setjmp"))
        });
        let volatile_kw = |ty: &str| {
            if uses_try { format!("{} volatile", ty) } else { ty.to_string() }
        };

        let mut sig = format!("{} {}(", ret_c, safe_name);
        if func.params.is_empty() {
            sig.push_str("void");
        } else {
            for (i, (pname, pty)) in func.params.iter().enumerate() {
                if i > 0 {
                    sig.push_str(", ");
                }
                sig.push_str(&volatile_kw(&self.type_to_c(pty)));
                sig.push(' ');
                sig.push_str(&super::sanitize_c_param(pname));
            }
        }
        sig.push_str(") {\n");
        self.emit(&sig);
        self.indent += 1;

        for (reg, cname) in &param_reg_names {
            self.var_names.insert(*reg, cname.clone());
        }
        for (i, (_pname, pty)) in func.params.iter().enumerate() {
            if i < func.param_registers.len() {
                self.var_types.insert(func.param_registers[i], self.type_to_c(pty));
            }
        }

        let reg_decls = self.collect_local_decls(func, &param_reg_names);
        let slots: HashSet<RegisterId> = func
            .blocks
            .iter()
            .flat_map(|b| b.instructions.iter())
            .filter_map(|i| match i {
                AirInstruction::Alloca { target, .. } => Some(*target),
                _ => None,
            })
            .collect();
        for (reg, ctype) in &reg_decls {
            let final_ct = self.var_types.get(reg).cloned().unwrap_or_else(|| ctype.clone());
            let n = self.reg_name(*reg);
            let declared = if uses_try && slots.contains(reg) {
                volatile_kw(&final_ct)
            } else {
                final_ct.clone()
            };
            if self.is_aggregate_type(&final_ct) && !self.is_eu_type(&final_ct) {
                self.emit_ln(&format!("{} {} = {{0}};", declared, n));
            } else {
                self.emit_ln(&format!("{} {};", declared, n));
            }
            self.var_types.insert(*reg, final_ct);
        }

        for (target, src) in &self.copy_sources {
            if let AirValue::Register(r) = src {
                if let Some(t) = self.var_types.get(r) {
                    self.var_types.insert(*target, t.clone());
                }
            }
        }

        let mut block_labels: HashMap<BlockId, String> = HashMap::new();
        for b in &func.blocks {
            block_labels.insert(b.id, self.fresh_block_label());
        }
        for block in &func.blocks {
            if block.id != func.entry_block {
                if let Some(label) = block_labels.get(&block.id) {
                    self.emit_ln(&format!("{}: ;", label));
                }
            }
            for instr in &block.instructions {
                self.emit_air_instr(instr);
            }
            self.emit_air_terminator(&block.terminator, &block_labels, &ret_c);
        }

        self.indent -= 1;
        self.emit("}\n");
    }

    fn collect_local_decls(
        &mut self,
        func: &AirFunction,
        param_reg_names: &HashMap<RegisterId, String>,
    ) -> Vec<(RegisterId, String)> {
        let mut reg_decls: Vec<(RegisterId, String)> = Vec::new();
        for block in &func.blocks {
            let mut block_stores: HashMap<RegisterId, AirValue> = HashMap::new();
            for instr in &block.instructions {
                if let AirInstruction::FieldStore { object, .. } = instr {
                    block_stores.remove(object);
                }
                if let AirInstruction::Store { ptr, val } = instr {
                    block_stores.insert(*ptr, val.clone());
                    if is_string_value(val, &self.var_types) {
                        self.var_types.insert(*ptr, "const char*".to_string());
                    } else if let AirValue::Register(vr) = val {
                        if let Some(t) = self.var_types.get(vr).cloned() {
                            if self.is_aggregate_type(&t) {
                                self.var_types.insert(*ptr, t);
                            }
                        }
                    }
                }
                if let AirInstruction::Load { target, ptr, ty, .. } = instr {
                    let declared = self.type_to_c(ty);
                    if declared != "int64_t" {
                        self.var_types.insert(*ptr, declared.clone());
                        self.var_types.insert(*target, declared);
                    }
                    if let Some(src) = block_stores.get(ptr) {
                        if is_string_value(src, &self.var_types) {
                            self.var_types.insert(*target, "const char*".to_string());
                        }
                        self.copy_sources.insert(*target, src.clone());
                    } else if self.var_types.get(ptr).map(|t| t == "const char*").unwrap_or(false) {
                        self.var_types.insert(*target, "const char*".to_string());
                    }
                }
                if let AirInstruction::ClosureEnvUnpack { fields, .. } = instr {
                    for (r, _, fty) in fields {
                        if !param_reg_names.contains_key(r) && !reg_decls.iter().any(|(rr, _)| rr == r) {
                            let ct = self.type_to_c(fty);
                            let final_ct = self.var_types.entry(*r).or_insert_with(|| ct).clone();
                            reg_decls.push((*r, final_ct));
                        }
                    }
                    continue;
                }
                let reg = self.instr_target_reg(instr);
                if let Some(r) = reg {
                    if !param_reg_names.contains_key(&r) && !reg_decls.iter().any(|(rr, _)| *rr == r) {
                        let ct = self.type_for_instr(instr);
                        let final_ct = self.var_types.entry(r).or_insert_with(|| ct).clone();
                        reg_decls.push((r, final_ct));
                    }
                }
            }
        }
        reg_decls
    }

    fn instr_target_reg(&mut self, instr: &AirInstruction) -> Option<RegisterId> {
        match instr {
            AirInstruction::Alloca { target, .. }
            | AirInstruction::Binary { target, .. }
            | AirInstruction::FieldLoad { target, .. }
            | AirInstruction::Ref { target, .. }
            | AirInstruction::Deref { target, .. }
            | AirInstruction::Cast { target, .. } => Some(*target),
            AirInstruction::Load { target, .. } => {
                if self.copy_sources.contains_key(target) { None } else { Some(*target) }
            }
            AirInstruction::StructInit { target, struct_name, fields } => {
                self.struct_inits.insert(*target, (struct_name.clone(), fields.clone()));
                Some(*target)
            }
            AirInstruction::Call { target, fn_name, .. } => {
                let is_void = self.call_returns_void(fn_name)
                    || fn_name.starts_with("show_")
                    || matches!(
                        fn_name.as_str(),
                        "println" | "print" | "__arca_throw" | "__arca_clear_last_error"
                            | "__arca_try_push" | "__arca_try_pop" | "arca_future_complete"
                            | "info" | "warn" | "error" | "debug" | "__arca_assert_eq"
                            | "__arca_assert_throw" | "__arca_match_snapshot"
                            | "arca_request_arena_reset" | "arca_arena_reset" | "arca_arena_destroy"
                            | "arca_sqlite_finalize" | "arca_sqlite_close" | "arca_sqlite_pool_release"
                            | "arca_frame_arena_reset" | "arca_frame_arena_free" | "arca_desk_destroy"
                            | "__arca_glist_push" | "__arca_glist_set" | "__arca_gmap_set"
                    );
                if fn_name == "__arca_setjmp" {
                    if let Some(t) = target {
                        self.setjmp_regs.insert(*t);
                    }
                }
                if is_void || fn_name == "__arca_setjmp" { None } else { *target }
            }
            AirInstruction::IndirectCall { target, ret_type, .. } => {
                if matches!(ret_type, Type::Primitive(PrimitiveType::Void)) { None } else { *target }
            }
            AirInstruction::MakeClosure { target, .. } => Some(*target),
            _ => None,
        }
    }

    pub(crate) fn emit_air_terminator(
        &mut self,
        term: &AirTerminator,
        label_map: &HashMap<BlockId, String>,
        ret_c: &str,
    ) {
        match term {
            AirTerminator::Br(t) => {
                let lbl = label_map.get(t).cloned().unwrap_or_else(|| format!("bb_{}", t.0));
                self.emit_ln(&format!("goto {};", lbl));
            }
            AirTerminator::CondBr { cond, then_block, else_block } => {
                let tl = label_map.get(then_block).cloned().unwrap_or_else(|| format!("bb_{}", then_block.0));
                let el = label_map.get(else_block).cloned().unwrap_or_else(|| format!("bb_{}", else_block.0));
                if let AirValue::Register(r) = cond {
                    if self.setjmp_regs.contains(r) {
                        self.emit_ln(&format!(
                            "switch (setjmp(*__arca_try_jmpbuf())) {{ case 0: goto {}; default: goto {}; }}",
                            tl, el
                        ));
                        return;
                    }
                }
                self.emit_indent();
                self.emit("if (");
                self.emit_air_value(cond);
                self.emit(&format!(") goto {}; else goto {};\n", tl, el));
            }
            AirTerminator::Ret(opt) => self.emit_return_terminator(opt, ret_c),
            AirTerminator::Unreachable => self.emit_ln("__builtin_unreachable();"),
        }
    }

    fn emit_return_terminator(&mut self, opt: &Option<AirValue>, ret_c: &str) {
        match opt {
            Some(val) if !self.return_type_is_void => {
                if self.return_type_is_error_union {
                    let eu = self.eu_c_name();
                    let (ok_c, err_c, _) = self.eu_parts(&eu);
                    let val_ty = self.value_ctype(val);
                    let v = self.emit_air_value_str(val);
                    self.emit_indent();
                    match val_ty.as_deref() {
                        Some(t) if self.is_eu_type(t) => {
                            if t == eu {
                                self.emit(&format!("return {};\n", v));
                            } else {
                                let (from_ok, _) = self.eu_member_types(t)
                                    .unwrap_or_else(|| ("int64_t".to_string(), "intptr_t".to_string()));
                                let ok_cast = if from_ok == ok_c || self.is_aggregate_type(&ok_c) {
                                    String::new()
                                } else {
                                    format!("({})", ok_c)
                                };
                                self.emit(&format!(
                                    "return ({}){{ .is_err = {}.is_err, .ok = {}{}.ok, .err = ({})({}.err) }};\n",
                                    eu, v, ok_cast, v, err_c, v
                                ));
                            }
                        }
                        _ => {
                            let cast = Self::cast_to(val_ty.as_ref(), &ok_c);
                            self.emit(&format!(
                                "return ({}){{ .is_err = false, .ok = {}{}, .err = 0 }};\n",
                                eu, cast, v
                            ));
                        }
                    }
                } else if self.return_type_is_string {
                    self.emit_indent();
                    self.emit("return (const char*)");
                    self.emit_air_value(val);
                    self.emit(";\n");
                } else if self.is_aggregate_type(ret_c) && matches!(val, AirValue::ConstInt(0)) {
                    self.emit_ln(&format!("return ({}){{0}};", ret_c));
                } else {
                    self.emit_indent();
                    self.emit("return ");
                    self.emit_air_value(val);
                    self.emit(";\n");
                }
            }
            _ => {
                if self.return_type_is_error_union {
                    let eu = self.eu_c_name();
                    let (_, _, zero_ok) = self.eu_parts(&eu);
                    self.emit_ln(&format!(
                        "return ({}){{ .is_err = false, .ok = {}, .err = 0 }};",
                        eu, zero_ok
                    ));
                } else if self.return_type_is_string {
                    self.emit_ln("return \"\";");
                } else if !self.return_type_is_void {
                    if self.is_aggregate_type(ret_c) {
                        self.emit_ln(&format!("return ({}){{0}};", ret_c));
                    } else if Self::is_pointer_ctype(ret_c) {
                        self.emit_ln("return NULL;");
                    } else {
                        self.emit_ln("return 0;");
                    }
                } else {
                    self.emit_ln("return;");
                }
            }
        }
    }
}
