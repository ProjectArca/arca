//! C type resolution and AIR value formatting helpers.

use crate::{CodeGenerator, UNIVERSAL_EU};
use arca_air::{AirInstruction, AirValue, RegisterId};
use arca_ast::BinaryOp;
use arca_typechecker::{FnType, PrimitiveType, Type};
use std::collections::HashMap;

impl CodeGenerator {
    pub(crate) fn type_to_c(&self, ty: &Type) -> String {
        match ty {
            Type::Primitive(p) => match p {
                PrimitiveType::I8 => "int8_t".into(),
                PrimitiveType::I16 => "int16_t".into(),
                PrimitiveType::I32 => "int32_t".into(),
                PrimitiveType::I64 => "int64_t".into(),
                PrimitiveType::U8 => "uint8_t".into(),
                PrimitiveType::U16 => "uint16_t".into(),
                PrimitiveType::U32 => "uint32_t".into(),
                PrimitiveType::U64 => "uint64_t".into(),
                PrimitiveType::F32 => "float".into(),
                PrimitiveType::F64 => "double".into(),
                PrimitiveType::Bool => "bool".into(),
                PrimitiveType::String => "const char*".into(),
                PrimitiveType::Char => "char".into(),
                PrimitiveType::Void => "void".into(),
            },
            Type::Struct { name, .. } => self.p(name),
            Type::Fn(fnt) => self.fn_typedef_name(fnt),
            Type::Reference { .. } => "void*".into(),
            Type::ErrorUnion(v) if v.len() == 2 => self.eu_type_name(&v[0], &v[1]),
            Type::ErrorUnion(_) => UNIVERSAL_EU.into(),
            _ => "int64_t".into(),
        }
    }

    pub(crate) fn intrinsic_c_type(&self, ts: &str) -> String {
        match ts {
            "i8" => "int8_t".into(),
            "i16" => "int16_t".into(),
            "i32" => "int32_t".into(),
            "i64" => "int64_t".into(),
            "u8" => "uint8_t".into(),
            "u16" => "uint16_t".into(),
            "u32" => "uint32_t".into(),
            "u64" => "uint64_t".into(),
            "f32" => "float".into(),
            "f64" | "number" => "double".into(),
            "bool" | "boolean" => "bool".into(),
            "string" => "const char*".into(),
            "char" => "char".into(),
            "void" | "null" => "void".into(),
            other => {
                let p = self.p(other);
                if self.struct_fields.contains_key(&p) || self.struct_defs.contains_key(other) {
                    p
                } else {
                    "int64_t".into()
                }
            }
        }
    }

    /// A C type that holds pointers or function pointers: never widened to `int64_t`.
    pub(crate) fn is_pointer_ctype(t: &str) -> bool {
        t.ends_with('*') || t.starts_with("ArcaFn_")
    }

    pub(crate) fn fn_typedef_name(&self, fnt: &FnType) -> String {
        fn part_tag(cg: &CodeGenerator, ty: &Type) -> String {
            match ty {
                Type::Primitive(p) => format!("{}", p),
                Type::Struct { name, .. } => cg.p(name),
                Type::Fn(inner) => cg.fn_typedef_name(inner),
                Type::Reference { .. } => "ptr".to_string(),
                Type::ErrorUnion(v) if v.len() == 2 => cg.eu_type_name(&v[0], &v[1]),
                _ => "i64".to_string(),
            }
        }
        let ret = part_tag(self, &fnt.return_type);
        let params: Vec<String> = if fnt.params.is_empty() {
            vec!["void".to_string()]
        } else {
            fnt.params.iter().map(|p| part_tag(self, p)).collect()
        };
        format!("ArcaFn_{}__{}", ret, params.join("_"))
    }

    pub(crate) fn is_integral_ctype(t: &str) -> bool {
        matches!(
            t,
            "int8_t" | "int16_t" | "int32_t" | "int64_t" | "uint8_t" | "uint16_t"
                | "uint32_t" | "uint64_t" | "bool" | "char"
        )
    }

