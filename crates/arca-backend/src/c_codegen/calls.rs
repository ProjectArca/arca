//! Core call emission (declared calls, error unions, I/O, collections, concurrency).

use crate::CodeGenerator;
use arca_air::{AirValue, RegisterId};

impl CodeGenerator {
    pub(crate) fn emit_air_call(
        &mut self,
        target: &Option<RegisterId>,
        fn_name: &str,
        args: &[AirValue],
    ) {
        // Inline raw linear-memory load/store intrinsics even if declared `extern fn`
        // so Clang/GCC `-O3` can eliminate call overhead and auto-vectorize loops.
        if matches!(
            fn_name,
            "arca_mem_load_u8"
                | "arca_mem_store_u8"
                | "arca_mem_load_u32"
                | "arca_mem_store_u32"
                | "arca_mem_load_i32"
                | "arca_mem_store_i32"
                | "arca_mem_load_f32"
                | "arca_mem_store_f32"
                | "arca_mem_load_f64"
                | "arca_mem_store_f64"
                | "arca_mem_zero"
                | "arca_mem_copy"
        ) && self.emit_std_call(target, fn_name, args)
        {
            return;
        }
        if let Some(call) = self.declared_call(target, fn_name, args) {
            self.emit(&call);
            return;
        }
        if self.emit_core_call(target, fn_name, args) {
            return;
        }
        if self.emit_std_call(target, fn_name, args) {
            return;
        }
        let safe_name = fn_name.replace('.', "_");
        let call_name = if fn_name.starts_with("__arca_") {
            safe_name
        } else if self.module_fns.contains_key(fn_name) {
            self.p(&safe_name)
        } else {
            safe_name
        };
        let pre = target
            .and_then(|t| self.var_names.get(&t).cloned())
            .map(|n| format!("{} = ", n))
            .unwrap_or_default();
        self.emit_indent();
        self.emit(&pre);
        self.emit(&call_name);
        self.emit("(");
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                self.emit(", ");
            }
            self.emit_air_value(arg);
        }
        self.emit(");\n");
    }

    fn emit_core_call(
        &mut self,
        target: &Option<RegisterId>,
        fn_name: &str,
        args: &[AirValue],
    ) -> bool {
        match fn_name {
            "println" | "print" => {
                for arg in args {
                    let is_str = matches!(arg, AirValue::ConstString(_))
                        || matches!(arg, AirValue::Register(r) if self.var_types.get(r).map(|t| t == "const char*").unwrap_or(false));
                    self.emit_indent();
                    self.emit(if is_str { "arca_print_string(" } else { "arca_print_int(" });
                    self.emit_air_value(arg);
                    self.emit(");\n");
                }
                if fn_name == "println" {
                    self.emit_ln("putchar('\\n');");
                }
            }
            "__arca_sizeof" => {
                if let (Some(t), Some(AirValue::ConstString(ts))) = (target, args.first()) {
                    let n = self.reg_name(*t);
                    let ct = self.intrinsic_c_type(ts);
                    self.emit_ln(&format!("{} = (int64_t)sizeof({});", n, ct));
                }
            }
            "__arca_glist_push" => {
                if let (Some(AirValue::ConstString(ts)), Some(h), Some(val)) = (args.first(), args.get(1), args.get(2)) {
                    let ct = self.intrinsic_c_type(ts);
                    let hs = self.emit_air_value_str(h);
                    let vs = self.emit_air_value_str(val);
                    let store_v = if ct == "const char*" { format!("arca_str_own({})", vs) } else { vs };
                    self.emit_ln(&format!(
                        "{{ {} _gv = {}; void* _gs = arca_glist_push_slot({}); if (_gs) memcpy(_gs, &_gv, sizeof({})); }}",
                        ct, store_v, hs, ct
                    ));
                }
            }
            "__arca_glist_set" => {
                if let (Some(AirValue::ConstString(ts)), Some(h), Some(idx), Some(val)) = (args.first(), args.get(1), args.get(2), args.get(3)) {
                    let ct = self.intrinsic_c_type(ts);
                    let hs = self.emit_air_value_str(h);
                    let is = self.emit_air_value_str(idx);
                    let vs = self.emit_air_value_str(val);
                    let store_v = if ct == "const char*" { format!("arca_str_own({})", vs) } else { vs };
                    self.emit_ln(&format!(
                        "{{ {} _gv = {}; void* _gp = arca_glist_get_ptr({}, {}); if (_gp) memcpy(_gp, &_gv, sizeof({})); }}",
                        ct, store_v, hs, is, ct
                    ));
                }
            }
            "__arca_glist_get" => {
                if let (Some(t), Some(AirValue::ConstString(ts)), Some(h), Some(idx)) = (target, args.first(), args.get(1), args.get(2)) {
                    let n = self.reg_name(*t);
                    let ct = self.intrinsic_c_type(ts);
                    let hs = self.emit_air_value_str(h);
                    let is = self.emit_air_value_str(idx);
                    self.emit_ln(&format!(
                        "{{ {} _go; memset(&_go, 0, sizeof(_go)); void* _gp = arca_glist_get_ptr({}, {}); if (_gp) memcpy(&_go, _gp, sizeof(_go)); {} = _go; }}",
                        ct, hs, is, n
                    ));
                    self.var_types.insert(*t, ct);
                }
            }
            "__arca_glist_pop" => {
                if let (Some(t), Some(AirValue::ConstString(ts)), Some(h)) = (target, args.first(), args.get(1)) {
                    let n = self.reg_name(*t);
                    let ct = self.intrinsic_c_type(ts);
                    let hs = self.emit_air_value_str(h);
                    self.emit_ln(&format!(
                        "{{ {} _go; memset(&_go, 0, sizeof(_go)); void* _gp = arca_glist_pop_ptr({}); if (_gp) memcpy(&_go, _gp, sizeof(_go)); {} = _go; }}",
                        ct, hs, n
                    ));
                    self.var_types.insert(*t, ct);
                }
            }
            "__arca_gmap_set" => {
                if let (Some(AirValue::ConstString(ts)), Some(h), Some(k), Some(val)) = (args.first(), args.get(1), args.get(2), args.get(3)) {
                    let ct = self.intrinsic_c_type(ts);
                    let hs = self.emit_air_value_str(h);
                    let ks = self.emit_air_value_str(k);
                    let vs = self.emit_air_value_str(val);
                    let store_v = if ct == "const char*" { format!("arca_str_own({})", vs) } else { vs };
                    self.emit_ln(&format!(
                        "{{ {} _gv = {}; void* _gp = arca_gmap_set_slot({}, {}); if (_gp) memcpy(_gp, &_gv, sizeof({})); }}",
                        ct, store_v, hs, ks, ct
                    ));
                }
            }
            "__arca_gmap_get" => {
                if let (Some(t), Some(AirValue::ConstString(ts)), Some(h), Some(k)) = (target, args.first(), args.get(1), args.get(2)) {
                    let n = self.reg_name(*t);
                    let ct = self.intrinsic_c_type(ts);
                    let hs = self.emit_air_value_str(h);
                    let ks = self.emit_air_value_str(k);
                    self.emit_ln(&format!(
                        "{{ {} _go; memset(&_go, 0, sizeof(_go)); void* _gp = arca_gmap_get_ptr({}, {}); if (_gp) memcpy(&_go, _gp, sizeof(_go)); {} = _go; }}",
                        ct, hs, ks, n
                    ));
                    self.var_types.insert(*t, ct);
                }
            }
            "__arca_gmap_val_at" => {
                if let (Some(t), Some(AirValue::ConstString(ts)), Some(h), Some(idx)) = (target, args.first(), args.get(1), args.get(2)) {
                    let n = self.reg_name(*t);
                    let ct = self.intrinsic_c_type(ts);
                    let hs = self.emit_air_value_str(h);
                    let is = self.emit_air_value_str(idx);
                    self.emit_ln(&format!(
                        "{{ {} _go; memset(&_go, 0, sizeof(_go)); void* _gp = arca_gmap_val_ptr_at({}, {}); if (_gp) memcpy(&_go, _gp, sizeof(_go)); {} = _go; }}",
                        ct, hs, is, n
                    ));
                    self.var_types.insert(*t, ct);
                }
            }
            "__arca_try_push" => self.emit_ln("__arca_try_push();"),
            "__arca_try_pop" => self.emit_ln("__arca_try_pop();"),
            "__arca_try_value" => {
                if let Some(t) = target {
                    let n = self.reg_name(*t);
                    self.emit_ln(&format!("{} = __arca_try_value();", n));
                }
            }
            "__arca_setjmp" => {}
            "fail" => {
                if let Some(t) = target {
                    let n = self.reg_name(*t);
                    let eu = self.eu_c_name();
                    let (_, err_c, zero_ok) = self.eu_parts(&eu);
                    self.emit_indent();
                    self.emit(&format!(
                        "{} = ({}){{ .is_err = true, .ok = {}, .err = ({})(",
                        n, eu, zero_ok, err_c
                    ));
                    if let Some(arg) = args.first() {
                        self.emit_air_value(arg);
                    } else {
                        self.emit("\"error\"");
                    }
                    self.emit(") };\n");
                    self.var_types.insert(*t, eu);
                }
            }
            "__arca_eu_into_err" => {
                if let (Some(t), Some(arg)) = (target, args.first()) {
                    let n = self.reg_name(*t);
                    let eu = self.eu_c_name();
                    let (_, err_c, zero_ok) = self.eu_parts(&eu);
                    let v = self.emit_air_value_str(arg);
                    self.emit_ln(&format!(
                        "{} = ({}){{ .is_err = true, .ok = {}, .err = ({}){}.err }};",
                        n, eu, zero_ok, err_c, v
                    ));
                    self.var_types.insert(*t, eu);
                }
            }
            "__arca_eu_is_err" => {
                if let Some(t) = target {
                    let n = self.reg_name(*t);
                    self.emit_indent();
                    self.emit(&format!("{} = (", n));
                    if let Some(arg) = args.first() {
                        self.emit_air_value(arg);
                    }
                    self.emit(").is_err;\n");
                }
            }
            "__arca_eu_unwrap" => {
                if let Some(t) = target {
                    let n = self.reg_name(*t);
                    self.emit_indent();
                    self.emit(&format!("{} = (", n));
                    if let Some(arg) = args.first() {
                        self.emit_air_value(arg);
                    }
                    self.emit(").ok;\n");
                }
            }
            "__arca_assert_eq" | "__arca_assert_throw" => {
                self.emit(fn_name);
                self.emit("(");
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        self.emit(", ");
                    }
                    self.emit_air_value(arg);
                }
                self.emit(");\n");
            }
            "expect" => {
                let tn = self.target_name(target);
                let val = self.arg_or(args, 0, "0");
                self.emit_ln(&format!("{} = {};", tn, val));
            }
            "__enum_tag" => {
                let tn = self.target_name(target);
                let tag = self.arg_or(args, 0, "0");
                self.emit_ln(&format!("{} = {};", tn, tag));
            }
            "arca_request_arena_reset" | "arca_arena_destroy" => {
                if args.is_empty() {
                    self.emit_ln(&format!("{}();", fn_name));
                } else {
                    self.emit_indent();
                    self.emit(&format!("{}(", fn_name));
                    for (i, a) in args.iter().enumerate() {
                        if i > 0 {
                            self.emit(", ");
                        }
                        self.emit("(void*)(intptr_t)(");
                        self.emit_air_value(a);
                        self.emit(")");
                    }
                    self.emit(");\n");
                }
            }
            "arca_request_arena" => {
                if let Some(t) = target {
                    let n = self.var_names.get(t).cloned().unwrap_or_default();
                    self.emit_ln(&format!("{} = (int64_t)(intptr_t)arca_request_arena();", n));
                }
            }
            "vec_push_m" => self.emit_struct_method("arca_vec_push", 2, fn_name, target, args),
            "vec_get_m" => self.emit_struct_method("arca_vec_get", 2, fn_name, target, args),
            "vec_pop_m" => self.emit_struct_method("arca_vec_pop", 1, fn_name, target, args),
            "vec_insert_m" => self.emit_struct_method("arca_vec_insert", 3, fn_name, target, args),
            "vec_remove_m" => self.emit_struct_method("arca_vec_remove", 2, fn_name, target, args),
            "vec_clear_m" => self.emit_struct_method("arca_vec_clear", 1, fn_name, target, args),
            "map_set_m" => self.emit_struct_method("arca_map_insert", 3, fn_name, target, args),
            "map_has_m" => self.emit_struct_method("arca_map_contains", 2, fn_name, target, args),
            "set_insert_m" => self.emit_struct_method("arca_set_add", 2, fn_name, target, args),
            "router_post_m" => self.emit_route_method("POST", fn_name, target, args),
            "router_get_m" => self.emit_route_method("GET", fn_name, target, args),
            "router_put_m" => self.emit_route_method("PUT", fn_name, target, args),
            "router_delete_m" => self.emit_route_method("DELETE", fn_name, target, args),
            "arca_vec_push" | "arca_vec_free" => {
                self.emit(fn_name);
                self.emit("(");
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        self.emit(", ");
                    }
                    self.emit_air_value(arg);
                }
                self.emit(");\n");
            }
            n if n.starts_with("arca_vec_") || n.starts_with("arca_map_") || n.starts_with("arca_set_")
                || n.starts_with("arca_queue_") || n.starts_with("arca_deque_")
                || n.starts_with("arca_list_") || n.starts_with("arca_future_") =>
            {
                if n == "arca_future_complete" {
                    let fut = self.arg_or(args, 0, "0");
                    let val = self.arg_or(args, 1, "0");
                    self.emit_ln(&format!("arca_future_complete({}, {});", fut, val));
                } else {
                    let pre = target
                        .and_then(|t| self.var_names.get(&t).cloned())
                        .map(|nm| format!("{} = ", nm))
                        .unwrap_or_default();
                    self.emit_indent();
                    self.emit(&pre);
                    self.emit(fn_name);
                    self.emit("(");
                    for (i, arg) in args.iter().enumerate() {
                        if i > 0 {
                            self.emit(", ");
                        }
                        self.emit_air_value(arg);
                    }
                    self.emit(");\n");
                }
            }
            "arca_scheduler_spawn" | "__arca_spawn" => {
                let fn_arg = match args.first() {
                    Some(AirValue::ConstString(s)) => s.clone(),
                    Some(other) => self.emit_air_value_str(other),
                    None => "NULL".to_string(),
                };
                let data_arg = self.arg_or(args, 1, "0");
                self.emit_ln(&format!(
                    "arca_scheduler_spawn((void(*)(void*)){}, (void*)(intptr_t){});",
                    fn_arg, data_arg
                ));
            }
            "arca_channel_create" => {
                let tn = self.target_name(target);
                let cap = self.arg_or(args, 0, "16");
                if !tn.is_empty() {
                    self.emit_ln(&format!("{} = (int64_t)arca_channel_create({});", tn, cap));
                } else {
                    self.emit_ln(&format!("arca_channel_create({});", cap));
                }
            }
            "arca_channel_send" => {
                let chan = self.arg_or(args, 0, "0");
                let val = self.arg_or(args, 1, "0");
                self.emit_ln(&format!("arca_channel_send((void*){}, (int64_t){});", chan, val));
            }
            "arca_channel_recv" => {
                let tn = self.target_name(target);
                let chan = self.arg_or(args, 0, "0");
                if !tn.is_empty() {
                    self.emit_ln(&format!("{} = arca_channel_recv((void*){});", tn, chan));
                } else {
                    self.emit_ln(&format!("arca_channel_recv((void*){});", chan));
                }
            }
            n if n.ends_with(".await") => {
                let tn = self.target_name(target);
                if let Some(arg) = args.first() {
                    if let AirValue::Register(self_reg) = self.resolve(arg) {
                        let mut handle = "0".to_string();
                        if let Some((_, fields)) = self.struct_inits.get(&self_reg) {
                            for (fn_, fv) in fields {
                                if fn_ == "handle" {
                                    handle = self.emit_air_value_str(fv);
                                }
                            }
                        }
                        self.emit_ln(&format!("{} = arca_future_await({});", tn, handle));
                    } else {
                        self.emit_ln(&format!("{} = 0;", tn));
                    }
                }
            }
            _ => return false,
        }
        true
    }
}
