//! Call normalization from Arca built-in/stdlib methods to runtime function names.

use super::{AirBuilder, LoweringCtx};
use crate::nodes::{AirInstruction, AirValue};
use arca_typechecker::{PrimitiveType, Type};
use std::collections::HashMap;

impl AirBuilder {
    pub(crate) fn normalize_call(&mut self, callee_name: &str, method_obj: Option<AirValue>, args: &[AirValue]) -> (String, Vec<AirValue>) {
        let is_method = |name: &str| -> bool {
            callee_name == name || callee_name.ends_with(&format!(".{}", name))
        };
        let with_obj = |args2: &[AirValue], obj_ref: &Option<AirValue>| -> Vec<AirValue> {
            let mut v = Vec::new();
            if let Some(ref obj) = *obj_ref { v.push(obj.clone()); }
            v.extend_from_slice(args2);
            v
        };

        const DIRECT_METHOD_MAP: &[(&str, &str)] = &[
            ("to_string", "__arca_int_to_str"),
            ("starts_with", "__arca_starts_with"),
            ("parse_int", "__arca_parse_int"),
            ("rfind", "__arca_str_rfind"),
            ("slice", "__arca_str_slice"),
            ("trim", "__arca_str_trim"),
            ("contains", "__arca_str_contains"),
            ("ends_with", "__arca_ends_with"),
            ("is_empty", "__arca_str_is_empty"),
            ("at", "__arca_str_at"),
            ("to_i32", "__arca_parse_int"),
            ("split", "__arca_str_split"),
            ("lines", "__arca_str_lines"),
            ("find", "__arca_str_find"),
            ("lower", "__arca_str_lower"),
            ("to_lower", "__arca_str_lower"),
            ("upper", "__arca_str_upper"),
            ("to_upper", "__arca_str_upper"),
            ("repeat", "__arca_str_repeat"),
            ("count", "__arca_str_count"),
        ];
        for &(m, target) in DIRECT_METHOD_MAP {
            if is_method(m) {
                return (target.to_string(), with_obj(args, &method_obj));
            }
        }
        if is_method("to_i64") {
            if method_obj.is_some() {
                return ("__arca_parse_int".to_string(), with_obj(args, &method_obj));
            }
            return ("__arca_f64_to_i64".to_string(), args.to_vec());
        }
        if callee_name == "to_f64" && method_obj.is_none() {
            return ("__arca_i64_to_f64".to_string(), args.to_vec());
        }
        if is_method("len") && !callee_name.contains("Vec.") && !callee_name.contains("File.") {
            return ("arca_str_len".to_string(), with_obj(args, &method_obj));
        }

        const EXACT_MAP: &[(&str, &str)] = &[
            ("Vec.get", "arca_vec_get"),
            ("Vec.len", "arca_vec_len"),
            ("Vec.push", "arca_vec_push"),
            ("Future.create", "arca_future_create"),
            ("Future.complete", "arca_future_complete"),
            ("Future.wait", "arca_future_await"),
            ("File.read", "file_read"),
            ("File.write", "file_write"),
            ("File.copy", "file_copy"),
            ("File.exists", "file_exists"),
            ("File.remove", "file_remove"),
            ("File.mkdir", "file_mkdir"),
            ("File.rename", "file_rename"),
            ("File.append", "file_append"),
            ("File.metadata", "fs_metadata"),
            ("Path.join", "path_join"),
            ("Path.parent", "path_parent"),
            ("Path.filename", "path_filename"),
            ("Path.extension", "path_extension"),
            ("Result.ok", "arca_result_ok"),
            ("Result.err", "arca_result_err"),
            ("Result.is_ok", "arca_result_is_ok"),
            ("Result.unwrap", "arca_result_unwrap"),
            ("Option.is_some", "arca_option_is_some"),
            ("Option.unwrap", "arca_result_unwrap"),
            ("Channel.new", "arca_channel_create"),
            ("Ok", "arca_result_ok"),
            ("Err", "arca_result_err"),
            ("Some", "arca_option_some"),
        ];
        for &(exact, target) in EXACT_MAP {
            if callee_name == exact {
                return (target.to_string(), args.to_vec());
            }
        }

        if is_method("push") { return ("vec_push_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("pop") && !callee_name.contains("Vec.") { return ("vec_pop_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("get") && !callee_name.contains("Vec.") && !callee_name.contains("Router.") && !callee_name.contains("env_get") {
            return ("vec_get_m".to_string(), with_obj(args, &method_obj));
        }
        if is_method("insert") { return ("vec_insert_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("remove") && !callee_name.contains("File.") { return ("vec_remove_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("clear") { return ("vec_clear_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("set") { return ("map_set_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("has") { return ("map_has_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("parse") || is_method("value") { return ("arca_json_parse".to_string(), with_obj(args, &method_obj)); }
        if is_method("stringify") || is_method("pretty") { return ("json_stringify".to_string(), with_obj(args, &method_obj)); }
        if is_method("post") { return ("router_post_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("get") && !callee_name.contains("env_get") { return ("router_get_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("put") && !callee_name.contains("env_get") { return ("router_put_m".to_string(), with_obj(args, &method_obj)); }
        if is_method("delete") { return ("router_delete_m".to_string(), with_obj(args, &method_obj)); }

        if is_method("now") { return ("arca_time_ns".to_string(), vec![]); }
        if is_method("pid") { return ("arca_process_pid".to_string(), with_obj(args, &method_obj)); }
        if is_method("cwd") { return ("current_dir".to_string(), with_obj(args, &method_obj)); }
        if is_method("home") { return ("arca_env_get".to_string(), vec![AirValue::ConstString("HOME".to_string())]); }
        if is_method("arch") { return ("arch".to_string(), with_obj(args, &method_obj)); }
        if is_method("cpu_count") { return ("cpu_count".to_string(), with_obj(args, &method_obj)); }
        if is_method("hostname") { return ("__arca_hostname".to_string(), with_obj(args, &method_obj)); }
        if is_method("username") { return ("__arca_username".to_string(), with_obj(args, &method_obj)); }
        if is_method("to_be") || is_method("to_equal") { return ("__arca_assert_eq".to_string(), with_obj(args, &method_obj)); }
        if is_method("to_throw") { return ("__arca_assert_throw".to_string(), with_obj(args, &method_obj)); }
        if is_method("to_match_snapshot") { return ("__arca_match_snapshot".to_string(), with_obj(args, &method_obj)); }
        if is_method("send") { return ("arca_channel_send".to_string(), with_obj(args, &method_obj)); }
        if is_method("recv") { return ("arca_channel_recv".to_string(), with_obj(args, &method_obj)); }

        if let Some(dot) = callee_name.rfind('.') {
            let enum_name = &callee_name[..dot];
            let variant = &callee_name[dot + 1..];
            if let Some(vmap) = self.enum_map.get(enum_name) {
                if let Some(&tag) = vmap.get(variant) {
                    if !args.is_empty() {
                        // Payload-carrying variants lower to a tagged struct value
                        // ({ tag, i, f, s }); the call site expands the marker below.
                        return (
                            "__enum_struct_init".to_string(),
                            vec![AirValue::ConstString(enum_name.to_string()), AirValue::ConstInt(tag)]
                                .into_iter()
                                .chain(args.to_vec())
                                .collect(),
                        );
                    }
                    if self.enum_payloads.get(enum_name).is_some() {
                        // A payload-less variant of a payload-carrying enum still needs
                        // the struct representation so both use one ABI.
                        return (
                            "__enum_struct_init".to_string(),
                            vec![AirValue::ConstString(enum_name.to_string()), AirValue::ConstInt(tag)],
                        );
                    }
                    return ("__enum_tag".to_string(), vec![AirValue::ConstInt(tag)]);
                }
            }
        }
        (callee_name.to_string(), with_obj(args, &method_obj))
    }

    /// Lowers a payload-carrying enum variant construction into a tagged struct
    /// value: `args = [enum_name, tag, payload?]` -> StructInit { tag, i, f, s }.
    /// All four slots are always written so the C struct is fully defined.
    pub(crate) fn emit_enum_struct_init(&mut self, args: &[AirValue], ctx: &mut LoweringCtx) -> AirValue {
        let (enum_name, tag, payload) = match args {
            [AirValue::ConstString(name), AirValue::ConstInt(tag)] => (name.clone(), *tag, None),
            [AirValue::ConstString(name), AirValue::ConstInt(tag), payload @ ..] if payload.len() == 1 => {
                (name.clone(), *tag, Some(payload[0].clone()))
            }
            _ => return AirValue::ConstInt(0),
        };
        let slot_value = payload.unwrap_or(AirValue::ConstInt(0));
        let is_string = match &slot_value {
            AirValue::ConstString(_) => true,
            AirValue::Register(r) => matches!(ctx.reg_types.get(r), Some(Type::Primitive(PrimitiveType::String))),
            _ => false,
        };
        let is_float = match &slot_value {
            AirValue::ConstFloat(_) => true,
            AirValue::Register(r) => matches!(
                ctx.reg_types.get(r),
                Some(Type::Primitive(PrimitiveType::F32 | PrimitiveType::F64))
            ),
            _ => false,
        };
        let target = self.fresh_reg();
        ctx.current.push(AirInstruction::StructInit {
            target,
            struct_name: enum_name.clone(),
            fields: vec![
                ("tag".to_string(), AirValue::ConstInt(tag)),
                ("i".to_string(), if is_string || is_float { AirValue::ConstInt(0) } else { slot_value.clone() }),
                ("f".to_string(), if is_float { slot_value.clone() } else { AirValue::ConstFloat(0.0) }),
                ("s".to_string(), if is_string { slot_value.clone() } else { AirValue::ConstString(String::new()) }),
            ],
        });
        ctx.reg_structs.insert(target, enum_name.clone());
        ctx.reg_types.insert(target, Type::Struct {
            name: enum_name,
            fields: HashMap::new(),
            methods: HashMap::new(),
        });
        AirValue::Register(target)
    }
}
