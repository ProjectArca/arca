//! Instruction emission for the C backend.

use super::is_string_value;
use crate::CodeGenerator;
use arca_air::{AirInstruction, AirValue, RegisterId};
use arca_ast::BinaryOp;

impl CodeGenerator {
    pub(crate) fn extract_handle_or_value(&self, args: &[AirValue], idx: usize) -> String {
        if idx < args.len() {
            if let AirValue::Register(self_reg) = self.resolve(&args[idx]) {
                if let Some((_, fields)) = self.struct_inits.get(&self_reg) {
                    for (fn_, fv) in fields {
                        if fn_ == "handle" {
                            return self.emit_air_value_str(fv);
                        }
                    }
                }
            }
            return self.emit_air_value_str(&args[idx]);
        }
        "0".to_string()
    }

    pub(crate) fn emit_struct_method(
        &mut self,
        rt_fn: &str,
        argc: usize,
        _callee: &str,
        target: &Option<RegisterId>,
        args: &[AirValue],
    ) {
        let tn = target.and_then(|t| self.var_names.get(&t).cloned()).unwrap_or_default();
        let handle = self.extract_handle_or_value(args, 0);
        let mut call = format!(
            "{} {}(",
            if tn.is_empty() { String::new() } else { format!("{} = ", tn) },
            rt_fn
        );
        call.push_str(&handle);
        for i in 1..argc {
            if i < args.len() {
                call.push_str(&format!(", {}", self.emit_air_value_str(&args[i])));
            } else {
                call.push_str(", 0");
            }
        }
        call.push_str(");\n");
        self.emit(&call);
    }

    pub(crate) fn emit_route_method(
        &mut self,
        method: &str,
        _callee: &str,
        target: &Option<RegisterId>,
        args: &[AirValue],
    ) {
        let tn = target.and_then(|t| self.var_names.get(&t).cloned()).unwrap_or_default();
        let handle = self.extract_handle_or_value(args, 0);
        let path = if args.len() > 1 { self.emit_air_value_str(&args[1]) } else { "\"\"".to_string() };
        self.emit_ln(&format!(
            "{} = (const char*)arca_str_format2(\"{} {{}}/{{}}\", {}, {});",
            tn, method, path, handle
        ));
    }

