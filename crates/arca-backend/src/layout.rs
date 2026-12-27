//! C99-compatible ABI Struct & Type Layout Engine for Cranelift (`sizeof`, alignment, nested offsets).
//!
//! Guarantees binary-identical struct layouts between Cranelift-compiled Arca code
//! and `libarca_rt.a` (`arca_glist_*`, `arca_gmap_*`, `ArcaErrorUnion`, `ArcaClosure`).

use arca_ast::TypeAnnotation;
use arca_typechecker::{PrimitiveType, Type};
use cranelift_codegen::ir::types;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct FieldLayout {
    pub name: String,
    pub offset: u32,
    pub size: u32,
    pub align: u32,
    pub is_aggregate: bool,
    pub struct_name: Option<String>,
    pub is_string: bool,
    pub cl_ty: types::Type,
}

#[derive(Debug, Clone)]
pub struct StructLayout {
    pub name: String,
    pub size: u32,
    pub align: u32,
    pub fields: Vec<FieldLayout>,
}

impl StructLayout {
    pub fn field(&self, name: &str) -> Option<&FieldLayout> {
        self.fields.iter().find(|f| f.name == name)
    }
}

#[derive(Debug, Clone)]
pub struct ElemLayout {
    pub size: u32,
    pub align: u32,
    pub is_aggregate: bool,
    pub struct_name: Option<String>,
    pub is_string: bool,
    pub cl_ty: types::Type,
}

pub struct LayoutTable {
    pub ptr_ty: types::Type,
    pub ptr_size: u32,
    pub structs: HashMap<String, StructLayout>,
    pub plain_enums: HashSet<String>,
}

pub fn align_up(offset: u32, align: u32) -> u32 {
    let a = align.max(1);
    (offset + a - 1) & !(a - 1)
}

impl LayoutTable {
    /// Universal `ArcaErrorUnion` C99 layout: `{ bool is_err; (7 pad) int64_t ok; intptr_t err; }`.
    pub const EU_SIZE: u32 = 24;
    pub const EU_ALIGN: u32 = 8;
    pub const EU_OFF_IS_ERR: i32 = 0;
    pub const EU_OFF_OK: i32 = 8;
    pub const EU_OFF_ERR: i32 = 16;

    pub fn build(
        struct_defs: &HashMap<String, Vec<(String, TypeAnnotation)>>,
        plain_enums: &[String],
        ptr_ty: types::Type,
    ) -> Self {
        let ptr_size = (ptr_ty.bits() / 8) as u32;
        let enum_set: HashSet<String> = plain_enums.iter().cloned().collect();
        let mut tbl = Self {
            ptr_ty,
            ptr_size,
            structs: HashMap::new(),
            plain_enums: enum_set,
        };
        let mut names: Vec<String> = struct_defs.keys().cloned().collect();
        names.sort();
        for name in names {
            let mut visiting = HashSet::new();
            tbl.compute_struct(&name, struct_defs, &mut visiting);
        }
        tbl
    }

    fn compute_struct(
        &mut self,
        name: &str,
        defs: &HashMap<String, Vec<(String, TypeAnnotation)>>,
        visiting: &mut HashSet<String>,
    ) -> Option<StructLayout> {
        if let Some(existing) = self.structs.get(name) {
            return Some(existing.clone());
        }
        if !visiting.insert(name.to_string()) {
            return None;
        }
        let Some(fields_ast) = defs.get(name) else {
            visiting.remove(name);
            return None;
        };

        let mut offset: u32 = 0;
        let mut max_align: u32 = 1;
        let mut fields = Vec::with_capacity(fields_ast.len());

        for (fname, ann) in fields_ast {
            let fl = self.layout_annotation(ann, defs, visiting);
            offset = align_up(offset, fl.align);
            max_align = max_align.max(fl.align);
            fields.push(FieldLayout {
                name: fname.clone(),
                offset,
                size: fl.size,
                align: fl.align,
                is_aggregate: fl.is_aggregate,
                struct_name: fl.struct_name,
                is_string: fl.is_string,
                cl_ty: fl.cl_ty,
            });
            offset += fl.size;
        }

        // Empty structs in C99/Arca occupy 1 byte (`int8_t _empty` or 8-byte slot)
        let size = if fields.is_empty() {
            8
        } else {
            align_up(offset, max_align).max(1)
        };
        let layout = StructLayout {
            name: name.to_string(),
            size,
            align: max_align,
            fields,
        };
        visiting.remove(name);
        self.structs.insert(name.to_string(), layout.clone());
        Some(layout)
    }