    /// C type of the value carried by `val`: `None` when it is not known.
    pub(crate) fn value_ctype(&self, val: &AirValue) -> Option<String> {
        match val {
            AirValue::ConstString(_) => Some("const char*".to_string()),
            AirValue::ConstInt(_) | AirValue::ConstBool(_) => Some("int64_t".to_string()),
            AirValue::ConstFloat(_) => Some("double".to_string()),
            AirValue::FnRef(name) => {
                let ret = self.module_fns.get(name)?.clone();
                let params = self.module_params.get(name)?.clone();
                Some(self.type_to_c(&Type::Fn(FnType { params, return_type: Box::new(ret) })))
            }
            AirValue::Register(r) => self.var_types.get(r).cloned(),
        }
    }

    /// Text to put before a value of C type `from` so that it has type `to`.
    pub(crate) fn cast_to(from: Option<&String>, to: &str) -> String {
        let from = match from {
            Some(f) => f.as_str(),
            None => return String::new(),
        };
        if from == to || to.is_empty() || to == "void" {
            return String::new();
        }
        if Self::is_pointer_ctype(to) {
            return if Self::is_pointer_ctype(from) {
                String::new()
            } else {
                format!("({})(intptr_t)", to)
            };
        }
        if Self::is_integral_ctype(to) {
            if Self::is_integral_ctype(from) {
                if from == to { String::new() } else { format!("({})", to) }
            } else {
                format!("({})(intptr_t)", to)
            }
        } else if to == "double" || to == "float" {
            format!("({})", to)
        } else {
            String::new()
        }
    }

