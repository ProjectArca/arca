//! Standard library struct signatures, method wrappers, and module namespace bindings.

use super::TypeEnv;
use crate::types::{FnType, PrimitiveType, Type};
use std::collections::HashMap;

impl TypeEnv {
    pub(crate) fn register_stdlib_types(&mut self) {
        let i64_ty = Type::Primitive(PrimitiveType::I64);
        let string_ty = Type::Primitive(PrimitiveType::String);

        let string_string_i32_fn = FnType {
            params: vec![string_ty.clone(), string_ty.clone(), Type::Primitive(PrimitiveType::I32)],
            return_type: Box::new(string_ty.clone()),
        };
        let string_3_fn = FnType {
            params: vec![string_ty.clone(), string_ty.clone(), string_ty.clone()],
            return_type: Box::new(string_ty.clone()),
        };
        for name in ["arca_str_split", "split", "__arca_str_find", "__arca_str_count"] {
            self.functions.insert(name.into(), string_string_i32_fn.clone());
        }
        self.functions.insert("arca_str_replace".into(), string_3_fn.clone());
        self.functions.insert("replace".into(), string_3_fn);

        let string_i64_to_string = FnType {
            params: vec![string_ty.clone(), i64_ty.clone()],
            return_type: Box::new(string_ty.clone()),
        };
        self.functions.insert("arca_str_slice".into(), string_i64_to_string.clone());
        self.functions.insert("__arca_str_at".into(), string_i64_to_string.clone());
        self.functions.insert("__arca_str_repeat".into(), string_i64_to_string);

        let str_to_i64 = FnType { params: vec![string_ty.clone()], return_type: Box::new(i64_ty.clone()) };
        self.functions.insert("arca_str_len".into(), str_to_i64.clone());
        self.functions.insert("__arca_str_is_empty".into(), str_to_i64);

        let i64_to_i32 = FnType { params: vec![i64_ty.clone()], return_type: Box::new(Type::Primitive(PrimitiveType::I32)) };
        self.functions.insert("arca_fs_mkdir".into(), i64_to_i32.clone());
        self.functions.insert("arca_fs_rmdir".into(), i64_to_i32);

        // Method-style collection wrappers
        let i64_to_void = FnType { params: vec![i64_ty.clone()], return_type: Box::new(Type::Primitive(PrimitiveType::Void)) };
        let i64_i64_void = FnType { params: vec![i64_ty.clone(), i64_ty.clone()], return_type: Box::new(Type::Primitive(PrimitiveType::Void)) };
        let i64_i64_i64 = FnType { params: vec![i64_ty.clone(), i64_ty.clone()], return_type: Box::new(i64_ty.clone()) };
        self.functions.insert("vec_push_m".into(), i64_i64_void.clone());
        self.functions.insert("vec_get_m".into(), i64_i64_i64.clone());
        self.functions.insert("vec_pop_m".into(), FnType { params: vec![i64_ty.clone()], return_type: Box::new(i64_ty.clone()) });
        self.functions.insert("vec_insert_m".into(), FnType {
            params: vec![i64_ty.clone(), i64_ty.clone(), i64_ty.clone()],
            return_type: Box::new(Type::Primitive(PrimitiveType::Void)),
        });
        self.functions.insert("vec_remove_m".into(), i64_i64_void.clone());
        self.functions.insert("vec_clear_m".into(), i64_to_void.clone());
        self.functions.insert("map_set_m".into(), FnType {
            params: vec![i64_ty.clone(), i64_ty.clone(), i64_ty.clone()],
            return_type: Box::new(Type::Primitive(PrimitiveType::Void)),
        });
        self.functions.insert("map_has_m".into(), i64_i64_i64);
        self.functions.insert("set_insert_m".into(), i64_i64_void);

        let router_m = FnType { params: vec![i64_ty.clone(), string_ty.clone()], return_type: Box::new(string_ty.clone()) };
        for name in ["router_post_m", "router_get_m", "router_put_m", "router_delete_m"] {
            self.functions.insert(name.into(), router_m.clone());
        }

        // Assertion API
        self.structs.insert("Expect".into(), Type::Struct {
            name: "Expect".into(),
            fields: vec![("value".into(), i64_ty.clone())].into_iter().collect(),
            methods: vec![
                ("to_be".into(), FnType { params: vec![i64_ty.clone()], return_type: Box::new(Type::Primitive(PrimitiveType::Void)) }),
                ("to_equal".into(), FnType { params: vec![i64_ty.clone()], return_type: Box::new(Type::Primitive(PrimitiveType::Void)) }),
                ("to_throw".into(), FnType { params: vec![], return_type: Box::new(Type::Primitive(PrimitiveType::Void)) }),
                ("to_match_snapshot".into(), FnType { params: vec![], return_type: Box::new(Type::Primitive(PrimitiveType::Void)) }),
            ].into_iter().collect(),
        });
        self.functions.insert("expect".into(), FnType { params: vec![i64_ty.clone()], return_type: Box::new(i64_ty.clone()) });
        self.functions.insert("__arca_assert_eq".into(), FnType {
            params: vec![i64_ty.clone(), i64_ty.clone()],
            return_type: Box::new(Type::Primitive(PrimitiveType::Void)),
        });
        self.functions.insert("__arca_assert_throw".into(), i64_to_void.clone());
        self.functions.insert("__arca_match_snapshot".into(), i64_to_void);

        self.structs.insert("Iterator".into(), Type::Struct {
            name: "Iterator".into(),
            fields: vec![("handle".into(), i64_ty.clone())].into_iter().collect(),
            methods: vec![
                ("filter".into(), FnType { params: vec![i64_ty.clone()], return_type: Box::new(i64_ty.clone()) }),
                ("map".into(), FnType { params: vec![i64_ty.clone()], return_type: Box::new(i64_ty.clone()) }),
                ("take".into(), FnType { params: vec![i64_ty.clone()], return_type: Box::new(i64_ty.clone()) }),
                ("skip".into(), FnType { params: vec![i64_ty.clone()], return_type: Box::new(i64_ty.clone()) }),
                ("collect".into(), FnType { params: vec![], return_type: Box::new(i64_ty.clone()) }),
                ("reduce".into(), FnType { params: vec![i64_ty.clone(), i64_ty.clone()], return_type: Box::new(i64_ty.clone()) }),
                ("enumerate".into(), FnType { params: vec![], return_type: Box::new(i64_ty.clone()) }),
            ].into_iter().collect(),
        });

        self.structs.insert("Channel".into(), Type::Struct {
            name: "Channel".into(),
            fields: HashMap::new(),
            methods: vec![
                ("new".into(), FnType { params: vec![i64_ty.clone()], return_type: Box::new(i64_ty.clone()) }),
                ("send".into(), FnType { params: vec![i64_ty.clone()], return_type: Box::new(Type::Primitive(PrimitiveType::Void)) }),
                ("recv".into(), FnType { params: vec![], return_type: Box::new(i64_ty) }),
            ].into_iter().collect(),
        });

        self.structs.insert("Request".into(), Type::Struct {
            name: "Request".into(),
            fields: vec![
                ("method".into(), string_ty.clone()),
                ("path".into(), string_ty.clone()),
                ("url".into(), string_ty.clone()),
            ].into_iter().collect(),
            methods: vec![
                ("param".into(), FnType { params: vec![string_ty.clone()], return_type: Box::new(string_ty.clone()) }),
                ("query".into(), FnType { params: vec![string_ty.clone()], return_type: Box::new(string_ty.clone()) }),
                ("header".into(), FnType { params: vec![string_ty.clone()], return_type: Box::new(string_ty.clone()) }),
            ].into_iter().collect(),
        });

        self.structs.insert("Response".into(), Type::Struct {
            name: "Response".into(),
            fields: vec![
                ("status".into(), Type::Primitive(PrimitiveType::I32)),
                ("content_type".into(), string_ty.clone()),
                ("body".into(), string_ty.clone()),
            ].into_iter().collect(),
            methods: HashMap::new(),
        });

        self.structs.insert("Router".into(), Type::Struct {
            name: "Router".into(),
            fields: vec![("prefix".into(), string_ty.clone())].into_iter().collect(),
            methods: ["post", "get", "put", "delete"].into_iter().map(|m| {
                (m.into(), FnType { params: vec![string_ty.clone()], return_type: Box::new(string_ty.clone()) })
            }).collect(),
        });

        self.structs.insert("Cookie".into(), Type::Struct {
            name: "Cookie".into(),
            fields: vec![("name".into(), string_ty.clone()), ("value".into(), string_ty.clone())].into_iter().collect(),
            methods: vec![
                ("to_header".into(), FnType { params: vec![], return_type: Box::new(string_ty.clone()) }),
            ].into_iter().collect(),
        });

        self.structs.insert("Middleware".into(), Type::Struct {
            name: "Middleware".into(),
            fields: vec![("name".into(), string_ty)].into_iter().collect(),
            methods: HashMap::new(),
        });

        for binding in [
            "serve", "log", "crypto", "gzip", "zstd", "math", "mem", "hash", "json", "os",
            "process", "time", "Process", "Command", "Directory", "TcpStream", "UdpSocket",
            "SocketAddr", "Headers", "Cookie", "Middleware", "WebSocket", "SSE", "Expect",
            "Path", "Future", "Vec", "Result", "Option", "VectorStore", "RAGEngine", "Tensor",
            "Dataset", "Tokenizer", "Embedding", "InferenceModel", "Vector", "Matrix", "Task",
            "Value", "Object", "Instant", "Duration", "Timer", "ArenaAllocator", "Pool",
            "Arena", "File", "TcpListener", "Array", "Map", "Set", "c",
        ] {
            self.insert_var(binding.into(), Type::Unknown);
        }
    }
}
