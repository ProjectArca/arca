//! Go-style CGO (`import "C"` + `// #cgo` preamble) parser, C shim generator & virtual Arca module builder.
//!
//! Example:
//! ```arca
//! // #cgo CFLAGS: -O2
//! // #cgo darwin LDFLAGS: -framework Accelerate
//! // #cgo linux LDFLAGS: -lm
//! // #include <math.h>
//! // static double fast_hypot(double a, double b) { return hypot(a, b); }
//! import "C"
//!
//! fn main() needs { Ffi } {
//!     println(C.fast_hypot(3.0, 4.0))
//! }
//! ```

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct CgoParam {
    pub name: String,
    pub c_type: String,
    pub arca_type: String,
}

#[derive(Debug, Clone)]
pub struct CgoFunction {
    pub name: String,
    pub shim_name: String,
    pub c_ret: String,
    pub arca_ret: Option<String>,
    pub params: Vec<CgoParam>,
}

#[derive(Debug, Clone)]
pub struct CgoDirective {
    pub tags: Vec<String>,
    pub kind: String, // CFLAGS | CPPFLAGS | LDFLAGS
    pub flags: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CgoUnit {
    pub source_file: PathBuf,
    pub c_code: String,
    pub directives: Vec<CgoDirective>,
    pub functions: Vec<CgoFunction>,
    pub arca_virtual_module: String,
}

impl CgoUnit {
    /// Collect CFLAGS + CPPFLAGS matching `(target_cgo_os, target_cgo_arch)`.
    pub fn cflags_for(&self, target_os: &str, target_arch: &str) -> Vec<String> {
        let mut out = Vec::new();
        for d in &self.directives {
            if (d.kind == "CFLAGS" || d.kind == "CPPFLAGS") && tags_match(&d.tags, target_os, target_arch) {
                out.extend(d.flags.iter().cloned());
            }
        }
        out
    }

    /// Collect LDFLAGS matching `(target_cgo_os, target_cgo_arch)`.
    pub fn ldflags_for(&self, target_os: &str, target_arch: &str) -> Vec<String> {
        let mut out = Vec::new();
        for d in &self.directives {
            if d.kind == "LDFLAGS" && tags_match(&d.tags, target_os, target_arch) {
                out.extend(d.flags.iter().cloned());
            }
        }
        out
    }
}

fn tags_match(tags: &[String], target_os: &str, target_arch: &str) -> bool {
    if tags.is_empty() {
        return true;
    }
    // Go `#cgo` tag semantics: space-separated groups are OR'd; comma-separated terms within a group are AND'd.
    for group in tags {
        let all_ok = group.split(',').all(|term| {
            let (neg, t) = match term.strip_prefix('!') {
                Some(rest) => (true, rest),
                None => (false, term),
            };
            let matched = match t {
                "darwin" | "macos" => target_os == "darwin" || target_os == "macos",
                "linux" => target_os == "linux",
                "windows" => target_os == "windows",
                "unix" => target_os == "darwin" || target_os == "macos" || target_os == "linux",
                "arm64" | "aarch64" => target_arch == "arm64" || target_arch == "aarch64",
                "amd64" | "x86_64" => target_arch == "amd64" || target_arch == "x86_64",
                "riscv64" => target_arch == "riscv64",
                _ => false,
            };
            if neg { !matched } else { matched }
        });
        if all_ok {
            return true;
        }
    }
    false
}

fn map_c_to_arca_type(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t == "void" {
        return None;
    }
    if t == "const char*" || t == "const char *" || t == "char*" || t == "char *" {
        return Some("string".into());
    }
    if t.contains('*') {
        return Some("i64".into());
    }
    let clean = t
        .replace("const ", "")
        .replace("static ", "")
        .replace("inline ", "")
        .replace("extern ", "")
        .replace("unsigned ", "u_")
        .trim()
        .to_string();
    match clean.as_str() {
        "void" => None,
        "bool" | "_Bool" => Some("bool".into()),
        "float" => Some("f32".into()),
        "double" => Some("f64".into()),
        "int" | "int32_t" | "u_int" | "uint32_t" => Some("i32".into()),
        "char" | "int8_t" | "u_char" | "uint8_t" => Some("i8".into()),
        "short" | "int16_t" | "u_short" | "uint16_t" => Some("i16".into()),
        "long" | "long long" | "int64_t" | "uint64_t" | "size_t" | "ssize_t" | "intptr_t" | "uintptr_t" => {
            Some("i64".into())
        }
        _ => Some("i64".into()),
    }
}

fn split_c_param(raw: &str, idx: usize) -> Option<CgoParam> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "void" || trimmed == "..." {
        return None;
    }
    // Separate parameter name (last identifier) from its C type
    let mut name_start = trimmed.len();
    for (i, ch) in trimmed.char_indices().rev() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            name_start = i;
        } else {
            break;
        }
    }
    let (c_type_raw, pname) = if name_start > 0 && name_start < trimmed.len() {
        let head = trimmed[..name_start].trim();
        let tail = trimmed[name_start..].trim();
        // If head is just a qualifier (e.g. `const char` with no param name), keep whole string as type
        if matches!(head, "const" | "unsigned" | "signed" | "struct" | "long") {
            (trimmed, format!("arg{}", idx))
        } else {
            (head, tail.to_string())
        }
    } else {
        (trimmed, format!("arg{}", idx))
    };
    let arca_type = map_c_to_arca_type(c_type_raw).unwrap_or_else(|| "i64".into());
    Some(CgoParam {
        name: pname,
        c_type: c_type_raw.to_string(),
        arca_type,
    })
}

