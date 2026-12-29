//! Standard library, math, filesystem, path, env, and web call emission.

use crate::CodeGenerator;
use arca_air::{AirValue, RegisterId};

impl CodeGenerator {
    pub(crate) fn target_name(&self, target: &Option<RegisterId>) -> String {
        target.and_then(|t| self.var_names.get(&t).cloned()).unwrap_or_default()
    }

    pub(crate) fn arg_or(&self, args: &[AirValue], idx: usize, default: &str) -> String {
        args.get(idx).map(|a| self.emit_air_value_str(a)).unwrap_or_else(|| default.to_string())
    }

    pub(crate) fn emit_std_call(
        &mut self,
        target: &Option<RegisterId>,
        fn_name: &str,
        args: &[AirValue],
    ) -> bool {
        let tn = self.target_name(target);
        match fn_name {
            "Instant.now" | "Instant_now" | "now" => {
                if target.is_some() { self.emit_ln(&format!("{} = arca_time_ns();", tn)); }
            }
            "unix_ms" | "arca_unix_ms" => {
                if target.is_some() { self.emit_ln(&format!("{} = arca_unix_ms();", tn)); }
            }
            n if n.ends_with("elapsed_ms") => {
                if target.is_some() {
                    let tv = self.arg_or(args, 0, "0");
                    self.emit_ln(&format!("{} = (arca_time_ns() - {}) / 1000000LL;", tn, tv));
                }
            }
            n if n.ends_with("elapsed_ns") => {
                if target.is_some() {
                    let tv = self.arg_or(args, 0, "0");
                    self.emit_ln(&format!("{} = arca_time_ns() - {};", tn, tv));
                }
            }
            "sleep" => {
                let ms = self.arg_or(args, 0, "0");
                self.emit_ln(&format!("arca_sleep_ms({});", ms));
            }
            "__arca_parse_int" => {
                let s = self.arg_or(args, 0, "\"0\"");
                self.emit_ln(&format!("{} = arca_parse_int((const char*){});", tn, s));
            }
            "__arca_parse_i64" => {
                let s = self.arg_or(args, 0, "\"0\"");
                self.emit_ln(&format!("{} = arca_parse_i64((const char*){});", tn, s));
            }
            "__arca_to_string" | "__arca_int_to_str" => {
                let v = self.arg_or(args, 0, "0");
                self.emit_ln(&format!("{} = arca_int_to_str({});", tn, v));
            }
            "__arca_f64_to_str" | "f64_to_str" => {
                let v = self.arg_or(args, 0, "0.0");
                self.emit_ln(&format!("{} = arca_f64_to_str((double){});", tn, v));
            }
            "__arca_f64_to_i64" | "to_i64" => {
                let v = self.arg_or(args, 0, "0.0");
                self.emit_ln(&format!("{} = (int64_t)((double){});", tn, v));
            }
            "__arca_i64_to_f64" | "to_f64" => {
                let v = self.arg_or(args, 0, "0");
                self.emit_ln(&format!("{} = (double)({});", tn, v));
            }
            "parse_f64" => {
                let s = self.arg_or(args, 0, "\"0\"");
                self.emit_ln(&format!("{} = strtod((const char*)({} ? {} : \"0\"), NULL);", tn, s, s));
            }
            "f_sin" | "f_cos" | "f_tan" | "f_asin" | "f_acos" | "f_sqrt" | "f_floor" | "f_ceil" | "f_round" | "f_abs" | "f_exp" | "f_log" => {
                let x = self.arg_or(args, 0, "0.0");
                let math_fn = match fn_name {
                    "f_abs" => "fabs",
                    other => &other[2..],
                };
                self.emit_ln(&format!("{} = {}((double)({}));", tn, math_fn, x));
            }
            "arca_alloc" | "arca_lin_alloc" => {
                let n = self.arg_or(args, 0, "0");
                if target.is_some() { self.emit_ln(&format!("{} = arca_lin_alloc((int64_t)({}));", tn, n)); }
                else { self.emit_ln(&format!("(void)arca_lin_alloc((int64_t)({}));", n)); }
            }
            "arca_arena_mark" | "arca_lin_mark" => {
                if target.is_some() { self.emit_ln(&format!("{} = arca_lin_mark();", tn)); }
            }
            "arca_arena_reset" | "arca_lin_reset" => {
                let m = self.arg_or(args, 0, "0");
                self.emit_ln(&format!("arca_lin_reset((int64_t)({}));", m));
            }
            "arca_mem_heap_ptr" => {
                if target.is_some() { self.emit_ln(&format!("{} = arca_lin_heap_ptr();", tn)); }
            }
            "arca_mem_zero" => {
                let (p, n) = (self.arg_or(args, 0, "0"), self.arg_or(args, 1, "0"));
                self.emit_ln(&format!("memset((void*)(uintptr_t)({}), 0, (size_t)({}));", p, n));
            }
            "arca_mem_copy" => {
                let (d, s, n) = (self.arg_or(args, 0, "0"), self.arg_or(args, 1, "0"), self.arg_or(args, 2, "0"));
                self.emit_ln(&format!("memmove((void*)(uintptr_t)({}), (const void*)(uintptr_t)({}), (size_t)({}));", d, s, n));
            }
            "arca_mem_store_f32" => {
                let (p, v) = (self.arg_or(args, 0, "0"), self.arg_or(args, 1, "0.0"));
                self.emit_ln(&format!("{{ float _mv = (float)({}); memcpy((void*)(uintptr_t)({}), &_mv, sizeof(float)); }}", v, p));
            }
            "arca_mem_load_f32" => {
                let p = self.arg_or(args, 0, "0");
                if target.is_some() {
                    self.emit_ln(&format!("{{ float _mv = 0.0f; memcpy(&_mv, (const void*)(uintptr_t)({}), sizeof(float)); {} = (double)_mv; }}", p, tn));
                }
            }
            "arca_mem_store_f64" => {
                let (p, v) = (self.arg_or(args, 0, "0"), self.arg_or(args, 1, "0.0"));
                self.emit_ln(&format!("{{ double _mv = (double)({}); memcpy((void*)(uintptr_t)({}), &_mv, sizeof(double)); }}", v, p));
            }
            "arca_mem_load_f64" => {
                let p = self.arg_or(args, 0, "0");
                if target.is_some() {
                    self.emit_ln(&format!("{{ double _mv = 0.0; memcpy(&_mv, (const void*)(uintptr_t)({}), sizeof(double)); {} = _mv; }}", p, tn));
                }
            }
            "arca_mem_store_i32" => {
                let (p, v) = (self.arg_or(args, 0, "0"), self.arg_or(args, 1, "0"));
                self.emit_ln(&format!("{{ int32_t _mv = (int32_t)({}); memcpy((void*)(uintptr_t)({}), &_mv, sizeof(int32_t)); }}", v, p));
            }
            "arca_mem_load_i32" => {
                let p = self.arg_or(args, 0, "0");
                if target.is_some() {
                    self.emit_ln(&format!("{{ int32_t _mv = 0; memcpy(&_mv, (const void*)(uintptr_t)({}), sizeof(int32_t)); {} = (int64_t)_mv; }}", p, tn));
                }
            }
            "arca_mem_store_u32" => {
                let (p, v) = (self.arg_or(args, 0, "0"), self.arg_or(args, 1, "0"));
                self.emit_ln(&format!("{{ uint32_t _mv = (uint32_t)({}); memcpy((void*)(uintptr_t)({}), &_mv, sizeof(uint32_t)); }}", v, p));
            }
            "arca_mem_load_u32" => {
                let p = self.arg_or(args, 0, "0");
                if target.is_some() {
                    self.emit_ln(&format!("{{ uint32_t _mv = 0; memcpy(&_mv, (const void*)(uintptr_t)({}), sizeof(uint32_t)); {} = (int64_t)_mv; }}", p, tn));
                }
            }
            "arca_mem_store_u8" => {
                let (p, v) = (self.arg_or(args, 0, "0"), self.arg_or(args, 1, "0"));
                self.emit_ln(&format!("*((uint8_t*)(uintptr_t)({})) = (uint8_t)(({}) & 0xFF);", p, v));
            }
            "arca_mem_load_u8" => {
                let p = self.arg_or(args, 0, "0");
                if target.is_some() {
                    self.emit_ln(&format!("{} = (int64_t)(*((const uint8_t*)(uintptr_t)({})));", tn, p));
                }
            }
            "arca_f32_bits" => {
                let v = self.arg_or(args, 0, "0.0");
                if target.is_some() { self.emit_ln(&format!("{} = arca_f32_bits((double)({}));", tn, v)); }
            }
            "f_atan2" | "f_pow" => {
                let (x, y) = (self.arg_or(args, 0, "0.0"), self.arg_or(args, 1, "0.0"));
                let math_fn = &fn_name[2..];
                self.emit_ln(&format!("{} = {}((double)({}), (double)({}));", tn, math_fn, x, y));
            }
            "f_min" | "f_max" => {
                let (a, b) = (self.arg_or(args, 0, "0.0"), self.arg_or(args, 1, "0.0"));
                let cmp = if fn_name == "f_min" { "<" } else { ">" };
                self.emit_ln(&format!("{} = ((double)({}) {} (double)({})) ? (double)({}) : (double)({});", tn, a, cmp, b, a, b));
            }
            "f_clamp" => {
                let (x, lo, hi) = (self.arg_or(args, 0, "0.0"), self.arg_or(args, 1, "0.0"), self.arg_or(args, 2, "0.0"));
                self.emit_ln(&format!(
                    "{} = ((double)({}) < (double)({})) ? (double)({}) : (((double)({}) > (double)({})) ? (double)({}) : (double)({}));",
                    tn, x, lo, lo, x, hi, hi, x
                ));
            }
            "__arca_bool_to_str" => {
                let v = self.arg_or(args, 0, "0");
                self.emit_ln(&format!("{} = arca_bool_to_str((int32_t){});", tn, v));
            }
            "__arca_starts_with" => {
                let (s, p) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "\"\""));
                self.emit_ln(&format!("{} = arca_starts_with((const char*){}, (const char*){});", tn, s, p));
            }
            "__arca_str_rfind" => {
                let s = self.arg_or(args, 0, "\"\"");
                let c = if args.len() > 1 {
                    let raw = self.emit_air_value_str(&args[1]);
                    if raw.len() > 2 && raw.starts_with('"') {
                        format!("'{}'", raw.as_bytes()[1] as char)
                    } else {
                        raw
                    }
                } else {
                    "'\\0'".to_string()
                };
                self.emit_ln(&format!("{} = arca_str_rfind((const char*){}, {});", tn, s, c));
            }
            "__arca_str_slice" => {
                let (s, start) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "0"));
                self.emit_ln(&format!("{} = (int64_t)arca_str_slice((const char*){}, (int){});", tn, s, start));
            }
            "arca_str_slice" => {
                let (s, start) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "0"));
                self.emit_ln(&format!("{} = (const char*)arca_str_slice((const char*){}, (int32_t){});", tn, s, start));
            }
            "__arca_str_trim" => {
                let s = self.arg_or(args, 0, "\"\"");
                self.emit_ln(&format!("{} = arca_str_trim((const char*){});", tn, s));
            }
            "__arca_str_contains" => {
                let (s, sub) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "\"\""));
                self.emit_ln(&format!("{} = arca_str_contains((const char*){}, (const char*){});", tn, s, sub));
            }
            "__arca_ends_with" => {
                let (s, suffix) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "\"\""));
                self.emit_ln(&format!("{} = arca_ends_with((const char*){}, (const char*){});", tn, s, suffix));
            }
            "split" | "arca_str_split" => {
                let (s, d, idx) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "\"\""), self.arg_or(args, 2, "0"));
                self.emit_ln(&format!("{} = (int64_t)arca_str_split((const char*){}, (const char*){}, (int){});", tn, s, d, idx));
            }
            "replace" | "arca_str_replace" => {
                let (s, f, tv) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "\"\""), self.arg_or(args, 2, "\"\""));
                self.emit_ln(&format!("{} = (int64_t)arca_str_replace((const char*){}, (const char*){}, (const char*){});", tn, s, f, tv));
            }
            "format" | "arca_str_format" => {
                let (fmt, arg) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "\"\""));
                self.emit_ln(&format!("{} = (const char*)arca_str_format((const char*){}, (const char*){});", tn, fmt, arg));
            }
            "sqrt" | "sin" | "cos" | "abs" | "log" | "exp" | "floor" | "ceil" | "round" => {
                let x = self.arg_or(args, 0, "0");
                let math_fn = if fn_name == "abs" { "fabs" } else { fn_name };
                self.emit_ln(&format!("{} = (int64_t){}((double){});", tn, math_fn, x));
            }
            "pow" => {
                let (x, y) = (self.arg_or(args, 0, "0"), self.arg_or(args, 1, "0"));
                self.emit_ln(&format!("{} = (int64_t)pow((double){}, (double){});", tn, x, y));
            }
            "rand" => self.emit_ln(&format!("{} = (int64_t)rand();", tn)),
            "min" | "max" => {
                let (a, b) = (self.arg_or(args, 0, "0"), self.arg_or(args, 1, "0"));
                let cmp = if fn_name == "min" { "<" } else { ">" };
                self.emit_ln(&format!("{} = {} {} {} ? {} : {};", tn, a, cmp, b, a, b));
            }
            "clamp" => {
                let (x, lo, hi) = (self.arg_or(args, 0, "0"), self.arg_or(args, 1, "0"), self.arg_or(args, 2, "0"));
                self.emit_ln(&format!("{} = {} < {} ? {} : ({} > {} ? {} : {});", tn, x, lo, lo, x, hi, hi, x));
            }
            "random_range" => {
                let (lo, hi) = (self.arg_or(args, 0, "0"), self.arg_or(args, 1, "0"));
                self.emit_ln(&format!("{} = (int64_t)({} + (double)rand() / (double)RAND_MAX * (double)({} - {}));", tn, lo, hi, lo));
            }
            "env_get" | "arca_env_get" => {
                let name = self.arg_or(args, 0, "\"\"");
                self.emit_ln(&format!("{} = arca_env_get((const char*){});", tn, name));
            }
            "env" => {
                let name = self.arg_or(args, 0, "\"\"");
                self.emit_ln(&format!("{} = (const char*)arca_env_get((const char*){});", tn, name));
            }
            "env_set" => {
                let (name, val) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "\"\""));
                self.emit_ln(&format!("arca_env_set((const char*){}, (const char*){});", name, val));
            }
            "current_dir" => self.emit_ln(&format!("{} = (const char*)arca_current_dir();", tn)),
            "stdin_read_line" => self.emit_ln(&format!("{} = (const char*)arca_stdin_read_line();", tn)),
            "stdout_write" | "stderr_write" => {
                let s = self.arg_or(args, 0, "\"\"");
                self.emit_ln(&format!("arca_{}((const char*){});", fn_name, s));
            }
            "exit" => {
                let code = self.arg_or(args, 0, "0");
                self.emit_ln(&format!("arca_exit({});", code));
            }
            "arch" => self.emit_ln(&format!("{} = (const char*)arca_os_arch();", tn)),
            "cpu_count" => self.emit_ln(&format!("{} = (int32_t)arca_os_cpu_count();", tn)),
            "info" | "warn" | "error" | "debug" => {
                let msg = self.arg_or(args, 0, "\"\"");
                self.emit_ln(&format!("arca_print_string({});", msg));
                self.emit_ln("putchar('\\n');");
            }
            "File.open" | "arca_fs_open" => {
                let (p, m) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "\"r\""));
                self.emit_ln(&format!("{} = arca_fs_open((const char*){}, (const char*){});", tn, p, m));
            }
            "fs_exists" | "fs_remove" | "arca_fs_mkdir" | "arca_fs_rmdir" => {
                let cfn = if fn_name.starts_with("arca_") { fn_name.to_string() } else { format!("arca_{}", fn_name) };
                let path = self.arg_or(args, 0, "\"\"");
                self.emit_ln(&format!("{} = {}((const char*){});", tn, cfn, path));
            }
            "fs_metadata" | "arca_fs_read_dir" => {
                let cfn = if fn_name.starts_with("arca_") { fn_name.to_string() } else { format!("arca_{}", fn_name) };
                let path = self.arg_or(args, 0, "\"\"");
                self.emit_ln(&format!("{} = (int64_t){}((const char*){});", tn, cfn, path));
            }
            "fs_rename" | "fs_copy" => {
                let (a, b) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "\"\""));
                self.emit_ln(&format!("{} = arca_{}((const char*){}, (const char*){});", tn, fn_name, a, b));
            }
            "path_extension" | "arca_path_extension" | "path_filename" | "arca_path_filename"
            | "path_parent" | "arca_path_parent" | "path_normalize" | "arca_path_normalize" => {
                let cfn = if fn_name.starts_with("arca_") { fn_name.to_string() } else { format!("arca_{}", fn_name) };
                let path = self.arg_or(args, 0, "\"\"");
                self.emit_ln(&format!("{} = (const char*){}((const char*){});", tn, cfn, path));
            }
            "path_join" | "arca_path_join" => {
                let (a, b) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "\"\""));
                self.emit_ln(&format!("{} = (const char*)arca_path_join((const char*){}, (const char*){});", tn, a, b));
            }
            "json_stringify" => {
                let s = self.arg_or(args, 0, "\"\"");
                self.emit_ln(&format!("{} = (const char*)arca_json_stringify((const char*){});", tn, s));
            }
            "parse" | "arca_json_parse" => {
                let (s, k) = (self.arg_or(args, 0, "\"\""), self.arg_or(args, 1, "\"\""));
                self.emit_ln(&format!("{} = (int64_t)arca_json_parse((const char*){}, (const char*){});", tn, s, k));
            }
            "serve" => self.emit_serve_call(target, args),
            n if n.ends_with(".to_header") || n.ends_with("_to_header") => self.emit_cookie_header(target, args),
            n if n.ends_with(".post") || n.ends_with(".get") || n.ends_with(".put") || n.ends_with(".delete")
                || n.ends_with("_post") || n.ends_with("_get") || n.ends_with("_put") || n.ends_with("_delete") =>
            {
                self.emit_prefix_route(target, args);
            }
            "Response.ok" | "Response.text" | "Response.html" | "Response.json"
            | "Response.not_found" | "Response.bad_request" | "Response.internal_error"
            | "Response.redirect" => {
                if target.is_some() { self.emit_ln(&format!("{} = 0;", tn)); }
            }
            _ => return false,
        }
        true
    }

    fn emit_serve_call(&mut self, target: &Option<RegisterId>, args: &[AirValue]) {
        let port = if args.len() == 1 {
            match &args[0] {
                AirValue::ConstInt(n) => n.to_string(),
                AirValue::Register(r) => {
                    let mut p = "3000".to_string();
                    if let Some((_, fields)) = self.struct_inits.get(r) {
                        for (fn_, fv) in fields {
                            if fn_ == "port" { p = self.emit_air_value_str(fv); }
                        }
                    }
                    p
                }
                other => self.emit_air_value_str(other),
            }
        } else {
            "3000".to_string()
        };
        if let Some(t) = target.and_then(|t| self.var_names.get(&t).cloned()) {
            self.emit_ln(&format!("{} = arca_std_http_serve({});", t, port));
        } else {
            self.emit_ln(&format!("arca_std_http_serve({});", port));
        }
    }

    fn emit_cookie_header(&mut self, target: &Option<RegisterId>, args: &[AirValue]) {
        let tn = self.target_name(target);
        if let Some(arg) = args.first() {
            if let AirValue::Register(self_reg) = self.resolve(arg) {
                let (mut name, mut value) = ("\"\"".to_string(), "\"\"".to_string());
                if let Some((_, fields)) = self.struct_inits.get(&self_reg) {
                    for (fn_, fv) in fields {
                        if fn_ == "name" { name = self.emit_air_value_str(fv); }
                        if fn_ == "value" { value = self.emit_air_value_str(fv); }
                    }
                }
                self.emit_ln(&format!("{} = (const char*)arca_str_format2(\"Set-Cookie: {{}}={{}}\", {}, {});", tn, name, value));
            } else {
                self.emit_ln(&format!("{} = (const char*)\"\";", tn));
            }
        }
    }

    fn emit_prefix_route(&mut self, target: &Option<RegisterId>, args: &[AirValue]) {
        let tn = self.target_name(target);
        if let Some(arg) = args.first() {
            if let AirValue::Register(self_reg) = self.resolve(arg) {
                let mut prefix = "\"\"".to_string();
                if let Some((_, fields)) = self.struct_inits.get(&self_reg) {
                    for (fn_, fv) in fields {
                        if fn_ == "prefix" { prefix = self.emit_air_value_str(fv); }
                    }
                }
                let path = self.arg_or(args, 1, "\"\"");
                self.emit_ln(&format!("{} = (const char*)arca_str_format2(\"{{}}/{{}}\", {}, {});", tn, prefix, path));
            } else {
                self.emit_ln(&format!("{} = (const char*)\"\";", tn));
            }
        }
    }
}
