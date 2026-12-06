//! LLVM IR, Native, WASM (WAT), TypeScript bindings, and embedded-asset codegen.

use crate::{CodeGenerator, TargetArch};
use arca_air::{AirInstruction, AirModule, AirTerminator, AirValue};
use arca_ast::BinaryOp;
use arca_typechecker::{PrimitiveType, Type};
use std::collections::HashSet;

impl CodeGenerator {
    pub fn generate_llvm_ir_from_air(&mut self, module: &AirModule) -> String {
        let triple = match self.target {
            TargetArch::X86_64 => "x86_64-unknown-linux-gnu",
            TargetArch::Arm64 => "aarch64-apple-darwin",
            TargetArch::Riscv64 => "riscv64-unknown-elf",
            TargetArch::Wasm => "wasm32-unknown-unknown",
            TargetArch::C => "c",
        };
        let mut ir = format!("; ModuleID = '{}'\ntarget triple = \"{}\"\n\n", module.name, triple);
        ir.push_str("declare i32 @puts(i8*)\ndeclare i8* @malloc(i64)\ndeclare void @free(i8*)\n\n");

        for (fn_name, func) in &module.functions {
            let safe_name = fn_name.replace('.', "_");
            let ret_type = match &func.return_type {
                Type::Primitive(PrimitiveType::Void) | Type::Unknown => "void",
                Type::Primitive(PrimitiveType::String) => "i8*",
                _ => "i64",
            };
            ir.push_str(&format!("define {} @{}() {{\n", ret_type, safe_name));
            for block in &func.blocks {
                ir.push_str(&format!("bb_{}:\n", block.id.0));
                for instr in &block.instructions {
                    match instr {
                        AirInstruction::Alloca { target, .. } => {
                            ir.push_str(&format!("  %r{} = alloca i64\n", target.0));
                        }
                        AirInstruction::Store { ptr, val } => {
                            let val_str = llvm_val(val);
                            ir.push_str(&format!("  store i64 {}, i64* %r{}\n", val_str, ptr.0));
                        }
                        AirInstruction::Load { target, ptr, .. } => {
                            ir.push_str(&format!("  %r{} = load i64, i64* %r{}\n", target.0, ptr.0));
                        }
                        AirInstruction::Binary { target, op, left, right } => {
                            let op_str = match op {
                                BinaryOp::Add => "add",
                                BinaryOp::Sub => "sub",
                                BinaryOp::Mul => "mul",
                                _ => "add",
                            };
                            ir.push_str(&format!("  %r{} = {} i64 {}, {}\n", target.0, op_str, llvm_val(left), llvm_val(right)));
                        }
                        AirInstruction::Call { target, fn_name, args } => {
                            let safe_callee = fn_name.replace('.', "_");
                            let arg_strs: Vec<String> = args.iter().map(|a| format!("i64 {}", llvm_val(a))).collect();
                            if let Some(t) = target {
                                ir.push_str(&format!("  %r{} = call i64 @{}({})\n", t.0, safe_callee, arg_strs.join(", ")));
                            } else {
                                ir.push_str(&format!("  call void @{}({})\n", safe_callee, arg_strs.join(", ")));
                            }
                        }
                        _ => {}
                    }
                }
                match &block.terminator {
                    AirTerminator::Br(target) => ir.push_str(&format!("  br label %bb_{}\n", target.0)),
                    AirTerminator::CondBr { cond, then_block, else_block } => {
                        let c_str = match cond { AirValue::Register(r) => format!("%r{}", r.0), _ => "%cond".into() };
                        ir.push_str(&format!("  br i1 {}, label %bb_{}, label %bb_{}\n", c_str, then_block.0, else_block.0));
                    }
                    AirTerminator::Ret(Some(val)) => {
                        if ret_type == "void" { ir.push_str("  ret void\n"); }
                        else { ir.push_str(&format!("  ret {} {}\n", ret_type, llvm_val(val))); }
                    }
                    AirTerminator::Ret(None) => ir.push_str("  ret void\n"),
                    AirTerminator::Unreachable => ir.push_str("  unreachable\n"),
                }
            }
            ir.push_str("}\n\n");
        }
        ir
    }

    pub fn generate_native_machine_code(&mut self, module: &AirModule) -> Vec<u8> {
        self.generate_llvm_ir_from_air(module).into_bytes()
    }

    /// Generate WebAssembly Text (WAT) module from AIR.
    pub fn generate_wasm_wat_from_air(&mut self, module: &AirModule) -> String {
        let mut wat = String::from("(module\n");
        for (name, func) in &module.functions {
            let safe = name.replace('.', "_");
            let params_str: Vec<String> = func
                .params
                .iter()
                .map(|(pn, _)| format!("(param ${} i64)", pn.replace('.', "_")))
                .collect();
            let is_void = matches!(func.return_type, Type::Primitive(PrimitiveType::Void));
            let res_str = if is_void { "" } else { " (result i64)" };
            wat.push_str(&format!("  (func ${} (export \"{}\") {}{}\n", safe, safe, params_str.join(" "), res_str));
            for block in &func.blocks {
                for instr in &block.instructions {
                    if let AirInstruction::Binary { op, left, right, .. } = instr {
                        let wasm_op = match op {
                            BinaryOp::Add => "i64.add",
                            BinaryOp::Sub => "i64.sub",
                            BinaryOp::Mul => "i64.mul",
                            BinaryOp::Div => "i64.div_s",
                            _ => "i64.add",
                        };
                        let lv = match left { AirValue::ConstInt(n) => *n, _ => 0 };
                        let rv = match right { AirValue::ConstInt(n) => *n, _ => 0 };
                        wat.push_str(&format!("    i64.const {}\n    i64.const {}\n    {}\n", lv, rv, wasm_op));
                    }
                }
                if let AirTerminator::Ret(Some(val)) = &block.terminator {
                    if !is_void {
                        match val {
                            AirValue::ConstInt(n) => wat.push_str(&format!("    i64.const {}\n", n)),
                            AirValue::Register(r) if (r.0 as usize) < func.params.len() => {
                                wat.push_str(&format!("    local.get ${}\n", func.params[r.0 as usize].0));
                            }
                            _ => wat.push_str("    i64.const 0\n"),
                        }
                        wat.push_str("    return\n");
                    }
                }
            }
            if !is_void { wat.push_str("    i64.const 0\n"); }
            wat.push_str("  )\n");
        }
        wat.push_str(")\n");
        wat
    }