    pub(crate) fn emit_air_instr(&mut self, instr: &AirInstruction) {
        match instr {
            AirInstruction::Alloca { .. } => {}
            AirInstruction::Store { ptr, val } => self.emit_store(*ptr, val),
            AirInstruction::Load { target, ptr, .. } => {
                if self.copy_sources.contains_key(target) {
                    return;
                }
                let tn = self.reg_name(*target);
                let sn = self.reg_name(*ptr);
                self.emit_ln(&format!("{} = {};", tn, sn));
            }
            AirInstruction::Binary { target, op, left, right } => self.emit_binary(*target, *op, left, right),
            AirInstruction::Call { target, fn_name, args } => self.emit_air_call(target, fn_name, args),
            AirInstruction::IndirectCall { target, callee, ret_type, args } => {
                let is_void = matches!(ret_type, arca_typechecker::Type::Primitive(arca_typechecker::PrimitiveType::Void));
                let callee_str = self.emit_air_value_str(callee);
                let callee_ct = self.value_ctype(callee);
                let fn_ptr_cast = match callee_ct.as_deref() {
                    Some(ct) if ct.starts_with("ArcaFn_") => format!("{}_ptr", ct),
                    _ => {
                        let ret_c = self.type_to_c(ret_type);
                        let mut pts = vec!["void*".to_string()];
                        for a in args {
                            pts.push(self.value_ctype(a).unwrap_or_else(|| "int64_t".to_string()));
                        }
                        format!("{} (*)({})", ret_c, pts.join(", "))
                    }
                };
                self.emit_indent();
                if !is_void {
                    if let Some(t) = target {
                        let tn = self.reg_name(*t);
                        self.emit(&format!("{} = ", tn));
                    }
                }
                self.emit(&format!("(({})((ArcaClosure*){})->fn)(((ArcaClosure*){})->env", fn_ptr_cast, callee_str, callee_str));
                for arg in args {
                    self.emit(", ");
                    self.emit_air_value(arg);
                }
                self.emit(");\n");
            }
            AirInstruction::MakeClosure { target, fn_name, captures, fn_type } => {
                let tn = self.reg_name(*target);
                let td = self.type_to_c(fn_type);
                let safe = fn_name.replace('.', "_");
                let c_fn = if fn_name == "main" {
                    self.p("arca_main")
                } else if fn_name.starts_with("__arca_") {
                    safe
                } else {
                    self.p(&safe)
                };
                if captures.is_empty() {
                    self.emit_ln(&format!(
                        "{{ static ArcaClosure _sc_{} = {{ (void*){}, NULL }}; {} = ({})&_sc_{}; }}",
                        tn, c_fn, tn, td, tn
                    ));
                } else {
                    let mut fields_decl = String::new();
                    let mut init_vals = String::new();
                    for (i, (_, cty, cval)) in captures.iter().enumerate() {
                        let ct = self.type_to_c(cty);
                        fields_decl.push_str(&format!("{} f{}; ", ct, i));
                        if i > 0 { init_vals.push_str(", "); }
                        init_vals.push_str(&self.emit_air_value_str(cval));
                    }
                    self.emit_ln(&format!(
                        "{{ struct {{ {}}} _ce = {{ {} }}; {} = ({})arca_closure_new((void*){}, &_ce, (int64_t)sizeof(_ce)); }}",
                        fields_decl, init_vals, tn, td, c_fn
                    ));
                }
            }
            AirInstruction::ClosureEnvUnpack { env_reg, fields } => {
                if !fields.is_empty() {
                    let env_name = self.reg_name(*env_reg);
                    let mut fields_decl = String::new();
                    for (i, (_, _, fty)) in fields.iter().enumerate() {
                        let ct = self.type_to_c(fty);
                        fields_decl.push_str(&format!("{} f{}; ", ct, i));
                    }
                    self.emit_indent();
                    self.emit(&format!("{{ typedef struct {{ {}}} _ce_t; _ce_t* _cep = (_ce_t*){}; ", fields_decl, env_name));
                    for (i, (r, _, _)) in fields.iter().enumerate() {
                        let rn = self.reg_name(*r);
                        self.emit(&format!("{} = _cep->f{}; ", rn, i));
                    }
                    self.emit("}\n");
                }
            }
            AirInstruction::StructInit { target, struct_name, fields } => {
                let tn = self.reg_name(*target);
                if struct_name.is_empty() {
                    self.emit_ln(&format!("{} = 0;", tn));
                } else {
                    self.emit_indent();
                    self.emit(&format!("{} = ({}){{", tn, self.p(struct_name)));
                    for (i, (fn_, fv)) in fields.iter().enumerate() {
                        if i > 0 {
                            self.emit(", ");
                        }
                        self.emit(&format!(".{}=", fn_));
                        self.emit_air_value(fv);
                    }
                    self.emit("};\n");
                }
            }
            AirInstruction::FieldStore { object, field, val } => {
                let on = self.reg_name(*object);
                let vs = self.emit_air_value_str(val);
                self.emit_ln(&format!("{}.{} = {};", on, field, vs));
            }
            AirInstruction::FieldLoad { target, object, field } => {
                let tn = self.reg_name(*target);
                let resolved_obj = match self.resolve(&AirValue::Register(*object)) {
                    AirValue::Register(r) => r,
                    _ => *object,
                };
                let on = self.reg_name(resolved_obj);
                let obj_type = self.var_types.get(&resolved_obj).cloned().unwrap_or_default();
                if let Some((sname, _)) = self.struct_inits.get(&resolved_obj) {
                    if !sname.is_empty() {
                        self.emit_ln(&format!("{} = (({}*)&{})->{};", tn, self.p(sname), on, field));
                    } else {
                        self.emit_ln(&format!(
                            "{} = *((int64_t*)((char*)&{} + offsetof_placeholder_{}));",
                            tn, on, field
                        ));
                    }
                } else {
                    match self.field_c_type(&obj_type, field) {
                        Some(fty) if fty != "int64_t" => self.emit_ln(&format!("{} = {}.{};", tn, on, field)),
                        _ => self.emit_ln(&format!("{} = (int64_t){}.{};", tn, on, field)),
                    }
                }
            }
            AirInstruction::Ref { target, source } => {
                let tn = self.reg_name(*target);
                let sn = self.reg_name(*source);
                self.emit_ln(&format!("{} = &{};", tn, sn));
            }
            AirInstruction::Deref { target, ptr } => {
                let tn = self.reg_name(*target);
                let pn = self.reg_name(*ptr);
                self.emit_ln(&format!("{} = *{};", tn, pn));
            }
            AirInstruction::Cast { target, val, to_ty } => {
                let tn = self.reg_name(*target);
                let ct = self.type_to_c(to_ty);
                let vs = self.emit_air_value_str(val);
                self.emit_ln(&format!("{} = ({})({});", tn, ct, vs));
            }
        }
    }

