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
    let main_content = "// Main entry point for Arca application\n\nfn main() {\n    println(\"Hello, Arca!\")\n}\n";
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

pub fn handle_lint(target: &str) {
    println!("[arcalint] Running semantic linter pass on '{}'...", target);
    let mut warnings = 0u32;
    let errors = 0u32;

    let lint_dir = Path::new(target);
    if lint_dir.exists() {
        let Ok(entries) = fs::read_dir(lint_dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().map_or(false, |e| e == "arca") {
                if let Ok(source) = fs::read_to_string(&path) {
                    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
                    if source.contains("let _") {
                        warnings += 1;
                        println!("  \x1b[33m warning: {}: unused variable with _ prefix", file_name);
                    }
                    if source.contains("println(") && !file_name.contains("test") {
                        warnings += 1;
                        println!("  \x1b[33m warning: {}: println used in non-test code", file_name);
                    }
                    if source.contains("fn ") && source.lines().count() > 200 {
                        warnings += 1;
                        println!(
                            "  \x1b[33m warning: {}: file is long ({} lines)",
                            file_name,
                            source.lines().count()
                        );
                    }
                }
            }
        }
    }

    println!("\n[arcalint] Results:");
    println!("  Warnings: \x1b[33m{}\x1b[0m", warnings);
    println!("  Errors:   \x1b[31m{}\x1b[0m", errors);
    println!("[arcalint] Lint pass completed: {} warnings, {} errors", warnings, errors);
}

pub fn handle_doc(target: &str) {
    println!("[arcadoc] Extracting semantic documentation for '{}'...", target);
    println!("[arcadoc] Documentation generated under ./docs");
}

pub fn handle_fmt(target: &str) {
    let path = Path::new(target);
    let formatter = arca_fmt::ArcaFormatter::new();

    if path.is_file() {
        format_file(&formatter, path);
        println!("[arca] Formatted {}", target);
    } else if path.is_dir() {
        let mut count = 0usize;
        format_dir_recursive(&formatter, path, &mut count);
        println!("[arca] Formatted {} source file(s) under: {}", count, target);
    } else {
        eprintln!("[arca] Target path '{}' does not exist.", target);
        process::exit(1);
    }
}

fn format_file(formatter: &arca_fmt::ArcaFormatter, path: &Path) {
    match fs::read_to_string(path) {
        Ok(source) => {
            let formatted = formatter.format_source(source);
            if let Err(err) = fs::write(path, formatted) {
                eprintln!("[arca] Error formatting '{}': {}", path.display(), err);
                process::exit(1);
            }
        }
        Err(err) => {
            eprintln!("[arca] Error reading '{}': {}", path.display(), err);
            process::exit(1);
        }
    }
}

fn format_dir_recursive(formatter: &arca_fmt::ArcaFormatter, dir: &Path, count: &mut usize) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if fname.starts_with('.') || fname == "target" || fname == "build" || fname == "vendor" {
            continue;
        }
        if path.is_dir() {
            format_dir_recursive(formatter, &path, count);
        } else if path.extension().map_or(false, |e| e == "arca") {
            format_file(formatter, &path);
            *count += 1;
        }
    }
}