fn parse_c_signature_line(line: &str, unit_hash: &str, seen: &mut HashSet<String>) -> Option<CgoFunction> {
    let trimmed = line.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("//")
        || trimmed.starts_with("typedef")
        || trimmed.starts_with("struct ")
        || trimmed.starts_with("enum ")
        || trimmed.starts_with("return ")
        || trimmed.starts_with("if ")
        || trimmed.starts_with("if(")
        || trimmed.starts_with("for ")
        || trimmed.starts_with("for(")
        || trimmed.starts_with("while ")
        || trimmed.starts_with("while(")
    {
        return None;
    }
    // Accept both prototypes (`...);`) and function definitions (`...) { ...`)
    let header = if let Some(brace) = trimmed.find('{') {
        trimmed[..brace].trim()
    } else if let Some(semi) = trimmed.strip_suffix(';') {
        semi.trim()
    } else {
        return None;
    };

    let open = header.find('(')?;
    let close = header.rfind(')')?;
    if close < open {
        return None;
    }

    let sig_head = header[..open].trim();
    let params_raw = header[open + 1..close].trim();

    // Extract function name at the end of `sig_head`
    let mut name_start = sig_head.len();
    for (i, ch) in sig_head.char_indices().rev() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            name_start = i;
        } else {
            break;
        }
    }
    if name_start == 0 || name_start >= sig_head.len() {
        return None;
    }
    let fn_name = sig_head[name_start..].to_string();
    if matches!(fn_name.as_str(), "if" | "for" | "while" | "switch" | "sizeof" | "return") {
        return None;
    }
    if !seen.insert(fn_name.clone()) {
        return None;
    }

    let ret_raw = sig_head[..name_start]
        .trim()
        .replace("static ", "")
        .replace("inline ", "")
        .replace("extern ", "")
        .trim()
        .to_string();
    let arca_ret = map_c_to_arca_type(&ret_raw);

    let mut params = Vec::new();
    if !params_raw.is_empty() && params_raw != "void" {
        for (idx, p) in params_raw.split(',').enumerate() {
            if let Some(cp) = split_c_param(p, idx) {
                params.push(cp);
            }
        }
    }

    let shim_name = format!("__arca_cgo_{}_{}", unit_hash, fn_name);
    Some(CgoFunction {
        name: fn_name,
        shim_name,
        c_ret: if ret_raw.is_empty() { "void".into() } else { ret_raw },
        arca_ret,
        params,
    })
}

fn parse_cgo_directive(line: &str) -> Option<CgoDirective> {
    let rest = line.trim().strip_prefix("#cgo")?.trim();
    let colon = rest.find(':')?;
    let lhs = rest[..colon].trim();
    let rhs = rest[colon + 1..].trim();
    let mut parts: Vec<&str> = lhs.split_whitespace().collect();
    let kind = parts.pop()?.to_string();
    if !matches!(kind.as_str(), "CFLAGS" | "CPPFLAGS" | "LDFLAGS") {
        return None;
    }
    let tags: Vec<String> = parts.into_iter().map(|s| s.to_string()).collect();
    let flags: Vec<String> = rhs.split_whitespace().map(|s| s.to_string()).collect();
    Some(CgoDirective { tags, kind, flags })
}