    fn layout_annotation(
        &mut self,
        ann: &TypeAnnotation,
        defs: &HashMap<String, Vec<(String, TypeAnnotation)>>,
        visiting: &mut HashSet<String>,
    ) -> ElemLayout {
        match ann {
            TypeAnnotation::Named(n) => self.layout_named(n, defs, visiting),
            TypeAnnotation::Generic { name, .. } => {
                if name == "Result" || name == "Option" {
                    ElemLayout {
                        size: Self::EU_SIZE,
                        align: Self::EU_ALIGN,
                        is_aggregate: true,
                        struct_name: None,
                        is_string: false,
                        cl_ty: self.ptr_ty,
                    }
                } else {
                    self.layout_named(name, defs, visiting)
                }
            }
            TypeAnnotation::ErrorUnion { .. } => ElemLayout {
                size: Self::EU_SIZE,
                align: Self::EU_ALIGN,
                is_aggregate: true,
                struct_name: None,
                is_string: false,
                cl_ty: self.ptr_ty,
            },
            _ => ElemLayout {
                size: self.ptr_size,
                align: self.ptr_size,
                is_aggregate: false,
                struct_name: None,
                is_string: false,
                cl_ty: self.ptr_ty,
            },
        }
    }

    fn layout_named(
        &mut self,
        n: &str,
        defs: &HashMap<String, Vec<(String, TypeAnnotation)>>,
        visiting: &mut HashSet<String>,
    ) -> ElemLayout {
        match n {
            "void" => ElemLayout { size: 0, align: 1, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I64 },
            "bool" | "i8" | "u8" | "char" => ElemLayout { size: 1, align: 1, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I8 },
            "i16" | "u16" => ElemLayout { size: 2, align: 2, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I16 },
            "i32" | "u32" => ElemLayout { size: 4, align: 4, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I32 },
            "f32" => ElemLayout { size: 4, align: 4, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::F32 },
            "f64" => ElemLayout { size: 8, align: 8, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::F64 },
            "string" | "str" => ElemLayout { size: self.ptr_size, align: self.ptr_size, is_aggregate: false, struct_name: None, is_string: true, cl_ty: self.ptr_ty },
            "i64" | "u64" | "int" | "usize" | "isize" => ElemLayout { size: 8, align: 8, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I64 },
            other => {
                if self.plain_enums.contains(other) {
                    return ElemLayout { size: 4, align: 4, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I32 };
                }
                if let Some(sl) = self.compute_struct(other, defs, visiting) {
                    return ElemLayout {
                        size: sl.size,
                        align: sl.align,
                        is_aggregate: true,
                        struct_name: Some(sl.name),
                        is_string: false,
                        cl_ty: self.ptr_ty,
                    };
                }
                ElemLayout { size: 8, align: 8, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I64 }
            }
        }
    }

    pub fn struct_layout(&self, name: &str) -> Option<&StructLayout> {
        self.structs.get(name)
    }

    /// Resolve a `Type` from AIR into its ABI element layout.
    pub fn layout_of_type(&self, ty: &Type) -> ElemLayout {
        match ty {
            Type::Primitive(PrimitiveType::Void) => ElemLayout { size: 0, align: 1, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I64 },
            Type::Primitive(PrimitiveType::Bool | PrimitiveType::I8 | PrimitiveType::U8 | PrimitiveType::Char) => {
                ElemLayout { size: 1, align: 1, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I8 }
            }
            Type::Primitive(PrimitiveType::I16 | PrimitiveType::U16) => {
                ElemLayout { size: 2, align: 2, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I16 }
            }
            Type::Primitive(PrimitiveType::I32 | PrimitiveType::U32) => {
                ElemLayout { size: 4, align: 4, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I32 }
            }
            Type::Primitive(PrimitiveType::F32) => {
                ElemLayout { size: 4, align: 4, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::F32 }
            }
            Type::Primitive(PrimitiveType::F64) => {
                ElemLayout { size: 8, align: 8, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::F64 }
            }
            Type::Primitive(PrimitiveType::String) => {
                ElemLayout { size: self.ptr_size, align: self.ptr_size, is_aggregate: false, struct_name: None, is_string: true, cl_ty: self.ptr_ty }
            }
            Type::ErrorUnion(_) => ElemLayout {
                size: Self::EU_SIZE,
                align: Self::EU_ALIGN,
                is_aggregate: true,
                struct_name: None,
                is_string: false,
                cl_ty: self.ptr_ty,
            },
            Type::Struct { name, .. } => {
                if self.plain_enums.contains(name) {
                    return ElemLayout { size: 4, align: 4, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I32 };
                }
                if let Some(sl) = self.structs.get(name) {
                    return ElemLayout {
                        size: sl.size,
                        align: sl.align,
                        is_aggregate: true,
                        struct_name: Some(sl.name.clone()),
                        is_string: false,
                        cl_ty: self.ptr_ty,
                    };
                }
                ElemLayout { size: self.ptr_size, align: self.ptr_size, is_aggregate: false, struct_name: None, is_string: false, cl_ty: self.ptr_ty }
            }
            Type::Fn(_) | Type::Reference { .. } => {
                ElemLayout { size: self.ptr_size, align: self.ptr_size, is_aggregate: false, struct_name: None, is_string: false, cl_ty: self.ptr_ty }
            }
            _ => ElemLayout { size: 8, align: 8, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I64 },
        }
    }