    pub(crate) fn type_for_instr(&self, instr: &AirInstruction) -> String {
        match instr {
            AirInstruction::Alloca { ty, .. } => self.type_to_c(ty),
            AirInstruction::Load { ty, ptr, .. } => {
                let declared = self.var_types.get(ptr).cloned().unwrap_or_else(|| self.type_to_c(ty));
                if declared == "int64_t" { "int64_t".to_string() } else { declared }
            }
            AirInstruction::Binary { op, left, right, .. } => match op {
                BinaryOp::Equal | BinaryOp::NotEqual | BinaryOp::Less | BinaryOp::LessEqual
                | BinaryOp::Greater | BinaryOp::GreaterEqual | BinaryOp::And | BinaryOp::Or => "bool".to_string(),
                BinaryOp::Add => {
                    if is_string_value(left, &self.var_types) || is_string_value(right, &self.var_types) {
                        "const char*".to_string()
                    } else if is_float_value(left, &self.var_types) || is_float_value(right, &self.var_types) {
                        "double".to_string()
                    } else if is_i32_only(left, right, &self.var_types) {
                        "int32_t".to_string()
                    } else {
                        "int64_t".to_string()
                    }
                }
                BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
                    if is_float_value(left, &self.var_types) || is_float_value(right, &self.var_types) {
                        "double".to_string()
                    } else if is_i32_only(left, right, &self.var_types) {
                        "int32_t".to_string()
                    } else {
                        "int64_t".to_string()
                    }
                }
                BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor | BinaryOp::Shl | BinaryOp::Shr => {
                    "int64_t".to_string()
                }
            },
            AirInstruction::Call { fn_name, args, .. } => self.type_for_call(fn_name, args),
            AirInstruction::IndirectCall { ret_type, .. } => self.type_to_c(ret_type),
            AirInstruction::MakeClosure { fn_type, .. } => self.type_to_c(fn_type),
            AirInstruction::StructInit { struct_name, .. } => {
                if struct_name.is_empty() { "int64_t".to_string() } else { self.p(struct_name) }
            }
            AirInstruction::FieldLoad { object, field, .. } => {
                let resolved_obj = match self.resolve(&AirValue::Register(*object)) {
                    AirValue::Register(r) => r,
                    _ => *object,
                };
                if let Some(fty) = self.var_types.get(&resolved_obj).and_then(|t| self.field_c_type(t, field)) {
                    return fty;
                }
                if let Some((_, fields)) = self.struct_inits.get(&resolved_obj) {
                    if let Some((_, val)) = fields.iter().find(|(f, _)| f == field) {
                        return match val {
                            AirValue::ConstString(_) => "const char*".to_string(),
                            AirValue::Register(r) => self.var_types.get(r).cloned().unwrap_or_else(|| "int64_t".to_string()),
                            _ => "int64_t".to_string(),
                        };
                    }
                }
                "int64_t".to_string()
            }
            AirInstruction::Ref { .. } => "void*".to_string(),
            AirInstruction::Deref { .. } => "int64_t".to_string(),
            AirInstruction::Cast { to_ty, .. } => self.type_to_c(to_ty),
            _ => "int64_t".to_string(),
        }
    }

    fn type_for_call(&self, fn_name: &str, args: &[AirValue]) -> String {
        let declared = self.module_fns.get(fn_name).cloned().or_else(|| {
            self.extern_sigs.get(fn_name).map(|(_, ret)| {
                ret.as_ref().map(arca_air::annotation_to_type)
                    .unwrap_or(Type::Primitive(PrimitiveType::Void))
            })
        });
        if let Some(ret_ty) = declared {
            return match ret_ty {
                Type::Primitive(PrimitiveType::Void) => "void".to_string(),
                Type::Primitive(PrimitiveType::String) => "const char*".to_string(),
                Type::Primitive(PrimitiveType::Bool) => "bool".to_string(),
                _ => self.type_to_c(&ret_ty),
            };
        }
        if fn_name == "fail" || fn_name == "__arca_eu_into_err" {
            return self.eu_c_name();
        }
        if fn_name == "__arca_eu_is_err" {
            return "bool".to_string();
        }
        if matches!(
            fn_name,
            "__arca_glist_get" | "__arca_glist_pop" | "__arca_gmap_get" | "__arca_gmap_val_at"
        ) {
            if let Some(AirValue::ConstString(ts)) = args.first() {
                return self.intrinsic_c_type(ts);
            }
        }
        if fn_name == "__arca_sizeof" {
            return "int64_t".to_string();
        }
        if fn_name == "__arca_eu_unwrap" {
            return args.iter().find_map(|a| match a {
                AirValue::Register(r) => self.var_types.get(r)
                    .and_then(|t| self.eu_member_types(t)).map(|(ok, _)| ok),
                _ => None,
            }).unwrap_or_else(|| "int64_t".to_string());
        }
        if is_float_builtin(fn_name) {
            return "double".to_string();
        }
        if is_int_builtin(fn_name) {
            return "int64_t".to_string();
        }
        if is_string_builtin(fn_name) {
            return "const char*".to_string();
        }
        "int64_t".to_string()
    }

    pub(crate) fn emit_air_value(&mut self, val: &AirValue) {
        let s = self.emit_air_value_str(val);
        self.emit(&s);
    }

    pub(crate) fn emit_air_value_str(&self, val: &AirValue) -> String {
        match &self.resolve(val) {
            AirValue::ConstInt(n) => n.to_string(),
            AirValue::ConstFloat(f) => {
                let s = f.to_string();
                if s.contains('.') || s.contains('e') || s.contains('E') {
                    s
                } else {
                    format!("{}.0", s)
                }
            }
            AirValue::ConstBool(b) => if *b { "1".to_string() } else { "0".to_string() },
            AirValue::ConstString(str) => {
                format!("\"{}\"", super::escape_c_string_literal(str))
            }
            AirValue::FnRef(name) => {
                let safe = name.replace('.', "_");
                if name == "main" {
                    self.p("arca_main")
                } else if name.starts_with("__arca_") {
                    safe
                } else {
                    self.p(&safe)
                }
            }
            AirValue::Register(r) => self.var_names.get(r).cloned().unwrap_or_else(|| format!("v{}", r.0)),
        }
    }

    pub(crate) fn eu_c_name(&self) -> String {
        if self.current_eu.is_empty() { UNIVERSAL_EU.to_string() } else { self.current_eu.clone() }
    }

    pub(crate) fn eu_parts(&self, eu: &str) -> (String, String, String) {
        let (ok, err) = self.eu_member_types(eu)
            .unwrap_or_else(|| ("int64_t".to_string(), "intptr_t".to_string()));
        let zero = if self.is_aggregate_type(&ok) { "{0}".to_string() } else { "0".to_string() };
        (ok, err, zero)
    }
}

