//! ESM dependency graph resolver, single-file bundler (IIFE/ESM), CSS extractor & Source Map v3 generator.

use crate::transform::{minify_js, strip_typescript, transform_jsx};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleFormat {
    Iife,
    Esm,
}

#[derive(Debug, Clone)]
pub struct BundleOptions {
    pub entry: PathBuf,
    pub minify: bool,
    pub sourcemap: bool,
    pub format: BundleFormat,
    pub jsx_factory: String,
}

#[derive(Debug, Clone)]
pub struct BundleOutput {
    pub js: String,
    pub css: String,
    pub sourcemap_json: Option<String>,
    pub module_count: usize,
}

fn resolve_module(from: &Path, spec: &str, root: &Path) -> Option<PathBuf> {
    let base = if let Some(rest) = spec.strip_prefix("@/") {
        root.join(rest)
    } else if spec.starts_with('.') {
        from.parent()?.join(spec)
    } else {
        return None;
    };
    let candidates = [
        base.clone(),
        base.with_extension("ts"),
        base.with_extension("tsx"),
        base.with_extension("js"),
        base.with_extension("jsx"),
        base.with_extension("mjs"),
        base.with_extension("css"),
        base.join("index.ts"),
        base.join("index.tsx"),
        base.join("index.js"),
        base.join("index.jsx"),
    ];
    for c in candidates {
        if c.is_file() {
            return Some(fs::canonicalize(&c).unwrap_or(c));
        }
    }
    None
}

fn first_quoted_span(s: &str) -> Option<(String, usize)> {
    let q = s.chars().find(|&c| c == '"' || c == '\'')?;
    let start = s.find(q)? + 1;
    let end = s[start..].find(q)? + start;
    Some((s[start..end].to_string(), end + 1))
}

fn trailing_after_import(s: &str, after_quote: usize) -> &str {
    s[after_quote..].trim_start().trim_start_matches(';').trim_start()
}

