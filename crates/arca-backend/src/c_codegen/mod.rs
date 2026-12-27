//! C code generator from Arca Intermediate Representation (AIR).

mod calls;
mod calls_std;
mod fn_emit;
mod inst_emit;
mod types;

use crate::CodeGenerator;
use arca_air::{AirInstruction, AirModule, AirTerminator, AirValue};
use std::collections::{HashSet, VecDeque};

pub(crate) use types::{
    extern_return_by_name, is_compiler_builtin, is_string_value, legacy_needs_prototype,
};

pub(crate) fn escape_c_string_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut q_run = 0u8;
    for ch in s.chars() {
        match ch {
            '\\' => { out.push_str("\\\\"); q_run = 0; }
            '"' => { out.push_str("\\\""); q_run = 0; }
            '\n' => { out.push_str("\\n"); q_run = 0; }
            '\r' => { out.push_str("\\r"); q_run = 0; }
            '\t' => { out.push_str("\\t"); q_run = 0; }
            '?' => {
                if q_run >= 1 { out.push_str("\\?"); } else { out.push('?'); }
                q_run += 1;
            }
            '\x00'..='\x1F' | '\x7F' => {
                out.push_str(&format!("\\x{:02x}", ch as u32));
                q_run = 0;
            }
            _ => { out.push(ch); q_run = 0; }
        }
    }
    out
}

pub(crate) fn sanitize_c_param(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for (i, ch) in raw.chars().enumerate() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if i == 0 && ch.is_ascii_digit() { out.push('_'); }
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() { out.push_str("arg"); }
    match out.as_str() {
        "auto" | "break" | "case" | "char" | "const" | "continue" | "default" | "do"
        | "double" | "else" | "enum" | "extern" | "float" | "for" | "goto" | "if"
        | "inline" | "int" | "long" | "register" | "restrict" | "return" | "short"
        | "signed" | "sizeof" | "static" | "struct" | "switch" | "typedef" | "union"
        | "unsigned" | "void" | "volatile" | "while" | "bool" | "_Bool" | "main" => {
            format!("arca_kw_{}", out)
        }
        _ => out,
    }
}

fn push_val_fnref(val: &AirValue, module: &AirModule, queue: &mut VecDeque<String>, seen: &mut HashSet<String>) {
    if let AirValue::FnRef(name) = val {
        if module.functions.contains_key(name) && seen.insert(name.clone()) {
            queue.push_back(name.clone());
        }
    }
}