    fn emit_store(&mut self, ptr: RegisterId, val: &AirValue) {
        let resolved = self.resolve(val);
        let pn = self.reg_name(ptr);
        let ptr_ty = self.var_types.get(&ptr).cloned().unwrap_or_else(|| "int64_t".to_string());
        if let AirValue::Register(r) = &resolved {
            if self.struct_inits.contains_key(r) && !self.is_aggregate_type(&ptr_ty) {
                return;
            }
        }
        self.emit_indent();
        self.emit(&pn);
        self.emit(" = ");
        let val_ty = self.value_ctype(&resolved);
        let val_is_pointer = matches!(val_ty.as_deref(), Some("const char*") | Some("void*"));
        if val_is_pointer && ptr_ty != "const char*" && ptr_ty != "void*" {
            self.emit("(int64_t)");
        } else if ptr_ty != "int64_t" {
            self.emit(&Self::cast_to(val_ty.as_ref(), &ptr_ty));
        }
        self.emit_air_value(&resolved);
        self.emit(";\n");
    }

    fn emit_binary(&mut self, target: RegisterId, op: BinaryOp, left: &AirValue, right: &AirValue) {
        let tn = self.reg_name(target);
        let os = match op {
            BinaryOp::Add => " + ",
            BinaryOp::Sub => " - ",
            BinaryOp::Mul => " * ",
            BinaryOp::Div => " / ",
            BinaryOp::Rem => " % ",
            BinaryOp::BitAnd => " & ",
            BinaryOp::BitOr => " | ",
            BinaryOp::BitXor => " ^ ",
            BinaryOp::Shl => " << ",
            BinaryOp::Shr => " >> ",
            BinaryOp::Equal => " == ",
            BinaryOp::NotEqual => " != ",
            BinaryOp::Less => " < ",
            BinaryOp::LessEqual => " <= ",
            BinaryOp::Greater => " > ",
            BinaryOp::GreaterEqual => " >= ",
            BinaryOp::And => " && ",
            BinaryOp::Or => " || ",
        };
        let str_op = is_string_value(left, &self.var_types) || is_string_value(right, &self.var_types);
        if matches!(op, BinaryOp::Equal | BinaryOp::NotEqual) && str_op {
            let cmp_op = if matches!(op, BinaryOp::NotEqual) { "!=" } else { "==" };
            self.emit_indent();
            self.emit(&tn);
            self.emit(" = arca_strcmp((const char*)");
            self.emit_air_value(left);
            self.emit(", (const char*)");
            self.emit_air_value(right);
            self.emit(&format!(") {} 0;\n", cmp_op));
        } else if matches!(op, BinaryOp::Add) && str_op {
            self.emit_indent();
            self.emit(&tn);
            self.emit(" = arca_strcat((const char*)");
            self.emit_air_value(left);
            self.emit(", (const char*)");
            self.emit_air_value(right);
            self.emit(");\n");
            self.var_types.insert(target, "const char*".to_string());
        } else if matches!(op, BinaryOp::Shl) {
            self.emit_indent();
            self.emit(&tn);
            self.emit(" = (int64_t)((uint64_t)(");
            self.emit_air_value(left);
            self.emit(") << (");
            self.emit_air_value(right);
            self.emit(" & 63));\n");
        } else if matches!(op, BinaryOp::Shr) {
            self.emit_indent();
            self.emit(&tn);
            self.emit(" = (int64_t)(");
            self.emit_air_value(left);
            self.emit(") >> (");
            self.emit_air_value(right);
            self.emit(" & 63);\n");
        } else {
            self.emit_indent();
            self.emit(&tn);
            self.emit(" = ");
            self.emit_air_value(left);
            self.emit(os);
            self.emit_air_value(right);
            self.emit(";\n");
        }
    }

    pub(crate) fn declared_call(
        &mut self,
        target: &Option<RegisterId>,
        fn_name: &str,
        args: &[AirValue],
    ) -> Option<String> {
        if fn_name.starts_with("__arca_") {
            return None;
        }
        let call_name = self.module_params.contains_key(fn_name).then(|| {
            if fn_name == "main" { self.p("arca_main") } else { self.p(&fn_name.replace('.', "_")) }
        });
        let param_types: Vec<String> = if call_name.is_some() {
            self.module_params[fn_name].iter().map(|t| self.type_to_c(t)).collect()
        } else {
            self.extern_param_types(fn_name)?
        };
        let call_name = call_name.unwrap_or_else(|| fn_name.to_string());
        let returns_value = !self.call_returns_void(fn_name);

        let mut text = "  ".repeat(self.indent);
        if returns_value {
            if let Some(t) = target {
                text.push_str(&self.reg_name(*t));
                text.push_str(" = ");
            }
        }
        text.push_str(&call_name);
        text.push('(');
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                text.push_str(", ");
            }
            if let Some(pt) = param_types.get(i) {
                text.push_str(&Self::cast_to(self.value_ctype(arg).as_ref(), pt));
            }
            text.push_str(&self.emit_air_value_str(arg));
        }
        text.push_str(");\n");
        Some(text)
    }
}
