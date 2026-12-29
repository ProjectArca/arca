//! Agent-first codebase inspection commands: `arca map`, `arca show`, and `arca guide`.

use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

#[derive(Debug, Clone, Serialize)]
pub struct SymbolEntry {
    pub kind: String,
    pub name: String,
    pub signature: String,
    pub docs: String,
    pub file: String,
    pub line: usize,
}

pub fn handle_map(args: &[String]) {
    let is_json = args.iter().skip(2).any(|a| a == "--json");
    let show_docs = args.iter().skip(2).any(|a| a == "--docs");
    let show_sig = args.iter().skip(2).any(|a| a == "--sig") || !show_docs;
    let mut kind_filter: Option<String> = None;
    let mut targets: Vec<String> = Vec::new();

    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--json" | "--docs" | "--sig" => i += 1,
            "--kind" if i + 1 < args.len() => {
                kind_filter = Some(args[i + 1].clone());
                i += 2;
            }
            a if a.starts_with('-') => i += 1,
            a => {
                targets.push(a.to_string());
                i += 1;
            }
        }
    }

    if targets.is_empty() {
        for default_dir in ["src", "library", "pkg"] {
            if Path::new(default_dir).exists() {
                targets.push(default_dir.to_string());
            }
        }
        if targets.is_empty() {
            targets.push(".".to_string());
        }
    }

    let mut files = Vec::new();
    for t in &targets {
        collect_arca_files(Path::new(t), &mut files);
    }
    files.sort();

    let mut symbols = Vec::new();
    for file in &files {
        if let Ok(content) = fs::read_to_string(file) {
            let mut extracted = extract_symbols(&file.to_string_lossy(), &content);
            if let Some(ref kf) = kind_filter {
                extracted.retain(|s| s.kind == *kf);
            }
            symbols.extend(extracted);
        }
    }

    if is_json {
        println!("{}", serde_json::to_string_pretty(&symbols).unwrap_or_default());
        return;
    }

    if symbols.is_empty() {
        println!("No Arca symbols found.");
        return;
    }

    let mut last_file = String::new();
    for sym in &symbols {
        if sym.file != last_file {
            println!("{}:", sym.file);
            last_file = sym.file.clone();
        }
        if show_docs && !sym.docs.is_empty() {
            for d in sym.docs.lines() {
                println!("  /// {}", d);
            }
        }
        if show_sig {
            println!("  L{}: {}", sym.line, sym.signature);
        } else {
            println!("  L{}: {} {}", sym.line, sym.kind, sym.name);
        }
    }
}

pub fn handle_show(args: &[String]) {
    let is_json = args.iter().skip(2).any(|a| a == "--json");
    let query = args
        .iter()
        .skip(2)
        .find(|a| !a.starts_with('-'))
        .map(|s| s.as_str())
        .unwrap_or_else(|| {
            eprintln!("Error: 'arca show' requires a symbol name.");
            process::exit(1);
        });

    let mut files = Vec::new();
    for dir in ["src", "library", "pkg", "examples"] {
        if Path::new(dir).exists() {
            collect_arca_files(Path::new(dir), &mut files);
        }
    }
    files.sort();

    let mut matches = Vec::new();
    for file in &files {
        if let Ok(content) = fs::read_to_string(file) {
            for sym in extract_symbols(&file.to_string_lossy(), &content) {
                if sym.name == query || sym.name.ends_with(&format!(".{}", query)) {
                    matches.push(sym);
                }
            }
        }
    }

    if is_json {
        println!("{}", serde_json::to_string_pretty(&matches).unwrap_or_default());
        return;
    }

    if matches.is_empty() {
        eprintln!("Symbol '{}' not found in src/, library/, pkg/, or examples/.", query);
        process::exit(1);
    }

    for sym in matches {
        println!("{}:{}", sym.file, sym.line);
        if !sym.docs.is_empty() {
            for d in sym.docs.lines() {
                println!("/// {}", d);
            }
        }
        println!("{}\n", sym.signature);
    }
}