/// Extract Go-style `// #cgo` + C preamble immediately preceding `import "C"` (or `import ... from "C"`).
pub fn extract_cgo_unit(source_path: &Path, source_text: &str) -> Option<CgoUnit> {
    let lines: Vec<&str> = source_text.lines().collect();
    let import_line = lines.iter().position(|l| {
        let t = l.trim();
        (t.starts_with("import ") || t.starts_with("export "))
            && (t.contains("\"C\"") || t.contains("'C'"))
    })?;

    // Walk backwards from `import_line` collecting contiguous comment lines (`// ...` or `/* ... */`)
    let mut preamble_lines: Vec<String> = Vec::new();
    let mut idx = import_line;
    let mut in_block_comment = false;
    while idx > 0 {
        idx -= 1;
        let t = lines[idx].trim();
        if !in_block_comment {
            if let Some(rest) = t.strip_prefix("//") {
                preamble_lines.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
            } else if t.ends_with("*/") {
                in_block_comment = true;
                let inner = t.trim_end_matches("*/").trim_start_matches("/*").trim();
                if !inner.is_empty() {
                    preamble_lines.push(inner.to_string());
                }
                if t.starts_with("/*") {
                    in_block_comment = false;
                }
            } else {
                break;
            }
        } else {
            let inner = t.trim_start_matches("/*").trim_start_matches('*').trim();
            if !inner.is_empty() {
                preamble_lines.push(inner.to_string());
            }
            if t.starts_with("/*") {
                in_block_comment = false;
            }
        }
    }
    preamble_lines.reverse();

    let mut directives = Vec::new();
    let mut c_body_lines = Vec::new();
    let mut header_scan_lines = Vec::new();
    let base_dir = source_path.parent().unwrap_or_else(|| Path::new("."));

    for ln in &preamble_lines {
        if let Some(dir) = parse_cgo_directive(ln) {
            directives.push(dir);
            continue;
        }
        c_body_lines.push(ln.clone());
        header_scan_lines.push(ln.clone());
        // If `#include "local.h"`, also scan prototypes from that local header file
        if let Some(inc) = ln.trim().strip_prefix("#include") {
            let inc_t = inc.trim();
            if let Some(rel) = inc_t.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                let hp = base_dir.join(rel);
                if let Ok(hsrc) = fs::read_to_string(&hp) {
                    for hl in hsrc.lines() {
                        header_scan_lines.push(hl.to_string());
                    }
                }
            }
        }
    }

    // Deterministic short hash from source filename for unique C shim symbols
    let stem = source_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unit")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>();

    let mut functions = Vec::new();
    let mut seen = HashSet::new();
    for ln in &header_scan_lines {
        if let Some(f) = parse_c_signature_line(ln, &stem, &mut seen) {
            functions.push(f);
        }
    }

    // Emit C compilation unit: preamble + exported non-static C shims
    let mut c_code = String::from("#include <stdint.h>\n#include <stdbool.h>\n#include <stddef.h>\n");
    for ln in &c_body_lines {
        c_code.push_str(ln);
        c_code.push('\n');
    }
    c_code.push('\n');
    for f in &functions {
        let c_params: Vec<String> = f
            .params
            .iter()
            .map(|p| format!("{} {}", p.c_type, p.name))
            .collect();
        let c_args: Vec<String> = f.params.iter().map(|p| p.name.clone()).collect();
        let params_str = if c_params.is_empty() { "void".to_string() } else { c_params.join(", ") };
        if f.arca_ret.is_none() {
            c_code.push_str(&format!(
                "void {}({}) {{ {}({}); }}\n",
                f.shim_name,
                params_str,
                f.name,
                c_args.join(", ")
            ));
        } else {
            c_code.push_str(&format!(
                "{} {}({}) {{ return {}({}); }}\n",
                f.c_ret,
                f.shim_name,
                params_str,
                f.name,
                c_args.join(", ")
            ));
        }
    }

    // Synthesize virtual Arca module enforcing `needs { Ffi }` on every CGO function
    let mut arca_mod = String::from("// Auto-generated Arca CGO bindings for `import \"C\"`\n");
    for f in &functions {
        let params_decl: Vec<String> = f
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, p.arca_type))
            .collect();
        let args_pass: Vec<String> = f.params.iter().map(|p| p.name.clone()).collect();
        let ret_sig = match &f.arca_ret {
            Some(rt) => format!(" -> {}", rt),
            None => String::new(),
        };
        arca_mod.push_str(&format!("extern fn {}({}){}\n", f.shim_name, params_decl.join(", "), ret_sig));
        if f.arca_ret.is_some() {
            arca_mod.push_str(&format!(
                "export fn {}({}){} needs {{ Ffi }} {{ return {}({}) }}\n",
                f.name,
                params_decl.join(", "),
                ret_sig,
                f.shim_name,
                args_pass.join(", ")
            ));
        } else {
            arca_mod.push_str(&format!(
                "export fn {}({}) needs {{ Ffi }} {{ {}({}) }}\n",
                f.name,
                params_decl.join(", "),
                f.shim_name,
                args_pass.join(", ")
            ));
        }
    }

    Some(CgoUnit {
        source_file: source_path.to_path_buf(),
        c_code,
        directives,
        functions,
        arca_virtual_module: arca_mod,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_cgo_directives_and_shims() {
        let src = r#"
// #cgo CFLAGS: -O2
// #cgo darwin LDFLAGS: -framework Accelerate
// #cgo linux LDFLAGS: -lm
// #include <math.h>
// static double fast_hypot(double a, double b) { return hypot(a, b); }
// static int64_t add_i64(int64_t x, int64_t y) { return x + y; }
import "C"

fn main() needs { Ffi } {
    println(C.add_i64(20, 22))
}
"#;
        let unit = extract_cgo_unit(Path::new("demo.arca"), src).unwrap();
        assert_eq!(unit.functions.len(), 2);
        assert_eq!(unit.functions[0].name, "fast_hypot");
        assert_eq!(unit.functions[0].arca_ret.as_deref(), Some("f64"));
        assert_eq!(unit.functions[1].name, "add_i64");
        assert_eq!(unit.cflags_for("darwin", "arm64"), vec!["-O2"]);
        assert_eq!(unit.ldflags_for("darwin", "arm64"), vec!["-framework", "Accelerate"]);
        assert_eq!(unit.ldflags_for("linux", "amd64"), vec!["-lm"]);
        assert!(unit.arca_virtual_module.contains("export fn fast_hypot(a: f64, b: f64) -> f64 needs { Ffi }"));
    }
}
