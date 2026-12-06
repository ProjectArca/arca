//! C type model for the code generator.
//!
//! Types of call results used to be guessed from function *names* (long allow-lists
//! that had to be extended by hand for every new FFI function). They are now
//! derived from declarations: the AIR signature for user code, the `extern fn`
//! signature for FFI, and the struct definition for fields.

use crate::{CodeGenerator, UNIVERSAL_EU};
use arca_air::{AirInstruction, AirModule, AirValue, annotation_to_type};
use arca_ast::TypeAnnotation;
use arca_hir::HirProgram;
use arca_typechecker::{PrimitiveType, Type};
use std::collections::HashSet;

/// Error-union types with a payload that does not fit an integer: `ArcaEU_<ok>_<err>`.
const EU_PREFIX: &str = "ArcaEU_";

impl CodeGenerator {
    /// Take type information from the program's declarations: struct field
    /// types, `extern fn` signatures, and enum payload layouts.
    pub fn with_hir(mut self, hir: &HirProgram) -> Self {
        self.struct_defs = hir
            .structs
            .iter()
            .map(|(name, s)| {
                let fields = s.fields.iter().map(|f| (f.name.clone(), f.type_ann.clone())).collect();
                (name.clone(), fields)
            })
            .collect();
        self.extern_sigs = hir
            .externs
            .iter()
            .map(|e| {
                let params = e.params.iter().map(|p| p.type_ann.clone()).collect();
                (e.name.clone(), (params, e.return_type.clone()))
            })
            .collect();
        self.enum_payloads = hir.enum_payloads.clone();
        self.plain_enums = hir
            .enums
            .keys()
            .filter(|e| !hir.enum_payloads.contains_key(*e))
            .cloned()
            .collect();
        self
    }

    /// Short tag identifying `ty` inside a generated C type name.
    fn type_tag(&self, ty: &Type) -> Option<String> {
        match ty {
            Type::Primitive(p) => Some(
                match p {
                    PrimitiveType::I8 => "i8",
                    PrimitiveType::I16 => "i16",
                    PrimitiveType::I32 => "i32",
                    PrimitiveType::I64 => "i64",
                    PrimitiveType::U8 => "u8",
                    PrimitiveType::U16 => "u16",
                    PrimitiveType::U32 => "u32",
                    PrimitiveType::U64 => "u64",
                    PrimitiveType::F32 => "f32",
                    PrimitiveType::F64 => "f64",
                    PrimitiveType::Bool => "bool",
                    PrimitiveType::String => "string",
                    PrimitiveType::Char => "char",
                    PrimitiveType::Void => "void",
                }
                .to_string(),
            ),
            Type::Struct { name, .. } => Some(self.p(name)),
            Type::Fn(fnt) => Some(self.fn_typedef_name(fnt)),
            _ => None,
        }
    }

    /// C type of the error union `ok ! err`.
    ///
    /// Signatures whose ok side is an integer share the universal type (the
    /// error travels as `intptr_t`). Any other payload gets a type of its own
    /// so that `.ok` and `.err` have the real C types.
    pub(crate) fn eu_type_name(&self, ok: &Type, err: &Type) -> String {
        let integerish = |t: &Type| {
            matches!(t, Type::Primitive(PrimitiveType::I8 | PrimitiveType::I16 | PrimitiveType::I32
                | PrimitiveType::I64 | PrimitiveType::U8 | PrimitiveType::U16 | PrimitiveType::U32
                | PrimitiveType::U64 | PrimitiveType::Bool))
        };
        match (self.type_tag(ok), self.type_tag(err)) {
            (Some(o), Some(e)) if !integerish(ok) => format!("{}{}_{}", EU_PREFIX, o, e),
            _ => UNIVERSAL_EU.to_string(),
        }
    }

    fn register_eu(&mut self, ty: &Type) {
        let Type::ErrorUnion(variants) = ty else { return };
        if variants.len() != 2 {
            return;
        }
        let name = self.eu_type_name(&variants[0], &variants[1]);
        if name == UNIVERSAL_EU {
            return;
        }
        let ok = match self.type_to_c(&variants[0]) {
            // `void ok` is not valid C; the ok slot is unused for void unions.
            c if c == "void" => "int8_t".to_string(),
            c => c,
        };
        let err = self.type_to_c(&variants[1]);
        self.eu_members.entry(name).or_insert((ok, err));
    }

    /// `(ok, err)` C types of the members of an error-union C type.
    pub(crate) fn eu_member_types(&self, eu: &str) -> Option<(String, String)> {
        if eu == UNIVERSAL_EU {
            return Some(("int64_t".into(), "intptr_t".into()));
        }
        self.eu_members.get(eu).cloned()
    }

    pub(crate) fn is_eu_type(&self, t: &str) -> bool {
        t == UNIVERSAL_EU || t.starts_with(EU_PREFIX)
    }