pub fn handle_guide(args: &[String]) {
    let topic = args
        .iter()
        .skip(2)
        .find(|a| !a.starts_with('-'))
        .map(|s| s.as_str())
        .unwrap_or("list");

    match topic {
        "list" | "help" => {
            println!(
                r#"Arca Built-in Guides (for humans & coding agents)

USAGE:
    arca guide <topic>

TOPICS:
    language    Core syntax, types, error propagation, ownership
    std         Standard library modules and everyday signatures
    packages    arca.toml manifests, workspaces, and `arca pkg`
    caps        Host capability security (`caps`, `[[grant]]`, `arca pkg audit`)
    effects     Compile-time service substitution (`needs` / `provide`)
    testing     Unit tests, property testing (`--seed`, `--trials`, `--replay`)
"#
            );
        }
        "language" => {
            println!(
                "{}",
                r#"# Arca Language Quick Reference (TS-Native Systems Syntax)
- Functions: `function add(a: i32, b: i32): i32 { return a + b }`
- Mutability: `const x = 1` (immutable), `let y = 2` (mutable; `++`, `--`, `+=`, `-=`, `*=`, `/=`)
- Types: `i32`, `i64`, `u8`, `u32`, `u64`, `f32`, `f64` (`number`), `boolean`, `string`, `T | null`, `T[]`
- Classes & Interfaces: `class User implements Show { id: i64; show(): string { return `${this.id}` } }`
- Loops & Control: `for (let i = 0; i < n; i++)`, `for (const x of xs)`, `switch (x) { case 1: ... default: ... }`, `===`, `!==`
- Errors: `function main(): i32 ! string` with `?` propagation, `fail`, and `defer`
- Templates & Output: `console.log(`hello ${name}`)`
- Capabilities: `@needs(Fs)` or `needs { Fs }`, scoped testing with `provide { MemFs } { ... }`
- Derives: `@derive(Json, Eq, Show) class User { id: i64; name: string }`
- Legacy migration: `arca fmt --migrate-ts <path>` converts `fn`/`let mut`/`->`/`none` to TS-native syntax
"#
            );
        }
        "std" => {
            println!(
                r#"# Arca Standard Library (`library/`)
- `std/io`, `std/fs`, `std/net`, `std/json`, `std/bytes`, `std/strings`, `std/math`, `std/services`
- Use `arca map library/std --sig --docs` to inspect live signatures.
"#
            );
        }
        "packages" => {
            println!(
                "{}",
                r#"# Arca Packages (`arca.toml` & `arca pkg`)
- First-party monorepo packages live in `pkg/<name>`:
    `csv = { source = "arca" }`
- Local path dependency:
    `mylib = { path = "../mylib" }`
- Git dependency:
    `web = { git = "https://...", tag = "v0.1.0" }`
- Commands: `arca pkg add|remove|update|lock|why|info|audit`
"#
            );
        }
        "caps" => {
            println!(
                "{}",
                r#"# Arca Host Capabilities (`caps` & `[[grant]]`)
- Canonical caps: Fs, Net, Process, Env, Stdio, Tty, Clock, Random, Db, Scheduler, Ffi
- Pure / sans-I/O package: `caps = []` in `[package]`
- Direct dep caps: `http = { source = "arca", caps = ["Net", "Clock"] }`
- Transitive dep grant:
    [[grant]]
    via = ["http", "tls"]
    caps = ["Fs"]
- Verify anytime with `arca pkg audit` (or `--json`).
"#
            );
        }
        "effects" => {
            println!(
                "{}",
                r#"# Arca Effects & Compile-Time Service Substitution
- Declare required services on functions:
    `fn load_port() -> i32 needs { Fs } ! string`
- Swap implementations in tests without mocks:
    `provide { MemFs } { ... }`
"#
            );
        }
        "testing" => {
            println!(
                r#"# Arca Testing & Property Verification
- Run tests: `arca test [target] [--filter NAME] [--seed N] [--trials N] [--replay TOKEN]`
- Pure sans-I/O packages (`caps = []`) test deterministically without touching disk or network.
"#
            );
        }
        other => {
            eprintln!("Unknown guide topic '{}'. Run 'arca guide list'.", other);
            process::exit(1);
        }
    }
}

fn collect_arca_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        if path.extension().and_then(|e| e.to_str()) == Some("arca") {
            out.push(path.to_path_buf());
        }
        return;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if name.starts_with('.') || name == "target" {
                continue;
            }
        }
        if p.is_dir() {
            collect_arca_files(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("arca") {
            out.push(p);
        }
    }
}

fn extract_symbols(file: &str, content: &str) -> Vec<SymbolEntry> {
    let mut out = Vec::new();
    let mut pending_docs: Vec<String> = Vec::new();

    for (idx, raw_line) in content.lines().enumerate() {
        let line = raw_line.trim();
        if let Some(doc) = line.strip_prefix("///") {
            pending_docs.push(doc.trim().to_string());
            continue;
        }
        if line.is_empty() || line.starts_with("//") || line.starts_with('@') {
            if line.is_empty() {
                pending_docs.clear();
            }
            continue;
        }

        let stripped = line
            .strip_prefix("pub ")
            .or_else(|| line.strip_prefix("export "))
            .unwrap_or(line);

        let parsed = if let Some(rest) = stripped.strip_prefix("function ") {
            extract_ident(rest).map(|n| ("fn", n))
        } else if let Some(rest) = stripped.strip_prefix("extern function ") {
            extract_ident(rest).map(|n| ("fn", n))
        } else if let Some(rest) = stripped.strip_prefix("fn ") {
            extract_ident(rest).map(|n| ("fn", n))
        } else if let Some(rest) = stripped.strip_prefix("extern fn ") {
            extract_ident(rest).map(|n| ("fn", n))
        } else if let Some(rest) = stripped.strip_prefix("class ") {
            extract_ident(rest).map(|n| ("struct", n))
        } else if let Some(rest) = stripped.strip_prefix("struct ") {
            extract_ident(rest).map(|n| ("struct", n))
        } else if let Some(rest) = stripped.strip_prefix("enum ") {
            extract_ident(rest).map(|n| ("enum", n))
        } else if let Some(rest) = stripped.strip_prefix("interface ") {
            extract_ident(rest).map(|n| ("cap", n))
        } else if let Some(rest) = stripped.strip_prefix("capability ") {
            extract_ident(rest).map(|n| ("cap", n))
        } else if let Some(rest) = stripped.strip_prefix("service ") {
            extract_ident(rest).map(|n| ("service", n))
        } else {
            None
        };

        if let Some((kind, name)) = parsed {
            let sig = line.split('{').next().unwrap_or(line).trim().to_string();
            out.push(SymbolEntry {
                kind: kind.to_string(),
                name,
                signature: sig,
                docs: pending_docs.join("\n"),
                file: file.to_string(),
                line: idx + 1,
            });
        }
        pending_docs.clear();
    }

    out
}

fn extract_ident(s: &str) -> Option<String> {
    let ident: String = s
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if ident.is_empty() {
        None
    } else {
        Some(ident)
    }
}