    /// Generate TypeScript definitions (`api.d.ts`) from AIR struct/function signatures.
    pub fn generate_ts_bindings(module: &AirModule) -> String {
        let mut dts = String::from("// Auto-generated api.d.ts by Arca\n\n");
        let mut seen_structs: HashSet<String> = HashSet::new();
        let mut fn_names: Vec<&String> = module.functions.keys().collect();
        fn_names.sort();
        for fname in &fn_names {
            let func = &module.functions[*fname];
            for block in &func.blocks {
                for instr in &block.instructions {
                    if let AirInstruction::StructInit { struct_name, fields, .. } = instr {
                        if !struct_name.is_empty() && seen_structs.insert(struct_name.clone()) {
                            dts.push_str(&format!("export interface {} {{\n", struct_name));
                            for (fname, fval) in fields {
                                let ts_ty = match fval {
                                    AirValue::ConstString(_) => "string",
                                    AirValue::ConstBool(_) => "boolean",
                                    _ => "number",
                                };
                                dts.push_str(&format!("  {}: {};\n", fname, ts_ty));
                            }
                            dts.push_str("}\n\n");
                        }
                    }
                }
            }
        }
        for name in &fn_names {
            let func = &module.functions[*name];
            if *name == "main" || name.starts_with("__arca_") { continue; }
            let params: Vec<String> = func.params.iter()
                .map(|(pn, pt)| format!("{}: {}", pn, Self::type_to_ts(pt)))
                .collect();
            dts.push_str(&format!(
                "export function {}({}): Promise<{}>;\n",
                name.replace('.', "_"),
                params.join(", "),
                Self::type_to_ts(&func.return_type)
            ));
        }
        dts
    }

    fn type_to_ts(ty: &Type) -> &'static str {
        match ty {
            Type::Primitive(PrimitiveType::String) => "string",
            Type::Primitive(PrimitiveType::Bool) => "boolean",
            Type::Primitive(PrimitiveType::Void) => "void",
            _ => "number",
        }
    }

    /// Embed static assets directory (e.g. Vite `dist/`) into C byte arrays.
    pub fn emit_embedded_dir_c(dir: &std::path::Path) -> Result<String, String> {
        if !dir.exists() {
            return Err(format!("embed_dir path '{}' does not exist", dir.display()));
        }
        let mut c = String::from("#include <stddef.h>\n#include <string.h>\n\n");
        let mut entries: Vec<(String, String)> = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        let mut idx = 0usize;
        while let Some(cur) = stack.pop() {
            let rd = std::fs::read_dir(&cur).map_err(|e| e.to_string())?;
            for entry in rd.flatten() {
                let p = entry.path();
                let Ok(meta) = p.symlink_metadata() else { continue };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_dir() {
                    stack.push(p);
                } else if meta.is_file() {
                    let rel = p.strip_prefix(dir).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                    if rel.split('/').any(|seg| seg == "..") {
                        return Err(format!("Unsafe relative path '{}' in embed_dir", rel));
                    }
                    let bytes = std::fs::read(&p).map_err(|e| e.to_string())?;
                    let sym = format!("arca_asset_{}", idx);
                    idx += 1;
                    c.push_str(&format!("static const unsigned char {}[] = {{", sym));
                    for (i, b) in bytes.iter().enumerate() {
                        if i > 0 { c.push(','); }
                        c.push_str(&format!("{}", b));
                    }
                    if bytes.is_empty() { c.push('0'); }
                    c.push_str(&format!("}};\nstatic const size_t {}_len = {};\n", sym, bytes.len()));
                    entries.push((format!("/{}", rel), sym));
                }
            }
        }
        c.push_str("\nconst unsigned char* arca_embedded_asset(const char* path, size_t* out_len) {\n");
        for (route, sym) in &entries {
            let escaped = crate::c_codegen::escape_c_string_literal(route);
            c.push_str(&format!(
                "  if (strcmp(path, \"{}\") == 0) {{ if (out_len) *out_len = {}_len; return {}; }}\n",
                escaped, sym, sym
            ));
        }
        c.push_str("  if (out_len) *out_len = 0;\n  return NULL;\n}\n");
        Ok(c)
    }
}

fn llvm_val(val: &AirValue) -> String {
    match val {
        AirValue::ConstInt(n) => format!("{}", n),
        AirValue::Register(r) => format!("%r{}", r.0),
        _ => "0".to_string(),
    }
}