fn is_float_builtin(fn_name: &str) -> bool {
    matches!(
        fn_name,
        "__arca_i64_to_f64" | "to_f64" | "parse_f64"
            | "f_sin" | "f_cos" | "f_tan" | "f_asin" | "f_acos" | "f_atan2" | "f_sqrt" | "f_pow"
            | "f_floor" | "f_ceil" | "f_round" | "f_abs" | "f_exp" | "f_log"
            | "f_min" | "f_max" | "f_clamp"
            | "arca_mem_load_f32" | "arca_mem_load_f64"
    )
}

fn is_int_builtin(fn_name: &str) -> bool {
    fn_name.starts_with("arca_std_")
        || matches!(
            fn_name,
            "arca_time_ns" | "arca_unix_ms" | "serve" | "arca_parse_int" | "arca_parse_i64"
                | "__arca_parse_i64" | "__arca_f64_to_i64" | "to_i64" | "arca_strcmp"
                | "arca_starts_with" | "arca_str_rfind"
                | "__arca_parse_int" | "__arca_starts_with" | "__arca_str_rfind"
                | "__arca_str_contains" | "__arca_ends_with"
                | "arca_alloc" | "arca_arena_mark" | "arca_mem_heap_ptr"
                | "arca_mem_load_i32" | "arca_mem_load_u32" | "arca_mem_load_u8"
                | "arca_f32_bits"
        )
}

fn is_string_builtin(fn_name: &str) -> bool {
    fn_name.ends_with("_to_str") || fn_name.ends_with("user_json") || fn_name.ends_with("users_json")
        || fn_name.starts_with("build_") || fn_name.starts_with("arca_web_req_method")
        || fn_name.starts_with("arca_web_req_path") || fn_name.starts_with("arca_web_req_query")
        || fn_name.starts_with("arca_web_req_header") || fn_name.starts_with("arca_web_req_body")
        || fn_name.starts_with("arca_path_") || fn_name.starts_with("path_")
        || fn_name.ends_with(".chat") || fn_name.ends_with(".query")
        || fn_name.ends_with(".to_header") || fn_name.ends_with("_to_header")
        || fn_name.ends_with(".post") || fn_name.ends_with(".get")
        || fn_name.ends_with(".put") || fn_name.ends_with(".delete")
        || matches!(
            fn_name,
            "hash" | "list_users" | "__arca_str_trim" | "arca_crypto_sha256_hex"
                | "arca_crypto_hmac_sha256_hex" | "arca_crypto_uuid_v4" | "arca_crypto_random_hex"
                | "arca_crypto_jwt_verify_hs256" | "arca_crypto_b64_encode" | "arca_crypto_b64_decode"
                | "arca_sqlite_errmsg" | "arca_sqlite_col_str" | "arca_web_query_get"
                | "arca_web_mime_type" | "arca_desk_ipc_dispatch" | "arca_web_http_call"
                | "arca_web_json_get" | "arca_web_json_escape" | "arca_web_url_decode"
                | "env_get" | "arca_env_get" | "env" | "stdin_read_line" | "json_stringify"
                | "arca_str_slice" | "arca_strcat" | "arca_int_to_str" | "__arca_str_at"
                | "__arca_str_lower" | "__arca_str_upper" | "__arca_str_repeat" | "__arca_str_lines"
                | "__arca_hostname" | "__arca_username" | "current_dir" | "file_read"
                | "hex_encode" | "urlencode" | "urldecode" | "tcp_recv" | "path_normalize"
        )
}

pub(crate) fn is_external_lib(name: &str) -> bool {
    ["arca_sqlite_", "arca_web_", "arca_crypto_", "arca_ed25519_", "arca_mldsa65_",
     "arca_mlkem768_", "arca_hybrid_", "arca_x25519_", "arca_aead_", "arca_desk_",
     "arca_native_", "arca_frame_", "arca_csprng_"]
        .iter().any(|p| name.starts_with(p))
}