fn collect_emitted_functions(module: &AirModule) -> Vec<String> {
    if !module.functions.contains_key("main") {
        let mut all: Vec<String> = module.functions.keys().cloned().collect();
        all.sort();
        return all;
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    seen.insert("main".to_string());
    queue.push_back("main".to_string());
    let mut wrappers: Vec<String> = module
        .functions
        .keys()
        .filter(|k| k.starts_with("__arca_"))
        .cloned()
        .collect();
    wrappers.sort();
    for w in wrappers {
        if seen.insert(w.clone()) {
            queue.push_back(w);
        }
    }
    while let Some(fname) = queue.pop_front() {
        let Some(func) = module.functions.get(&fname) else { continue };
        for block in &func.blocks {
            for instr in &block.instructions {
                match instr {
                    AirInstruction::Call { fn_name, args, .. } => {
                        if module.functions.contains_key(fn_name) && seen.insert(fn_name.clone()) {
                            queue.push_back(fn_name.clone());
                        }
                        for a in args {
                            push_val_fnref(a, module, &mut queue, &mut seen);
                        }
                    }
                    AirInstruction::IndirectCall { callee, args, .. } => {
                        push_val_fnref(callee, module, &mut queue, &mut seen);
                        for a in args {
                            push_val_fnref(a, module, &mut queue, &mut seen);
                        }
                    }
                    AirInstruction::MakeClosure { fn_name, captures, .. } => {
                        if module.functions.contains_key(fn_name) && seen.insert(fn_name.clone()) {
                            queue.push_back(fn_name.clone());
                        }
                        for (_, _, v) in captures {
                            push_val_fnref(v, module, &mut queue, &mut seen);
                        }
                    }
                    AirInstruction::Store { val, .. } => push_val_fnref(val, module, &mut queue, &mut seen),
                    AirInstruction::Binary { left, right, .. } => {
                        push_val_fnref(left, module, &mut queue, &mut seen);
                        push_val_fnref(right, module, &mut queue, &mut seen);
                    }
                    AirInstruction::StructInit { fields, .. } => {
                        for (_, v) in fields {
                            push_val_fnref(v, module, &mut queue, &mut seen);
                        }
                    }
                    _ => {}
                }
            }
            match &block.terminator {
                AirTerminator::CondBr { cond, .. } => push_val_fnref(cond, module, &mut queue, &mut seen),
                AirTerminator::Ret(Some(v)) => push_val_fnref(v, module, &mut queue, &mut seen),
                _ => {}
            }
        }
    }
    let mut names: Vec<String> = seen.into_iter().collect();
    names.sort();
    names
}

impl CodeGenerator {
    /// Lower an `AirModule` into complete C source code.
    pub fn generate_c_from_air(&mut self, module: &AirModule) -> String {
        self.output.clear();
        self.emit("// Generated by Arca C Backend (AIR)\n");
        if self.no_std {
            self.emit("#include <stdint.h>\n#include <stdbool.h>\n#include <stddef.h>\ntypedef struct ArcaClosure { void* fn; void* env; } ArcaClosure;\n\n");
        } else {
            self.emit("#include \"arca_runtime.h\"\n\n");
        }
        let line_file = if !self.source_file.is_empty() {
            self.source_file.as_str()
        } else if !module.name.is_empty() {
            module.name.as_str()
        } else {
            "main.arca"
        };
        self.emit(&format!("#line 1 \"{}\"\n", line_file.replace('"', "\\\"")));
        self.emit("typedef struct { bool is_err; int64_t ok; intptr_t err; } ArcaErrorUnion;\n");
        self.emit("typedef struct { void* data; void* vtable; } ArcaDynFatPtr;\n\n");

        self.module_fns.clear();
        self.module_params.clear();
        for (name, func) in &module.functions {
            self.module_fns.insert(name.clone(), func.return_type.clone());
            self.module_params
                .insert(name.clone(), func.params.iter().map(|(_, t)| t.clone()).collect());
        }

        // Struct and error-union types come from the program's declarations.
        self.prepare_type_tables(module);
        self.emit_type_definitions();

        // Forward declarations for defined reachable functions (deterministic order)
        let emit_names = collect_emitted_functions(module);
        let defined_fns: HashSet<String> = module.functions.keys().cloned().collect();
        for name in &emit_names {
            let func = &module.functions[name];
            let safe = name.replace('.', "_");
            let safe_name = if name == "main" {
                self.p("arca_main")
            } else if name.starts_with("__arca_") {
                safe
            } else {
                self.p(&safe)
            };
            let ret = self.type_to_c(&func.return_type);
            let mut d = format!("{} {}(", ret, safe_name);
            if func.params.is_empty() {
                d.push_str("void");
            } else {
                for (i, (_, pt)) in func.params.iter().enumerate() {
                    if i > 0 {
                        d.push_str(", ");
                    }
                    d.push_str(&self.type_to_c(pt));
                }
            }
            d.push_str(");\n");
            self.emit(&d);
        }

        // Forward declarations for called-but-not-defined functions
        let mut called_set: HashSet<String> = HashSet::new();
        for name in &emit_names {
            let func = &module.functions[name];
            for block in &func.blocks {
                for instr in &block.instructions {
                    if let AirInstruction::Call { fn_name, .. } = instr {
                        called_set.insert(fn_name.clone());
                    }
                }
            }
        }
        let mut called: Vec<String> = called_set.into_iter().collect();
        called.sort();
        for fn_name in &called {
            let safe = fn_name.replace('.', "_");
            if defined_fns.contains(fn_name) || is_compiler_builtin(fn_name) {
                continue;
            }
            if let Some(proto) = self.declared_prototype(fn_name) {
                self.emit(&proto);
            } else if legacy_needs_prototype(fn_name) {
                self.emit(&format!("{} {}();\n", extern_return_by_name(fn_name), safe));
            }
        }
        self.emit("\n");

        for name in &emit_names {
            let func = &module.functions[name];
            self.emit_function(name, func);
            self.emit("\n");
        }

        if let Some(main_fn) = module.functions.get("main") {
            let init_args = if self.no_std { "" } else { "  arca_set_args(argc, argv);\n" };
            let ret_ctype = self.type_to_c(&main_fn.return_type);
            let body = if let arca_typechecker::Type::ErrorUnion(variants) = &main_fn.return_type {
                // `fn main() -> T ! E`: print the error and exit 1, or exit with the ok value.
                let ok_c = variants.first().map(|t| self.type_to_c(t)).unwrap_or_else(|| "int64_t".into());
                let err_c = variants.get(1).map(|t| self.type_to_c(t)).unwrap_or_else(|| "intptr_t".into());
                let err_print = if err_c.contains('*') {
                    "    fprintf(stderr, \"ERROR: %s\\n\", (const char*)main_r.err != NULL ? (const char*)main_r.err : \"error\");".to_string()
                } else if Self::is_integral_ctype(&err_c) {
                    "    fprintf(stderr, \"ERROR: %lld\\n\", (long long)main_r.err);".to_string()
                } else {
                    "    fprintf(stderr, \"ERROR: operation failed\\n\");".to_string()
                };
                let ok_ret = if Self::is_integral_ctype(&ok_c) {
                    "  return (int)main_r.ok;".to_string()
                } else {
                    "  return 0;".to_string()
                };
                format!(
                    "  {} main_r = {}();\n  if (main_r.is_err) {{\n{}\n    return 1;\n  }}\n{}",
                    ret_ctype,
                    self.p("arca_main"),
                    err_print,
                    ok_ret
                )
            } else if Self::is_integral_ctype(&ret_ctype) {
                format!("  return (int){}();\n", self.p("arca_main"))
            } else {
                format!("  {}();\n  return 0;\n", self.p("arca_main"))
            };
            self.emit(&format!(
                "int main(int argc, char** argv) {{\n{}{}}}\n",
                init_args, body
            ));
        }

        self.output.clone()
    }
}