    /// Resolve a type string argument passed to `__arca_sizeof`, `__arca_glist_*`, `__arca_gmap_*`.
    pub fn layout_of_intrinsic_type(&self, raw: &str) -> ElemLayout {
        let t = raw.trim();
        match t {
            "void" => ElemLayout { size: 0, align: 1, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I64 },
            "bool" | "i8" | "u8" | "char" => ElemLayout { size: 1, align: 1, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I8 },
            "i16" | "u16" => ElemLayout { size: 2, align: 2, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I16 },
            "i32" | "u32" => ElemLayout { size: 4, align: 4, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I32 },
            "f32" => ElemLayout { size: 4, align: 4, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::F32 },
            "f64" => ElemLayout { size: 8, align: 8, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::F64 },
            "string" | "str" | "const char*" => ElemLayout { size: self.ptr_size, align: self.ptr_size, is_aggregate: false, struct_name: None, is_string: true, cl_ty: self.ptr_ty },
            "i64" | "u64" | "int" => ElemLayout { size: 8, align: 8, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I64 },
            other => {
                if let Some(sl) = self.structs.get(other) {
                    return ElemLayout {
                        size: sl.size,
                        align: sl.align,
                        is_aggregate: true,
                        struct_name: Some(sl.name.clone()),
                        is_string: false,
                        cl_ty: self.ptr_ty,
                    };
                }
                // Handle mangled generic struct names (`Foo<Bar>` -> `Foo__Bar`)
                let mangled = other.replace('<', "__").replace('>', "").replace(", ", "__").replace(',', "__");
                if let Some(sl) = self.structs.get(&mangled) {
                    return ElemLayout {
                        size: sl.size,
                        align: sl.align,
                        is_aggregate: true,
                        struct_name: Some(sl.name.clone()),
                        is_string: false,
                        cl_ty: self.ptr_ty,
                    };
                }
                if self.plain_enums.contains(other) {
                    return ElemLayout { size: 4, align: 4, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I32 };
                }
                ElemLayout { size: 8, align: 8, is_aggregate: false, struct_name: None, is_string: false, cl_ty: types::I64 }
            }
        }
    }

    pub fn is_aggregate_type(&self, ty: &Type) -> bool {
        self.layout_of_type(ty).is_aggregate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nested_c99_struct_layout() {
        let mut defs = HashMap::new();
        defs.insert(
            "Inner".to_string(),
            vec![
                ("flag".to_string(), TypeAnnotation::Named("bool".into())),
                ("val".to_string(), TypeAnnotation::Named("f64".into())),
            ],
        );
        defs.insert(
            "Outer".to_string(),
            vec![
                ("id".to_string(), TypeAnnotation::Named("i64".into())),
                ("inner".to_string(), TypeAnnotation::Named("Inner".into())),
                ("active".to_string(), TypeAnnotation::Named("bool".into())),
            ],
        );
        let tbl = LayoutTable::build(&defs, &[], types::I64);
        let inner = tbl.struct_layout("Inner").unwrap();
        assert_eq!(inner.size, 16);
        assert_eq!(inner.field("flag").unwrap().offset, 0);
        assert_eq!(inner.field("val").unwrap().offset, 8);

        let outer = tbl.struct_layout("Outer").unwrap();
        assert_eq!(outer.field("id").unwrap().offset, 0);
        assert_eq!(outer.field("inner").unwrap().offset, 8);
        assert_eq!(outer.field("inner").unwrap().size, 16);
        assert!(outer.field("inner").unwrap().is_aggregate);
        assert_eq!(outer.field("active").unwrap().offset, 24);
        assert_eq!(outer.size, 32);
    }
}
