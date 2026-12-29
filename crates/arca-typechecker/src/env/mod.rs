//! Type checking environment and symbol scope stack.

mod primitives;
mod stdlib_types;

use crate::types::{FnType, PrimitiveType, Type};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct Scope {
    pub bindings: HashMap<String, Type>,
    pub mut_bindings: HashSet<String>,
}

impl Scope {
    pub fn new() -> Self {
        Self {
            bindings: HashMap::new(),
            mut_bindings: HashSet::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TypeEnv {
    scopes: Vec<Scope>,
    pub structs: HashMap<String, Type>,
    pub enums: HashMap<String, HashMap<String, i64>>,
    pub enum_payloads: HashMap<String, HashMap<String, Type>>,
    pub functions: HashMap<String, FnType>,
    pub current_struct: Option<String>,
}

impl TypeEnv {
    pub fn new() -> Self {
        let mut env = Self {
            scopes: vec![Scope::new()],
            structs: HashMap::new(),
            enums: HashMap::new(),
            enum_payloads: HashMap::new(),
            functions: HashMap::new(),
            current_struct: None,
        };
        env.register_primitives();
        env.register_stdlib_types();
        env
    }

    pub fn push_scope(&mut self) {
        self.scopes.push(Scope::new());
    }

    pub fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    pub fn insert_var(&mut self, name: String, ty: Type) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.bindings.insert(name, ty);
        }
    }

    pub fn insert_var_mut(&mut self, name: String, ty: Type, is_mut: bool) {
        if let Some(scope) = self.scopes.last_mut() {
            if is_mut {
                scope.mut_bindings.insert(name.clone());
            } else {
                scope.mut_bindings.remove(&name);
            }
            scope.bindings.insert(name, ty);
        }
    }

    pub fn is_var_mut(&self, name: &str) -> bool {
        for scope in self.scopes.iter().rev() {
            if scope.bindings.contains_key(name) {
                return scope.mut_bindings.contains(name);
            }
        }
        false
    }

    pub fn lookup_var(&self, name: &str) -> Option<Type> {
        for scope in self.scopes.iter().rev() {
            if let Some(ty) = scope.bindings.get(name) {
                return Some(ty.clone());
            }
        }
        None
    }

    pub fn lookup_type_annotation(&self, type_str: &str) -> Type {
        match type_str {
            "i8" => Type::Primitive(PrimitiveType::I8),
            "i16" => Type::Primitive(PrimitiveType::I16),
            "i32" => Type::Primitive(PrimitiveType::I32),
            "i64" => Type::Primitive(PrimitiveType::I64),
            "u8" => Type::Primitive(PrimitiveType::U8),
            "u16" => Type::Primitive(PrimitiveType::U16),
            "u32" => Type::Primitive(PrimitiveType::U32),
            "u64" => Type::Primitive(PrimitiveType::U64),
            "f32" => Type::Primitive(PrimitiveType::F32),
            "f64" | "number" => Type::Primitive(PrimitiveType::F64),
            "bool" | "boolean" => Type::Primitive(PrimitiveType::Bool),
            "string" => Type::Primitive(PrimitiveType::String),
            "char" => Type::Primitive(PrimitiveType::Char),
            "void" | "null" => Type::Primitive(PrimitiveType::Void),
            "Self" => {
                if let Some(sname) = &self.current_struct {
                    self.structs.get(sname).cloned().unwrap_or(Type::Unknown)
                } else {
                    Type::Unknown
                }
            }
            "c_void_ptr" => Type::Primitive(PrimitiveType::Void),
            custom => self.structs.get(custom).cloned().unwrap_or(Type::Unknown),
        }
    }
}
