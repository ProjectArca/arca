//! Auto C-Import (`@c_import`) header prototype extractor (Fase 4).

use crate::abi::{CallingConvention, CPrimitive};
use crate::resolver::ExternFn;
use std::fs;
use std::path::Path;

fn map_c_type(raw: &str) -> CPrimitive {
    let t = raw.trim();
    if t.contains('*') {
        return CPrimitive::VoidPtr;
    }
    match t {
        "char" => CPrimitive::Char,
        "short" | "int16_t" => CPrimitive::Short,
        "int" | "int32_t" => CPrimitive::Int,
        "long" | "int64_t" => CPrimitive::Long,
        "long long" => CPrimitive::LongLong,
        "size_t" => CPrimitive::SizeT,
        "double" => CPrimitive::Double,
        "float" => CPrimitive::Float,
        _ => CPrimitive::Long,
    }
}

/// Extract C function prototypes from a header file or header text into `ExternFn` declarations.
pub fn parse_c_header_prototypes(header_src: &str) -> Vec<ExternFn> {
    let mut out = Vec::new();
    for line in header_src.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("//")
            || trimmed.starts_with("typedef")
            || !trimmed.ends_with(';')
        {
            continue;
        }
        let Some(open) = trimmed.find('(') else { continue; };
        let Some(close) = trimmed.rfind(')') else { continue; };
        if close < open {
            continue;
        }
        let sig_head = trimmed[..open].trim();
        let params_raw = trimmed[open + 1..close].trim();
        let mut parts = sig_head.rsplitn(2, char::is_whitespace);
        let Some(fn_name_raw) = parts.next() else { continue; };
        let Some(ret_raw) = parts.next() else { continue; };

        let fn_name = fn_name_raw.trim_start_matches('*').to_string();
        if fn_name.is_empty() {
            continue;
        }
        let return_type = if fn_name_raw.starts_with('*') {
            map_c_type(&format!("{}*", ret_raw))
        } else {
            map_c_type(ret_raw)
        };

        let mut params = Vec::new();
        let mut is_variadic = false;
        if !params_raw.is_empty() && params_raw != "void" {
            for (idx, p) in params_raw.split(',').enumerate() {
                let pt = p.trim();
                if pt == "..." {
                    is_variadic = true;
                    continue;
                }
                params.push((format!("arg{}", idx), map_c_type(pt)));
            }
        }

        out.push(ExternFn {
            name: fn_name,
            calling_convention: CallingConvention::C,
            params,
            return_type,
            is_variadic,
        });
    }
    out
}

pub fn import_c_header_file<P: AsRef<Path>>(path: P) -> Result<Vec<ExternFn>, String> {
    let src = fs::read_to_string(path.as_ref())
        .map_err(|e| format!("Failed to read C header '{}': {}", path.as_ref().display(), e))?;
    Ok(parse_c_header_prototypes(&src))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_auto_c_import_prototypes() {
        let header = r#"
#include <stdint.h>
int32_t sqlite3_open(const char* filename, void* ppDb);
void free(void* ptr);
"#;
        let fns = parse_c_header_prototypes(header);
        assert_eq!(fns.len(), 2);
        assert_eq!(fns[0].name, "sqlite3_open");
        assert_eq!(fns[0].params.len(), 2);
        assert_eq!(fns[1].name, "free");
    }
}
