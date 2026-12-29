//! Core built-in functions and runtime primitive signatures.

use super::TypeEnv;
use crate::types::{FnType, PrimitiveType, Type};
use std::collections::HashMap;

impl TypeEnv {
    pub(crate) fn register_primitives(&mut self) {
        let mut arena_methods = HashMap::new();
        arena_methods.insert(
            "new".into(),
            FnType {
                params: Vec::new(),
                return_type: Box::new(Type::Struct {
                    name: "Arena".into(),
                    fields: HashMap::new(),
                    methods: HashMap::new(),
                }),
            },
        );
        self.structs.insert(
            "Arena".into(),
            Type::Struct { name: "Arena".into(), fields: HashMap::new(), methods: arena_methods },
        );

        let void_fn = FnType { params: Vec::new(), return_type: Box::new(Type::Primitive(PrimitiveType::Void)) };
        for name in ["generateTable", "process", "println", "print", "panic", "assert"] {
            self.functions.insert(name.into(), void_fn.clone());
        }

        let int_fn = FnType {
            params: vec![Type::Primitive(PrimitiveType::I32)],
            return_type: Box::new(Type::Primitive(PrimitiveType::I32)),
        };
        self.functions.insert("serve".into(), int_fn.clone());
        self.functions.insert("arca_std_http_serve".into(), int_fn.clone());

        let time_fn = FnType { params: Vec::new(), return_type: Box::new(Type::Primitive(PrimitiveType::I64)) };
        for name in ["Instant.now", "now", "elapsed_ms", "elapsed_ns", "unix_ms", "arca_unix_ms"] {
            self.functions.insert(name.into(), time_fn.clone());
        }

        let i64_to_i64 = FnType {
            params: vec![Type::Primitive(PrimitiveType::I64)],
            return_type: Box::new(Type::Primitive(PrimitiveType::I64)),
        };
        let i64_to_f64 = FnType {
            params: vec![Type::Primitive(PrimitiveType::I64)],
            return_type: Box::new(Type::Primitive(PrimitiveType::F64)),
        };
        let i64_i64_to_void = FnType {
            params: vec![Type::Primitive(PrimitiveType::I64), Type::Primitive(PrimitiveType::I64)],
            return_type: Box::new(Type::Primitive(PrimitiveType::Void)),
        };
        let i64_f64_to_void = FnType {
            params: vec![Type::Primitive(PrimitiveType::I64), Type::Primitive(PrimitiveType::F64)],
            return_type: Box::new(Type::Primitive(PrimitiveType::Void)),
        };
        let i64_3_to_void = FnType {
            params: vec![
                Type::Primitive(PrimitiveType::I64),
                Type::Primitive(PrimitiveType::I64),
                Type::Primitive(PrimitiveType::I64),
            ],
            return_type: Box::new(Type::Primitive(PrimitiveType::Void)),
        };
        let void_to_i64 = FnType {
            params: Vec::new(),
            return_type: Box::new(Type::Primitive(PrimitiveType::I64)),
        };
        let i64_to_void = FnType {
            params: vec![Type::Primitive(PrimitiveType::I64)],
            return_type: Box::new(Type::Primitive(PrimitiveType::Void)),
        };
        // Linear scratch arena & raw memory load/store intrinsics
        self.functions.insert("arca_lin_mark".into(), void_to_i64.clone());
        self.functions.insert("arca_arena_mark".into(), void_to_i64.clone());
        self.functions.insert("arca_mem_heap_ptr".into(), void_to_i64);
        self.functions.insert("arca_lin_alloc".into(), i64_to_i64.clone());
        self.functions.insert("arca_alloc".into(), i64_to_i64.clone());
        self.functions.insert("arca_lin_reset".into(), i64_to_void.clone());
        self.functions.insert("arca_arena_reset".into(), i64_to_void);
        self.functions.insert("arca_mem_zero".into(), i64_i64_to_void.clone());
        self.functions.insert("arca_mem_copy".into(), i64_3_to_void);
        for name in ["arca_mem_load_u8", "arca_mem_load_u32", "arca_mem_load_i32"] {
            self.functions.insert(name.into(), i64_to_i64.clone());
        }
        for name in ["arca_mem_store_u8", "arca_mem_store_u32", "arca_mem_store_i32"] {
            self.functions.insert(name.into(), i64_i64_to_void.clone());
        }
        for name in ["arca_mem_load_f32", "arca_mem_load_f64"] {
            self.functions.insert(name.into(), i64_to_f64.clone());
        }
        for name in ["arca_mem_store_f32", "arca_mem_store_f64"] {
            self.functions.insert(name.into(), i64_f64_to_void.clone());
        }
        self.functions.insert("Ok".into(), i64_to_i64.clone());
        self.functions.insert("Err".into(), i64_to_i64.clone());

        let str_to_i64 = FnType {
            params: vec![Type::Primitive(PrimitiveType::String)],
            return_type: Box::new(Type::Primitive(PrimitiveType::I64)),
        };
        for name in ["__arca_parse_int", "parse_int", "__arca_parse_i64", "arca_parse_i64", "parse_i64"] {
            self.functions.insert(name.into(), str_to_i64.clone());
        }

        self.functions.insert(
            "fail".into(),
            FnType {
                params: vec![Type::Primitive(PrimitiveType::String)],
                return_type: Box::new(Type::ErrorUnion(vec![Type::Unknown, Type::Primitive(PrimitiveType::String)])),
            },
        );
        for name in ["Some", "arca_result_ok", "arca_result_err", "arca_option_some", "__arca_throw", "arca_result_unwrap"] {
            self.functions.insert(name.into(), i64_to_i64.clone());
        }

        let i64_to_i32 = FnType {
            params: vec![Type::Primitive(PrimitiveType::I64)],
            return_type: Box::new(Type::Primitive(PrimitiveType::I32)),
        };
        self.functions.insert("arca_result_is_ok".into(), i64_to_i32.clone());
        self.functions.insert("arca_option_is_some".into(), i64_to_i32.clone());
        self.functions.insert("__arca_get_last_error".into(), FnType {
            params: Vec::new(),
            return_type: Box::new(Type::Primitive(PrimitiveType::I64)),
        });
        self.functions.insert("__arca_clear_last_error".into(), void_fn.clone());

        // std/math
        let math_i64_fn = FnType {
            params: vec![Type::Primitive(PrimitiveType::I64)],
            return_type: Box::new(Type::Primitive(PrimitiveType::I64)),
        };
        let math_i64_i64_fn = FnType {
            params: vec![Type::Primitive(PrimitiveType::I64), Type::Primitive(PrimitiveType::I64)],
            return_type: Box::new(Type::Primitive(PrimitiveType::I64)),
        };
        let math_i64_i64_i64_fn = FnType {
            params: vec![Type::Primitive(PrimitiveType::I64), Type::Primitive(PrimitiveType::I64), Type::Primitive(PrimitiveType::I64)],
            return_type: Box::new(Type::Primitive(PrimitiveType::I64)),
        };
        for name in ["sqrt", "sin", "cos", "abs", "floor", "ceil", "round", "log", "exp"] {
            self.functions.insert(name.into(), math_i64_fn.clone());
        }
        for name in ["pow", "min", "max", "random_range"] {
            self.functions.insert(name.into(), math_i64_i64_fn.clone());
        }
        self.functions.insert("clamp".into(), math_i64_i64_i64_fn);
        self.functions.insert("rand".into(), FnType {
            params: Vec::new(),
            return_type: Box::new(Type::Primitive(PrimitiveType::I64)),
        });

        // Floating-point math & numeric cast intrinsics
        let f64_ty = Type::Primitive(PrimitiveType::F64);
        let i64_ty_p = Type::Primitive(PrimitiveType::I64);
        let f64_to_f64 = FnType {
            params: vec![f64_ty.clone()],
            return_type: Box::new(f64_ty.clone()),
        };
        let f64_f64_to_f64 = FnType {
            params: vec![f64_ty.clone(), f64_ty.clone()],
            return_type: Box::new(f64_ty.clone()),
        };
        let f64_3_to_f64 = FnType {
            params: vec![f64_ty.clone(), f64_ty.clone(), f64_ty.clone()],
            return_type: Box::new(f64_ty.clone()),
        };
        for name in [
            "f_sin", "f_cos", "f_tan", "f_asin", "f_acos", "f_sqrt", "f_floor", "f_ceil",
            "f_round", "f_abs", "f_exp", "f_log",
        ] {
            self.functions.insert(name.into(), f64_to_f64.clone());
        }
        for name in ["f_atan2", "f_pow", "f_min", "f_max"] {
            self.functions.insert(name.into(), f64_f64_to_f64.clone());
        }
        self.functions.insert("f_clamp".into(), f64_3_to_f64);
        self.functions.insert(
            "to_i64".into(),
            FnType {
                params: vec![f64_ty.clone()],
                return_type: Box::new(i64_ty_p.clone()),
            },
        );
        self.functions.insert(
            "to_f64".into(),
            FnType {
                params: vec![i64_ty_p.clone()],
                return_type: Box::new(f64_ty.clone()),
            },
        );
        // Linear memory & arena intrinsics (zero-copy WASM buffers & frame arenas)
        let void_ty = Type::Primitive(PrimitiveType::Void);
        self.functions.insert(
            "arca_alloc".into(),
            FnType { params: vec![i64_ty_p.clone()], return_type: Box::new(i64_ty_p.clone()) },
        );
        for name in ["arca_arena_mark", "arca_mem_heap_ptr"] {
            self.functions.insert(
                name.into(),
                FnType { params: vec![], return_type: Box::new(i64_ty_p.clone()) },
            );
        }
        self.functions.insert(
            "arca_arena_reset".into(),
            FnType { params: vec![i64_ty_p.clone()], return_type: Box::new(void_ty.clone()) },
        );
        self.functions.insert(
            "arca_mem_zero".into(),
            FnType { params: vec![i64_ty_p.clone(), i64_ty_p.clone()], return_type: Box::new(void_ty.clone()) },
        );
        self.functions.insert(
            "arca_mem_copy".into(),
            FnType {
                params: vec![i64_ty_p.clone(), i64_ty_p.clone(), i64_ty_p.clone()],
                return_type: Box::new(void_ty.clone()),
            },
        );
        for name in ["arca_mem_store_f32", "arca_mem_store_f64"] {
            self.functions.insert(
                name.into(),
                FnType { params: vec![i64_ty_p.clone(), f64_ty.clone()], return_type: Box::new(void_ty.clone()) },
            );
        }
        for name in ["arca_mem_load_f32", "arca_mem_load_f64"] {
            self.functions.insert(
                name.into(),
                FnType { params: vec![i64_ty_p.clone()], return_type: Box::new(f64_ty.clone()) },
            );
        }
        for name in ["arca_mem_store_i32", "arca_mem_store_u32", "arca_mem_store_u8"] {
            self.functions.insert(
                name.into(),
                FnType { params: vec![i64_ty_p.clone(), i64_ty_p.clone()], return_type: Box::new(void_ty.clone()) },
            );
        }
        for name in ["arca_mem_load_i32", "arca_mem_load_u32", "arca_mem_load_u8"] {
            self.functions.insert(
                name.into(),
                FnType { params: vec![i64_ty_p.clone()], return_type: Box::new(i64_ty_p.clone()) },
            );
        }
        self.functions.insert(
            "arca_f32_bits".into(),
            FnType { params: vec![f64_ty.clone()], return_type: Box::new(i64_ty_p) },
        );
        self.functions.insert(
            "parse_f64".into(),
            FnType {
                params: vec![Type::Primitive(PrimitiveType::String)],
                return_type: Box::new(f64_ty.clone()),
            },
        );
        self.functions.insert(
            "f64_to_str".into(),
            FnType {
                params: vec![f64_ty],
                return_type: Box::new(Type::Primitive(PrimitiveType::String)),
            },
        );

        // std/fs, std/path, std/encoding, std/net
        let string_fn = FnType {
            params: vec![Type::Primitive(PrimitiveType::String)],
            return_type: Box::new(Type::Primitive(PrimitiveType::String)),
        };
        let string_to_i32 = FnType {
            params: vec![Type::Primitive(PrimitiveType::String)],
            return_type: Box::new(Type::Primitive(PrimitiveType::I32)),
        };
        let string_string_to_i32 = FnType {
            params: vec![Type::Primitive(PrimitiveType::String), Type::Primitive(PrimitiveType::String)],
            return_type: Box::new(Type::Primitive(PrimitiveType::I32)),
        };
        let string_string_to_string = FnType {
            params: vec![Type::Primitive(PrimitiveType::String), Type::Primitive(PrimitiveType::String)],
            return_type: Box::new(Type::Primitive(PrimitiveType::String)),
        };

        for name in ["file_read", "File.read", "Path.parent", "Path.filename", "Path.extension",
                     "hex_encode", "urlencode", "urldecode", "Json.stringify", "json_stringify",
                     "env_get", "fs_exists", "fs_remove", "fs_metadata", "path_extension",
                     "path_filename", "path_parent", "path_normalize", "arca_json_parse", "parse",
                     "__arca_str_lines", "__arca_str_lower", "__arca_str_upper", "__arca_hostname", "__arca_username"] {
            self.functions.insert(name.into(), string_fn.clone());
        }
        for name in ["file_remove", "file_mkdir", "file_exists", "File.exists", "File.remove", "File.mkdir"] {
            self.functions.insert(name.into(), string_to_i32.clone());
        }
        for name in ["file_write", "file_append", "file_copy", "file_rename",
                     "File.write", "File.copy", "File.rename", "File.append", "fs_rename", "fs_copy"] {
            self.functions.insert(name.into(), string_string_to_i32.clone());
        }
        for name in ["Path.join", "Json.value", "path_join", "arca_str_format", "format"] {
            self.functions.insert(name.into(), string_string_to_string.clone());
        }
        self.functions.insert("File.metadata".into(), str_to_i64.clone());

        for name in ["Result.ok", "Result.is_ok", "Result.unwrap", "Option.is_some", "Option.unwrap", "Future.wait", "Vec.len", "arca_vec_len"] {
            self.functions.insert(name.into(), i64_to_i64.clone());
        }
        self.functions.insert("Result.err".into(), str_to_i64.clone());
        self.functions.insert("Future.create".into(), time_fn.clone());
        let i64_i64_void_fn = FnType {
            params: vec![Type::Primitive(PrimitiveType::I64), Type::Primitive(PrimitiveType::I64)],
            return_type: Box::new(Type::Primitive(PrimitiveType::Void)),
        };
        self.functions.insert("Future.complete".into(), i64_i64_void_fn.clone());
        self.functions.insert("Vec.get".into(), math_i64_i64_fn.clone());
        self.functions.insert("Vec.push".into(), math_i64_i64_fn.clone());
        self.functions.insert("arca_vec_get".into(), math_i64_i64_fn.clone());
        self.functions.insert("arca_vec_push".into(), i64_i64_void_fn);

        self.functions.insert("tcp_listen".into(), int_fn.clone());
        self.functions.insert("tcp_accept".into(), int_fn.clone());
        self.functions.insert("TcpListener.bind".into(), int_fn.clone());
        self.functions.insert("Channel.new".into(), int_fn.clone());
        self.functions.insert("tcp_recv".into(), FnType {
            params: vec![Type::Primitive(PrimitiveType::I32)],
            return_type: Box::new(Type::Primitive(PrimitiveType::String)),
        });
        self.functions.insert("arca_tcp_connect".into(), FnType {
            params: vec![Type::Primitive(PrimitiveType::String), Type::Primitive(PrimitiveType::I32)],
            return_type: Box::new(Type::Primitive(PrimitiveType::I32)),
        });

        let info_fn = FnType {
            params: vec![Type::Primitive(PrimitiveType::String)],
            return_type: Box::new(Type::Primitive(PrimitiveType::Void)),
        };
        for name in ["info", "warn", "error", "debug", "stdout_write", "stderr_write"] {
            self.functions.insert(name.into(), info_fn.clone());
        }
        let uuid_fn = FnType { params: Vec::new(), return_type: Box::new(Type::Primitive(PrimitiveType::String)) };
        for name in ["arch", "current_dir", "stdin_read_line", "arca_fs_read_dir"] {
            self.functions.insert(name.into(), uuid_fn.clone());
        }
        self.functions.insert("File.open".into(), FnType {
            params: vec![Type::Primitive(PrimitiveType::String), Type::Primitive(PrimitiveType::String)],
            return_type: Box::new(Type::Primitive(PrimitiveType::I64)),
        });
        self.functions.insert("File.close".into(), FnType {
            params: Vec::new(),
            return_type: Box::new(Type::Primitive(PrimitiveType::I32)),
        });
        self.functions.insert("Task.yield_now".into(), void_fn);
        self.functions.insert("cpu_count".into(), time_fn);
        self.functions.insert("env".into(), str_to_i64.clone());
        self.functions.insert("env_set".into(), FnType {
            params: vec![Type::Primitive(PrimitiveType::String), Type::Primitive(PrimitiveType::String)],
            return_type: Box::new(Type::Primitive(PrimitiveType::I64)),
        });
        let sleep_fn = FnType {
            params: vec![Type::Primitive(PrimitiveType::I64)],
            return_type: Box::new(Type::Primitive(PrimitiveType::Void)),
        };
        self.functions.insert("sleep".into(), sleep_fn.clone());
        self.functions.insert("exit".into(), sleep_fn);
    }
}
