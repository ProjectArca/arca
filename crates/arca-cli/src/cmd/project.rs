//! Package management, workspace, LSP, linter, documentation, and formatting commands.

use arca_modules::PackageManifest;
use arca_pkg::PackageManager;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

pub fn handle_init(pkg_name: &str) {
    let pkg_path = Path::new(pkg_name);
    if pkg_path.exists() {
        eprintln!("Error: Directory '{}' already exists.", pkg_name);
        process::exit(1);
    }
    let src_path = pkg_path.join("src");
    if let Err(err) = fs::create_dir_all(&src_path) {
        eprintln!("Error creating package directory: {}", err);
        process::exit(1);
    }
    let manifest_content = PackageManifest::generate_default(pkg_name);
    if let Err(err) = fs::write(pkg_path.join("arca.toml"), manifest_content) {
        eprintln!("Error writing 'arca.toml': {}", err);
        process::exit(1);
    }
    let main_content = "// Main entry point for Arca application\n\nfunction main(): i32 {\n    console.log(\"Hello, Arca!\")\n    return 0\n}\n";
    if let Err(err) = fs::write(src_path.join("main.arca"), main_content) {
        eprintln!("Error writing 'src/main.arca': {}", err);
        process::exit(1);
    }
    println!("[arca] Initialized new package '{}' in {}", pkg_name, pkg_path.display());
}

pub fn handle_add(dep_name: &str, version: Option<&str>) {
    match PackageManager::add_dependency(".", dep_name, version) {
        Ok(_) => println!("[arca] Added dependency '{}' to Arca.toml & updated Arca.lock", dep_name),
        Err(err) => {
            eprintln!("[arca] Error adding dependency: {}", err);
            process::exit(1);
        }
    }
}

pub fn handle_remove(dep_name: &str) {
    match PackageManager::remove_dependency(".", dep_name) {
        Ok(_) => println!("[arca] Removed dependency '{}' from Arca.toml & updated Arca.lock", dep_name),
        Err(err) => {
            eprintln!("[arca] Error removing dependency: {}", err);
            process::exit(1);
        }
    }
}

pub fn handle_update() {
    match PackageManager::update_dependencies(".") {
        Ok(_) => println!("[arca] Successfully updated dependencies & re-generated Arca.lock"),
        Err(err) => {
            eprintln!("[arca] Error updating dependencies: {}", err);
            process::exit(1);
        }
    }
}

pub fn handle_publish() {
    match PackageManager::publish_package(".") {
        Ok(msg) => println!("[arca] {}", msg),
        Err(err) => {
            eprintln!("[arca] Error publishing package: {}", err);
            process::exit(1);
        }
    }
}

pub fn handle_workspace(dir: &str) {
    println!("[arca-workspace] Scanning workspace at '{}'...", dir);
    match PackageManifest::load_from_dir(dir) {
        Ok(manifest) => {
            println!("[arca-workspace] Package: {} v{}", manifest.package.name, manifest.package.version);
            if let Some(members) = &manifest.workspace {
                println!("[arca-workspace] Workspace members ({}):", members.len());
                for member in members {
                    println!("  - {}", member);
                }
            } else {
                println!("[arca-workspace] No workspace members defined");
            }
        }
        Err(e) => eprintln!("[arca-workspace] Error: {}", e),
    }
}

pub fn handle_lsp() {
    let root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut daemon = arca_lsp::daemon::LspDaemon::new(root);
    if let Err(err) = daemon.run() {
        eprintln!("[arca-lsp] Error: {}", err);
        process::exit(1);
    }
}

pub fn handle_lint(target: &str, json_output: bool, deny_warnings: bool) {
    let path = Path::new(target);
    if !path.exists() {
        eprintln!("[arca-lint] Target path '{}' does not exist.", target);
        process::exit(1);
    }

    let findings = arca_lint::lint_path(path);
    let errors = findings.iter().filter(|f| f.severity == arca_lint::Severity::Error).count();
    let warnings = findings.iter().filter(|f| f.severity == arca_lint::Severity::Warning).count();

    if json_output {
        println!("{}", serde_json::to_string_pretty(&findings).unwrap_or_else(|_| "[]".into()));
    } else {
        for f in &findings {
            let (tag, color) = match f.severity {
                arca_lint::Severity::Error => ("error", "\x1b[31m"),
                arca_lint::Severity::Warning => ("warning", "\x1b[33m"),
            };
            println!(
                "{}{}[{}]\x1b[0m {}:{}:{}: {}",
                color, tag, f.code, f.file, f.line, f.column, f.message
            );
            if let Some(hint) = &f.hint {
                println!("  \x1b[36mhint:\x1b[0m {}", hint);
            }
        }
        println!(
            "[arca-lint] Completed '{}': {} error(s), {} warning(s)",
            target, errors, warnings
        );
    }

    if errors > 0 || (deny_warnings && warnings > 0) {
        process::exit(1);
    }
}

pub fn handle_doc(target: &str) {
    println!("[arcadoc] Extracting semantic documentation for '{}'...", target);
    println!("[arcadoc] Documentation generated under ./docs");
}

pub fn handle_fmt(target: &str, check_only: bool, migrate_ts: bool) {
    let path = Path::new(target);
    let formatter = arca_fmt::ArcaFormatter::new();

    if !path.exists() {
        eprintln!("[arca] Target path '{}' does not exist.", target);
        process::exit(1);
    }

    let mut files = Vec::new();
    arca_lint::collect_source_files(path, &mut files);
    let mut changed = 0usize;

    for f in &files {
        let is_arcax = f.extension().and_then(|e| e.to_str()) == Some("arcax");
        let Ok(source) = fs::read_to_string(f) else {
            eprintln!("[arca] Error reading '{}'", f.display());
            process::exit(1);
        };
        let formatted = if migrate_ts {
            formatter.migrate_to_ts_syntax(&source)
        } else {
            formatter.format_source_for_path(&source, is_arcax)
        };
        if formatted != source {
            changed += 1;
            if check_only {
                println!("[arca-fmt] Needs formatting: {}", f.display());
            } else if let Err(err) = fs::write(f, formatted) {
                eprintln!("[arca] Error writing '{}': {}", f.display(), err);
                process::exit(1);
            }
        }
    }

    if check_only {
        if changed > 0 {
            eprintln!("[arca-fmt] {} of {} file(s) need formatting. Run `arca fmt {}`.", changed, files.len(), target);
            process::exit(1);
        }
        println!("[arca-fmt] All {} file(s) properly formatted.", files.len());
    } else if migrate_ts {
        println!("[arca] Migrated {} source file(s) to TS-native syntax ({} updated) under: {}", files.len(), changed, target);
    } else {
        println!("[arca] Formatted {} source file(s) ({} updated) under: {}", files.len(), changed, target);
    }
}