fn extract_imports_and_rewrite(
    src: &str,
    mod_path: &Path,
    root: &Path,
    dep_ids: &mut Vec<PathBuf>,
    path_to_id: &HashMap<PathBuf, usize>,
) -> String {
    let mut out = String::with_capacity(src.len());
    let mut deferred_exports: Vec<String> = Vec::new();
    for line in src.lines() {
        let t = line.trim();
        // Side-effect import `import "./x"`
        if let Some(rest) = t.strip_prefix("import ").filter(|r| r.starts_with('"') || r.starts_with('\'')) {
            if let Some((spec, end_idx)) = first_quoted_span(rest) {
                if let Some(resolved) = resolve_module(mod_path, &spec, root) {
                    if !dep_ids.contains(&resolved) {
                        dep_ids.push(resolved.clone());
                    }
                    let tail = trailing_after_import(rest, end_idx);
                    if resolved.extension().and_then(|e| e.to_str()) == Some("css") {
                        if !tail.is_empty() {
                            out.push_str(tail);
                            out.push('\n');
                        }
                        continue;
                    }
                    if let Some(&id) = path_to_id.get(&resolved) {
                        out.push_str(&format!("__arca_req({id});\n"));
                        if !tail.is_empty() {
                            out.push_str(tail);
                            out.push('\n');
                        }
                        continue;
                    }
                }
            }
        }
        // `import { a, b } from "./x"` or `import x from "./x"`
        if t.starts_with("import ") && t.contains(" from ") {
            let parts: Vec<&str> = t.splitn(2, " from ").collect();
            if parts.len() == 2 {
                if let Some((spec, end_idx)) = first_quoted_span(parts[1]) {
                    if let Some(resolved) = resolve_module(mod_path, &spec, root) {
                        if !dep_ids.contains(&resolved) {
                            dep_ids.push(resolved.clone());
                        }
                        if let Some(&id) = path_to_id.get(&resolved) {
                            let tail = trailing_after_import(parts[1], end_idx);
                            let binding = parts[0].trim_start_matches("import ").trim();
                            if binding.starts_with('{') && binding.ends_with('}') {
                                let inner = binding[1..binding.len() - 1]
                                    .split(',')
                                    .map(|s| s.trim().replace(" as ", ": "))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                out.push_str(&format!("const {{ {inner} }} = __arca_req({id});\n"));
                            } else if let Some(ns) = binding.strip_prefix("* as ") {
                                out.push_str(&format!("const {} = __arca_req({id});\n", ns.trim()));
                            } else {
                                out.push_str(&format!(
                                    "const {binding} = (__arca_req({id}).default ?? __arca_req({id}));\n"
                                ));
                            }
                            if !tail.is_empty() {
                                out.push_str(tail);
                                out.push('\n');
                            }
                            continue;
                        }
                    }
                }
            }
        }
        // Rewrite `export function name` / `export const name` / `export default`
        if let Some(rest) = t.strip_prefix("export default ") {
            out.push_str(&format!("__exports.default = {rest}\n"));
            continue;
        }
        if let Some(rest) = t.strip_prefix("export function ") {
            let fname = rest.split('(').next().unwrap_or("").trim().to_string();
            out.push_str(&format!("function {rest}\n"));
            if !fname.is_empty() {
                deferred_exports.push(fname);
            }
            continue;
        }
        if let Some(rest) = t.strip_prefix("export class ") {
            let cname = rest
                .split(|c: char| c.is_whitespace() || c == '{' || c == '<')
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            out.push_str(&format!("class {rest}\n"));
            if !cname.is_empty() {
                deferred_exports.push(cname);
            }
            continue;
        }
        if let Some(rest) = t.strip_prefix("export const ") {
            let vname = rest.split('=').next().unwrap_or("").split(':').next().unwrap_or("").trim().to_string();
            out.push_str(&format!("const {rest}\n"));
            if !vname.is_empty() {
                deferred_exports.push(vname);
            }
            continue;
        }
        if let Some(rest) = t.strip_prefix("export let ") {
            let vname = rest.split('=').next().unwrap_or("").split(':').next().unwrap_or("").trim().to_string();
            out.push_str(&format!("let {rest}\n"));
            if !vname.is_empty() {
                deferred_exports.push(vname);
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    for name in deferred_exports {
        out.push_str(&format!("__exports.{name} = {name};\n"));
    }
    out
}

fn transform_file(path: &Path, jsx_factory: &str) -> Result<String, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read '{}': {}", path.display(), e))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let mut code = raw;
    if ext == "ts" || ext == "tsx" {
        code = strip_typescript(&code);
    }
    if ext == "jsx" || ext == "tsx" {
        code = transform_jsx(&code, jsx_factory);
    }
    Ok(code)
}

/// Bundle an entry JS/TS/JSX/TSX file and all local imports into a single output.
pub fn bundle_entry(opts: &BundleOptions) -> Result<BundleOutput, String> {
    let entry_abs = fs::canonicalize(&opts.entry).unwrap_or_else(|_| opts.entry.clone());
    let root = entry_abs.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();

    // Pass 1: discover module graph
    let mut order: Vec<PathBuf> = Vec::new();
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut css_bundle = String::new();

    fn walk(
        path: &Path,
        root: &Path,
        jsx_factory: &str,
        visited: &mut HashSet<PathBuf>,
        order: &mut Vec<PathBuf>,
        css_bundle: &mut String,
    ) -> Result<(), String> {
        let key = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if !visited.insert(key.clone()) {
            return Ok(());
        }
        if key.extension().and_then(|e| e.to_str()) == Some("css") {
            let css = fs::read_to_string(&key).map_err(|e| e.to_string())?;
            css_bundle.push_str(&css);
            css_bundle.push('\n');
            return Ok(());
        }
        let code = transform_file(&key, jsx_factory)?;
        let mut deps = Vec::new();
        let _ = extract_imports_and_rewrite(&code, &key, root, &mut deps, &HashMap::new());
        for d in deps {
            walk(&d, root, jsx_factory, visited, order, css_bundle)?;
        }
        order.push(key);
        Ok(())
    }

    walk(&entry_abs, &root, &opts.jsx_factory, &mut visited, &mut order, &mut css_bundle)?;

    let mut path_to_id: HashMap<PathBuf, usize> = HashMap::new();
    for (idx, p) in order.iter().enumerate() {
        path_to_id.insert(p.clone(), idx);
    }

    // Pass 2: emit scope-isolated module registry
    let mut js = String::new();
    js.push_str("const __arca_mods = {\n");
    for (idx, path) in order.iter().enumerate() {
        let code = transform_file(path, &opts.jsx_factory)?;
        let mut deps = Vec::new();
        let rewritten = extract_imports_and_rewrite(&code, path, &root, &mut deps, &path_to_id);
        js.push_str(&format!("  {idx}(__exports, __arca_req) {{\n"));
        for ln in rewritten.lines() {
            js.push_str("    ");
            js.push_str(ln);
            js.push('\n');
        }
        js.push_str("  },\n");
    }
    js.push_str("};\n");
    js.push_str(
        "const __arca_cache = {};\nfunction __arca_req(id) {\n  if (__arca_cache[id]) return __arca_cache[id];\n  const mod = {};\n  __arca_cache[id] = mod;\n  __arca_mods[id](mod, __arca_req);\n  return mod;\n}\n",
    );

    let entry_id = path_to_id.get(&entry_abs).copied().unwrap_or(order.len().saturating_sub(1));
    let body = match opts.format {
        BundleFormat::Iife => format!("(() => {{\n{js}__arca_req({entry_id});\n}})();\n"),
        BundleFormat::Esm => format!("{js}export default __arca_req({entry_id});\n"),
    };

    let final_js = if opts.minify { minify_js(&body) } else { body };
    let sourcemap_json = if opts.sourcemap {
        let sources: Vec<String> = order
            .iter()
            .map(|p| format!("\"{}\"", p.file_name().and_then(|s| s.to_str()).unwrap_or("mod.js")))
            .collect();
        let mappings = encode_line_mappings(final_js.lines().count().max(1));
        Some(format!(
            "{{\"version\":3,\"sources\":[{}],\"names\":[],\"mappings\":\"{}\"}}",
            sources.join(","),
            mappings
        ))
    } else {
        None
    };

    Ok(BundleOutput {
        js: final_js,
        css: css_bundle,
        sourcemap_json,
        module_count: order.len(),
    })
}

fn encode_line_mappings(lines: usize) -> String {
    (0..lines).map(|_| "AAAA").collect::<Vec<_>>().join(";")
}