    /// C prototype of a declared `extern fn`, if the program declares `name`.
    pub(crate) fn declared_prototype(&self, name: &str) -> Option<String> {
        let (params, ret) = self.extern_sigs.get(name)?;
        let ret_c = match ret {
            None => "void".to_string(),
            Some(ann) => self.type_to_c(&annotation_to_type(ann)),
        };
        let params_c: Vec<String> = params
            .iter()
            .map(|p| self.type_to_c(&annotation_to_type(p)))
            .collect();
        let list = if params_c.is_empty() { "void".to_string() } else { params_c.join(", ") };
        Some(format!("{} {}({});\n", ret_c, name, list))
    }

    /// Struct and error-union types: passed by value, never widened to `int64_t`.
    pub(crate) fn is_aggregate_type(&self, t: &str) -> bool {
        self.struct_fields.contains_key(t) || self.is_eu_type(t)
    }

    /// Declared C type of `agg.field` for a known struct or error-union type.
    pub(crate) fn field_c_type(&self, agg: &str, field: &str) -> Option<String> {
        if let Some(fields) = self.struct_fields.get(agg) {
            return fields.iter().find(|(n, _)| n == field).map(|(_, t)| t.clone());
        }
        if self.is_eu_type(agg) {
            let (ok, err) = self.eu_member_types(agg)?;
            return match field {
                "is_err" => Some("bool".into()),
                "ok" => Some(ok),
                "err" => Some(err),
                _ => None,
            };
        }
        None
    }

    /// Whether a call's result must be discarded because the callee returns nothing.
    pub(crate) fn call_returns_void(&self, fn_name: &str) -> bool {
        let is_void = |ty: &Type| matches!(ty, Type::Primitive(PrimitiveType::Void));
        if let Some(ret) = self.module_fns.get(fn_name) {
            return is_void(ret);
        }
        if let Some((_, ret)) = self.extern_sigs.get(fn_name) {
            return match ret {
                None => true,
                Some(ann) => is_void(&annotation_to_type(ann)),
            };
        }
        false
    }

    /// Declared C parameter types of an `extern fn`, if the program declares it.
    pub(crate) fn extern_param_types(&self, fn_name: &str) -> Option<Vec<String>> {
        let (params, _) = self.extern_sigs.get(fn_name)?;
        Some(params.iter().map(|p| self.type_to_c(&annotation_to_type(p))).collect())
    }

    fn register_fn_type(&mut self, ty: &Type) {
        match ty {
            Type::Fn(fnt) => {
                for p in &fnt.params {
                    self.register_fn_type(p);
                }
                self.register_fn_type(&fnt.return_type);
                let td_name = self.fn_typedef_name(fnt);
                if !self.fn_typedefs.iter().any(|(n, _)| n == &td_name) {
                    let ret_c = self.type_to_c(&fnt.return_type);
                    let params_c: Vec<String> = if fnt.params.is_empty() {
                        vec!["void".to_string()]
                    } else {
                        fnt.params.iter().map(|p| self.type_to_c(p)).collect()
                    };
                    let line = format!("typedef {} (*{})({});\n", ret_c, td_name, params_c.join(", "));
                    self.fn_typedefs.push((td_name, line));
                }
            }
            Type::ErrorUnion(v) => {
                for inner in v { self.register_fn_type(inner); }
            }
            Type::Reference { inner, .. } | Type::Option(inner) => self.register_fn_type(inner),
            _ => {}
        }
    }

