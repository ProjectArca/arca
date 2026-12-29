//! Arca code generation backends (C, LLVM IR, Native, WASM, TypeScript).

use arca_air::{AirValue, RegisterId};
use arca_ast::TypeAnnotation;
use arca_typechecker::Type;
use std::collections::{HashMap, HashSet};

mod c_codegen;
mod cranelift_codegen;
mod cranelift_lower;
mod ctype;
mod ctype_emit;
pub mod layout;
pub mod target_spec;
mod targets;
pub mod wasm_bin;

pub use layout::{ElemLayout, FieldLayout, LayoutTable, StructLayout};
pub use target_spec::{TargetAbi, TargetCpu, TargetOs, TargetSpec};
pub use wasm_bin::{emit_wasm_module, emit_wasm_module_with_hir, WasmAbi, WasmOutput, WASM_RUNTIME_JS};

/// The error-union representation shared by every signature whose payloads fit
/// an integer: `{ bool is_err; int64_t ok; intptr_t err; }`.
pub const UNIVERSAL_EU: &str = "ArcaErrorUnion";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Native,
    Cranelift,
    Llvm,
    C,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetArch {
    X86_64,
    Arm64,
    Riscv64,
    Wasm,
    C,
}

pub struct CodeGenerator {
    #[allow(dead_code)]
    pub(crate) backend: BackendKind,
    pub(crate) target: TargetArch,
    pub(crate) prefix: String,
    pub(crate) source_file: String,
    pub(crate) var_names: HashMap<RegisterId, String>,
    pub(crate) var_types: HashMap<RegisterId, String>,
    pub(crate) copy_sources: HashMap<RegisterId, AirValue>,
    pub(crate) struct_inits: HashMap<RegisterId, (String, Vec<(String, AirValue)>)>,
    pub(crate) module_fns: HashMap<String, Type>,
    pub(crate) next_v: u32,
    pub(crate) next_block_label: u32,
    pub(crate) output: String,
    pub(crate) indent: usize,
    pub(crate) return_type_is_void: bool,
    pub(crate) return_type_is_string: bool,
    pub(crate) return_type_is_error_union: bool,
    pub(crate) no_std: bool,
    /// Registers set by `__arca_setjmp`: the value never exists as a C variable.
    pub(crate) setjmp_regs: HashSet<RegisterId>,
    /// `extern fn` declarations of the program: C types come from the signature.
    pub(crate) extern_sigs: HashMap<String, (Vec<TypeAnnotation>, Option<TypeAnnotation>)>,
    /// Struct definitions of the program (name -> declared fields).
    pub(crate) struct_defs: HashMap<String, Vec<(String, TypeAnnotation)>>,
    /// C name -> `(field, C type)` of every struct known to this unit.
    pub(crate) struct_fields: HashMap<String, Vec<(String, String)>>,
    /// C name -> `(ok, err)` C types of the error unions declared in this unit.
    pub(crate) eu_members: HashMap<String, (String, String)>,
    /// Parameter types of the functions defined in this unit.
    pub(crate) module_params: HashMap<String, Vec<Type>>,
    /// C type of the return value of the function being emitted when an error union.
    pub(crate) current_eu: String,
    /// Payload type per payload-carrying enum variant (enum -> variant -> annotation).
    pub(crate) enum_payloads: HashMap<String, HashMap<String, TypeAnnotation>>,
    /// Enums without payloads: erased to their tag (`typedef int32_t Name;`).
    pub(crate) plain_enums: Vec<String>,
    /// Function pointer typedefs `(typedef_name, full C typedef line)` in topological order.
    pub(crate) fn_typedefs: Vec<(String, String)>,
}

impl CodeGenerator {
    pub fn new(backend: BackendKind, target: TargetArch) -> Self {
        Self {
            backend,
            target,
            prefix: String::new(),
            source_file: String::new(),
            var_names: HashMap::new(),
            var_types: HashMap::new(),
            copy_sources: HashMap::new(),
            struct_inits: HashMap::new(),
            module_fns: HashMap::new(),
            next_v: 0,
            next_block_label: 0,
            output: String::new(),
            indent: 0,
            return_type_is_void: false,
            return_type_is_string: false,
            return_type_is_error_union: false,
            no_std: false,
            setjmp_regs: HashSet::new(),
            extern_sigs: HashMap::new(),
            struct_defs: HashMap::new(),
            struct_fields: HashMap::new(),
            eu_members: HashMap::new(),
            module_params: HashMap::new(),
            current_eu: String::new(),
            enum_payloads: HashMap::new(),
            plain_enums: Vec::new(),
            fn_typedefs: Vec::new(),
        }
    }

    pub fn with_prefix(mut self, prefix: &str) -> Self {
        self.prefix = prefix.to_string();
        self
    }

    pub fn with_source_file(mut self, source_file: &str) -> Self {
        self.source_file = source_file.to_string();
        self
    }

    pub fn with_no_std(mut self, no_std: bool) -> Self {
        self.no_std = no_std;
        self
    }

    pub(crate) fn fresh_v(&mut self) -> String {
        let n = self.next_v;
        self.next_v += 1;
        format!("v{}", n)
    }

    pub(crate) fn fresh_block_label(&mut self) -> String {
        let n = self.next_block_label;
        self.next_block_label += 1;
        format!("bb_{}", n)
    }

    pub(crate) fn reg_name(&mut self, reg: RegisterId) -> String {
        if let Some(name) = self.var_names.get(&reg) {
            return name.clone();
        }
        let name = self.fresh_v();
        self.var_names.insert(reg, name.clone());
        name
    }

    pub(crate) fn resolve(&self, val: &AirValue) -> AirValue {
        match val {
            AirValue::Register(r) => {
                if let Some(src) = self.copy_sources.get(r) {
                    self.resolve(src)
                } else {
                    AirValue::Register(*r)
                }
            }
            _ => val.clone(),
        }
    }

    pub(crate) fn emit(&mut self, s: &str) {
        self.output.push_str(s);
    }

    pub(crate) fn emit_ln(&mut self, s: &str) {
        self.output.push_str(&"  ".repeat(self.indent));
        self.output.push_str(s);
        self.output.push('\n');
    }

    pub(crate) fn emit_indent(&mut self) {
        self.output.push_str(&"  ".repeat(self.indent));
    }

    pub(crate) fn p(&self, name: &str) -> String {
        if self.prefix.is_empty() {
            name.to_string()
        } else {
            format!("{}{}", self.prefix, name)
        }
    }
}
