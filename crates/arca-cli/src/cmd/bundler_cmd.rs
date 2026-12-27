//! CLI handlers for `arca bundle` and `arca dev` (fast zero-`node_modules` JS/TS/JSX bundler).

use arca_bundler::{bundle_entry, serve_dev, BundleFormat, BundleOptions};
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

pub fn handle_bundle(args: &[String]) {
    let mut entry: Option<PathBuf> = None;
    let mut out_path = PathBuf::from("dist/app.js");
    let mut minify = false;
    let mut sourcemap = false;
    let mut format = BundleFormat::Iife;
    let mut jsx_factory = "h".to_string();

    let mut i = 2;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "-o" || a == "--out" {
            if i + 1 < args.len() {
                out_path = PathBuf::from(&args[i + 1]);
                i += 2;
                continue;
            }
            eprintln!("Error: '{a}' requires an output path.");
            process::exit(1);
        } else if let Some(v) = a.strip_prefix("--out=") {
            out_path = PathBuf::from(v);
        } else if a == "--minify" || a == "-m" {
            minify = true;
        } else if a == "--sourcemap" {
            sourcemap = true;
        } else if let Some(v) = a.strip_prefix("--format=") {
            format = match v {
                "esm" | "es" => BundleFormat::Esm,
                "iife" => BundleFormat::Iife,
                other => {
                    eprintln!("Error: unknown format '{other}' (expected 'iife' or 'esm').");
                    process::exit(1);
                }
            };
        } else if let Some(v) = a.strip_prefix("--jsx-factory=") {
            jsx_factory = v.to_string();
        } else if a.starts_with('-') {
            eprintln!("Error: unknown flag '{a}' for 'arca bundle'.");
            process::exit(1);
        } else if entry.is_none() {
            entry = Some(PathBuf::from(a));
        }
        i += 1;
    }

    let entry = entry.unwrap_or_else(|| {
        eprintln!("Usage: arca bundle <entry.ts|tsx|js|jsx> [-o dist/app.js] [--minify] [--sourcemap] [--format=iife|esm] [--jsx-factory=h]");
        process::exit(1);
    });

    let opts = BundleOptions {
        entry: entry.clone(),
        minify,
        sourcemap,
        format,
        jsx_factory,
    };

    let output = match bundle_entry(&opts) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("Bundle error: {e}");
            process::exit(1);
        }
    };

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(e) = fs::create_dir_all(parent) {
                eprintln!("Error creating output dir '{}': {e}", parent.display());
                process::exit(1);
            }
        }
    }

    let mut js_bytes = output.js.clone();
    let map_path = out_path.with_extension(
        out_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!("{e}.map"))
            .unwrap_or_else(|| "js.map".to_string()),
    );
    if output.sourcemap_json.is_some() {
        if let Some(map_name) = map_path.file_name().and_then(|n| n.to_str()) {
            js_bytes.push_str(&format!("\n//# sourceMappingURL={map_name}\n"));
        }
    }

    if let Err(e) = fs::write(&out_path, js_bytes.as_bytes()) {
        eprintln!("Error writing bundle '{}': {e}", out_path.display());
        process::exit(1);
    }

    println!(
        "Bundled {} module(s) -> {} ({} bytes)",
        output.module_count,
        out_path.display(),
        js_bytes.len()
    );

    if !output.css.is_empty() {
        let css_path = out_path.with_extension("css");
        if let Err(e) = fs::write(&css_path, output.css.as_bytes()) {
            eprintln!("Error writing CSS '{}': {e}", css_path.display());
            process::exit(1);
        }
        println!(
            "Extracted CSS -> {} ({} bytes)",
            css_path.display(),
            output.css.len()
        );
    }

    if let Some(ref map_json) = output.sourcemap_json {
        if let Err(e) = fs::write(&map_path, map_json.as_bytes()) {
            eprintln!("Error writing source map '{}': {e}", map_path.display());
            process::exit(1);
        }
        println!(
            "Source map -> {} ({} bytes)",
            map_path.display(),
            map_json.len()
        );
    }
}

pub fn handle_dev(args: &[String]) {
    let mut dir = PathBuf::from(".");
    let mut port: u16 = 5173;

    let mut i = 2;
    while i < args.len() {
        let a = args[i].as_str();
        if let Some(v) = a.strip_prefix("--port=") {
            port = v.parse::<u16>().unwrap_or_else(|_| {
                eprintln!("Error: invalid port '{v}'.");
                process::exit(1);
            });
        } else if a == "--port" || a == "-p" {
            if i + 1 < args.len() {
                port = args[i + 1].parse::<u16>().unwrap_or_else(|_| {
                    eprintln!("Error: invalid port '{}'.", args[i + 1]);
                    process::exit(1);
                });
                i += 2;
                continue;
            }
            eprintln!("Error: '{a}' requires a port number.");
            process::exit(1);
        } else if a.starts_with('-') {
            eprintln!("Error: unknown flag '{a}' for 'arca dev'.");
            process::exit(1);
        } else {
            dir = PathBuf::from(a);
        }
        i += 1;
    }

    if !Path::new(&dir).is_dir() {
        eprintln!("Error: directory '{}' does not exist.", dir.display());
        process::exit(1);
    }

    if let Err(e) = serve_dev(&dir, port) {
        eprintln!("Dev server error: {e}");
        process::exit(1);
    }
}