    /// Build the type tables for this unit: declared struct fields (plus fields
    /// inferred from struct literals for structs without a definition), and every
    /// error-union type used by a function signature or an extern declaration.
    pub(crate) fn prepare_type_tables(&mut self, module: &AirModule) {
        self.struct_fields.clear();
        self.eu_members.clear();
        self.fn_typedefs.clear();

        // Payload-carrying enums are tagged structs: `{ int64_t tag; int64_t i; double f; const char* s; }`.
        let mut enum_names: Vec<String> = self.enum_payloads.keys().cloned().collect();
        enum_names.sort();
        for name in enum_names {
            let c_name = self.p(&name);
            self.insert_struct(
                &c_name,
                vec![
                    ("tag".to_string(), "int64_t".to_string()),
                    ("i".to_string(), "int64_t".to_string()),
                    ("f".to_string(), "double".to_string()),
                    ("s".to_string(), "const char*".to_string()),
                ],
            );
        }

        let mut declared: Vec<String> = self.struct_defs.keys().cloned().collect();
        declared.sort();
        for name in declared {
            let def = self.struct_defs[&name].clone();
            let c_name = self.p(&name);
            let fields = def
                .iter()
                .map(|(fname, ann)| (fname.clone(), self.type_to_c(&annotation_to_type(ann))))
                .collect();
            self.insert_struct(&c_name, fields);
        }

        let mut mod_fn_names: Vec<String> = module.functions.keys().cloned().collect();
        mod_fn_names.sort();
        for fname in &mod_fn_names {
            let func = &module.functions[fname];
            for block in &func.blocks {
                for instr in &block.instructions {
                    if let AirInstruction::StructInit { struct_name, fields, .. } = instr {
                        if struct_name.is_empty() {
                            continue;
                        }
                        let c_name = self.p(struct_name);
                        if self.struct_fields.contains_key(&c_name) {
                            continue;
                        }
                        let inferred = fields
                            .iter()
                            .map(|(n, v)| (n.clone(), infer_field_c_type(v)))
                            .collect();
                        self.insert_struct(&c_name, inferred);
                    }
                }
            }
        }

        let mut mod_ret_keys: Vec<String> = self.module_fns.keys().cloned().collect();
        mod_ret_keys.sort();
        for k in mod_ret_keys {
            let ret = self.module_fns[&k].clone();
            self.register_eu(&ret);
        }
        let mut ext_keys: Vec<String> = self.extern_sigs.keys().cloned().collect();
        ext_keys.sort();
        let extern_returns: Vec<Option<TypeAnnotation>> =
            ext_keys.iter().map(|k| self.extern_sigs[k].1.clone()).collect();
        for ret in &extern_returns {
            if let Some(ann) = ret {
                self.register_eu(&annotation_to_type(ann));
                self.register_fn_type(&annotation_to_type(ann));
            }
        }
        let ext_params: Vec<Vec<TypeAnnotation>> =
            ext_keys.iter().map(|k| self.extern_sigs[k].0.clone()).collect();
        for plist in &ext_params {
            for p in plist {
                self.register_fn_type(&annotation_to_type(p));
            }
        }
        for fname in &mod_fn_names {
            let func = &module.functions[fname];
            self.register_fn_type(&func.return_type);
            for (_, pty) in &func.params {
                self.register_fn_type(pty);
            }
            for block in &func.blocks {
                for instr in &block.instructions {
                    match instr {
                        AirInstruction::Alloca { ty, .. } | AirInstruction::Load { ty, .. } => {
                            self.register_fn_type(ty);
                        }
                        AirInstruction::IndirectCall { ret_type, .. } => {
                            self.register_fn_type(ret_type);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn insert_struct(&mut self, c_name: &str, mut fields: Vec<(String, String)>) {
        // C rejects a struct without members.
        if fields.is_empty() {
            fields.push(("__arca_empty".into(), "char".into()));
        }
        self.struct_fields.insert(c_name.to_string(), fields);
    }

    /// Emit struct and error-union typedefs. Structs that embed another struct by
    /// value are emitted after the embedded one.
    pub(crate) fn emit_type_definitions(&mut self) {
        // Payload-less enums are plain tags: their values are the constants themselves.
        let mut plain = self.plain_enums.clone();
        plain.sort();
        for name in plain {
            self.emit(&format!("typedef int32_t {};\n", self.p(&name)));
        }
        if !self.plain_enums.is_empty() {
            self.emit("\n");
        }

        let mut pending: Vec<String> = self.struct_fields.keys().cloned().collect();
        pending.sort();
        let mut done: HashSet<String> = HashSet::new();
        while !pending.is_empty() {
            let before = pending.len();
            let mut deferred = Vec::new();
            for name in std::mem::take(&mut pending) {
                let embedded: Vec<String> = self.struct_fields[&name]
                    .iter()
                    .filter(|(_, t)| self.struct_fields.contains_key(t) && !done.contains(t))
                    .map(|(_, t)| t.clone())
                    .collect();
                if embedded.is_empty() {
                    self.emit_struct_typedef(&name);
                    done.insert(name);
                } else {
                    deferred.push(name);
                }
            }
            // A cycle cannot exist by value; emit what is left as declared.
            if deferred.len() == before {
                for name in &deferred {
                    self.emit_struct_typedef(name);
                }
                break;
            }
            pending = deferred;
        }
        if !self.struct_fields.is_empty() {
            self.emit("\n");
        }

        let mut unions: Vec<(String, (String, String))> =
            self.eu_members.iter().map(|(n, m)| (n.clone(), m.clone())).collect();
        unions.sort();
        for (name, (ok, err)) in unions {
            self.emit(&format!(
                "typedef struct {{ bool is_err; {} ok; {} err; }} {};\n",
                ok, err, name
            ));
        }
        if !self.eu_members.is_empty() {
            self.emit("\n");
        }
        let fn_defs = self.fn_typedefs.clone();
        for (_, line) in &fn_defs {
            self.emit(line);
        }
        if !fn_defs.is_empty() {
            self.emit("\n");
        }
    }

    fn emit_struct_typedef(&mut self, name: &str) {
        let fields = self.struct_fields[name].clone();
        self.emit(&format!("typedef struct {{ /* {} */ ", name));
        for (fname, fty) in &fields {
            self.emit(&format!("{} {}; ", fty, fname));
        }
        self.emit(&format!("}} {};\n", name));
    }
}

/// Field type inferred from a struct literal when the struct has no declared definition.
fn infer_field_c_type(value: &AirValue) -> String {
    match value {
        AirValue::ConstString(_) => "const char*".to_string(),
        AirValue::ConstFloat(_) => "double".to_string(),
        _ => "int64_t".to_string(),
    }
}