pub(crate) fn is_compiler_builtin(name: &str) -> bool {
    name.starts_with("__arca_")
        || matches!(name, "println" | "print" | "fail" | "__arca_eu_is_err" | "__arca_eu_unwrap")
}

pub(crate) fn legacy_needs_prototype(name: &str) -> bool {
    (!name.starts_with("arca_") || is_external_lib(name))
        && !matches!(
            name,
            "sqrt" | "sin" | "cos" | "abs" | "pow" | "rand" | "min" | "max" | "clamp" | "floor" | "ceil"
                | "round" | "log" | "exp" | "random_range" | "expect" | "sleep" | "env_get"
                | "stdin_read_line" | "fs_exists" | "fs_remove" | "path_extension" | "path_filename"
                | "path_parent" | "path_join" | "exit" | "arca_exit" | "json_stringify" | "env_set"
                | "current_dir" | "stdout_write" | "stderr_write" | "fs_rename" | "fs_copy" | "fs_metadata"
                | "path_normalize" | "file_read" | "file_write" | "file_append" | "file_copy" | "file_rename"
                | "file_remove" | "file_mkdir" | "file_exists" | "hex_encode" | "urlencode" | "urldecode"
                | "tcp_listen" | "tcp_accept" | "tcp_recv"
                | "to_i64" | "to_f64" | "parse_f64" | "f64_to_str"
                | "f_sin" | "f_cos" | "f_tan" | "f_asin" | "f_acos" | "f_atan2" | "f_sqrt" | "f_pow"
                | "f_floor" | "f_ceil" | "f_round" | "f_abs" | "f_exp" | "f_log"
                | "f_min" | "f_max" | "f_clamp"
        )
}

pub(crate) fn extern_return_by_name(name: &str) -> &'static str {
    match name {
        "arca_sqlite_finalize" | "arca_sqlite_close" | "arca_sqlite_pool_release"
        | "arca_frame_arena_reset" | "arca_frame_arena_free" | "arca_desk_destroy" => "void",
        "arca_sqlite_errmsg" | "arca_sqlite_col_str" | "arca_web_query_get" | "arca_web_mime_type"
        | "arca_web_req_method" | "arca_web_req_path" | "arca_web_req_query" | "arca_web_req_header"
        | "arca_web_req_body" | "arca_web_http_call" | "arca_web_json_get" | "arca_web_json_escape"
        | "arca_web_url_decode" | "arca_crypto_sha256_hex" | "arca_crypto_hmac_sha256_hex"
        | "arca_crypto_uuid_v4" | "arca_crypto_random_hex" | "arca_crypto_jwt_verify_hs256"
        | "arca_crypto_b64_encode" | "arca_crypto_b64_decode" | "arca_desk_ipc_dispatch" => "const char*",
        _ => "int64_t",
    }
}

pub(crate) fn is_string_value(val: &AirValue, var_types: &HashMap<RegisterId, String>) -> bool {
    match val {
        AirValue::ConstString(_) => true,
        AirValue::Register(r) => var_types.get(r).map(|t| t == "const char*").unwrap_or(false),
        _ => false,
    }
}

pub(crate) fn is_float_value(val: &AirValue, var_types: &HashMap<RegisterId, String>) -> bool {
    match val {
        AirValue::ConstFloat(_) => true,
        AirValue::Register(r) => var_types.get(r).map(|t| t == "double" || t == "float").unwrap_or(false),
        _ => false,
    }
}

pub(crate) fn is_i32_only(left: &AirValue, right: &AirValue, var_types: &HashMap<RegisterId, String>) -> bool {
    let reg_ty = |v: &AirValue| match v {
        AirValue::Register(r) => var_types.get(r).map(|s| s.as_str()),
        _ => None,
    };
    let lt = reg_ty(left);
    let rt = reg_ty(right);
    (lt == Some("int32_t") || rt == Some("int32_t"))
        && lt != Some("int64_t")
        && rt != Some("int64_t")
}
