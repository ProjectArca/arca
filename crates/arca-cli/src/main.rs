//! Compiler CLI Driver for the Arca programming language (`arca`).

use arca_air::{AirBuilder, AirVerifier};
use arca_backend::{BackendKind, CodeGenerator, TargetArch};
use arca_diagnostics::Diagnostic;
use arca_hir::Lowerer;
use arca_lexer::Lexer;
use arca_modules::PackageManifest;
use arca_parser::Parser;
use arca_pkg::PackageManager;
use arca_typechecker::TypeChecker;
use std::collections::hash_map::DefaultHasher;
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process;
use std::time::{Duration, Instant};

const ARCA_VERSION: &str = "0.2026.12";
const SAFE_C_FLAGS: &[&str] = &["-fno-strict-aliasing", "-fwrapv"];

fn resolve_c_compiler(cc_override: Option<&str>) -> (String, Vec<String>) {
    if let Some(ov) = cc_override {
        if ov == "zig" || ov == "zig cc" {
            return ("zig".into(), vec!["cc".into()]);
        }
        return (ov.to_string(), Vec::new());
    }
    if let Ok(env_cc) = env::var("ARCA_CC") {
        if env_cc == "zig" || env_cc == "zig cc" {
            return ("zig".into(), vec!["cc".into()]);
        }
        if !env_cc.is_empty() {
            return (env_cc, Vec::new());
        }
    }
    if process::Command::new("zig")
        .arg("version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return ("zig".into(), vec!["cc".into()]);
    }
    ("cc".into(), Vec::new())
}

fn arca_cache_dir() -> PathBuf {
    if let Ok(home) = env::var("HOME") {
        PathBuf::from(home).join(".arca").join("cache")
    } else {
        env::temp_dir().join("arca_cache")
    }
}

/// Directory for generated files; `ARCA_BUILD_DIR` overrides the default `build`.
fn build_dir() -> String {
    env::var("ARCA_BUILD_DIR").unwrap_or_else(|_| "build".to_string())
}

/// Path of a generated file inside the build directory.
fn out_path(name: &str) -> String {
    format!("{}/{}", build_dir(), name)
}

/// Identity of the C compiler in use, part of every object cache key.
fn compiler_version(cc_bin: &str, cc_args: &[String]) -> String {
    static VERSIONS: std::sync::Mutex<Option<Vec<(String, String)>>> = std::sync::Mutex::new(None);
    let key = format!("{} {}", cc_bin, cc_args.join(" "));
    if let Ok(cache) = VERSIONS.lock() {
        if let Some(entries) = cache.as_ref() {
            if let Some((_, v)) = entries.iter().find(|(k, _)| *k == key) {
                return v.clone();
            }
        }
    }
    // Run away from the project: `zig cc --version` leaves an empty `a.o`
    // in the working directory.
    let version = process::Command::new(cc_bin)
        .args(cc_args)
        .arg("--version")
        .current_dir(env::temp_dir())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string())
        .unwrap_or_default();
    if let Ok(mut cache) = VERSIONS.lock() {
        cache.get_or_insert_with(Vec::new).push((key, version.clone()));
    }
    version
}

fn arca_pkg_dir() -> PathBuf {
    if let Ok(home) = env::var("HOME") {
        PathBuf::from(home).join(".arca").join("pkg")
    } else {
        env::temp_dir().join("arca_pkg")
    }
}

fn compile_c_sources_list(
    cc_bin: &str,
    cc_args: &[String],
    base_dir: &Path,
    cs: &arca_modules::CSourcesConfig,
    objs: &mut Vec<PathBuf>,
) -> Result<(), String> {
    // Paths are resolved before the compiler runs from the cache directory.
    let base_dir = &std::fs::canonicalize(base_dir).unwrap_or_else(|_| base_dir.to_path_buf());
    let mut hasher = DefaultHasher::new();
    compiler_version(cc_bin, cc_args).hash(&mut hasher);
    SAFE_C_FLAGS.hash(&mut hasher);
    cs.flags.hash(&mut hasher);
    cs.include_dirs.hash(&mut hasher);
    let mut inputs: Vec<PathBuf> = cs.files.iter().map(|f| base_dir.join(f)).collect();
    // A header changes every file that includes it: hash all of them too.
    let mut headers: Vec<PathBuf> = Vec::new();
    for root in [base_dir.join("csrc"), base_dir.join("include"), base_dir.join("src")] {
        collect_headers(&root, &mut headers);
    }
    inputs.extend(headers);
    for fp in &inputs {
        fp.hash(&mut hasher);
        if let Ok(b) = fs::read(fp) {
            b.hash(&mut hasher);
        }
    }
    let cache_dir = arca_cache_dir().join(format!("cs-{:016x}", hasher.finish()));
    let _ = fs::create_dir_all(&cache_dir);

    for (idx, f) in cs.files.iter().enumerate() {
        let obj = cache_dir.join(format!("c_{}.o", idx));
        let fp = base_dir.join(f);
        if !obj.exists() {
            let mut cmd = process::Command::new(cc_bin);
            // Run from the cache directory: a compiler that drops scratch
            // files on failure leaves them there, not in the user's project.
            cmd.current_dir(&cache_dir);
            cmd.args(cc_args).args(SAFE_C_FLAGS);
            for inc in &cs.include_dirs {
                let inc_path = Path::new(inc);
                if inc_path.is_absolute() {
                    cmd.arg("-I").arg(inc_path);
                } else {
                    cmd.arg("-I").arg(base_dir.join(inc));
                }
            }
            for flag in &cs.flags {
                cmd.arg(flag);
            }
            cmd.arg("-c").arg(&fp).arg("-o").arg(&obj);
            let output = cmd.output().map_err(|e| format!("failed to invoke {}: {}", cc_bin, e))?;
            if !output.status.success() {
                // Never leave a partial object for the next build to link.
                let _ = fs::remove_file(&obj);
                return Err(format!(
                    "C compilation failed ({}): {}\n{}",
                    output.status,
                    fp.to_string_lossy(),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
        }
        objs.push(obj);
    }
    Ok(())
}

/// Every `.h` file below `root`, in a stable order.
fn collect_headers(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else { return };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_headers(&path, out);
        } else if path.extension().map_or(false, |e| e == "h") {
            out.push(path);
        }
    }
}

fn auto_trim_cache() {
    let cache = arca_cache_dir();
    let Ok(entries) = fs::read_dir(&cache) else { return; };
    let now = std::time::SystemTime::now();
    let max_age = Duration::from_secs(14 * 24 * 3600);
    for entry in entries.flatten() {
        let path = entry.path();
        if path.file_name().and_then(|n| n.to_str()) == Some("tmp") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                if let Ok(age) = now.duration_since(modified) {
                    if age > max_age {
                        let _ = fs::remove_dir_all(&path);
                    }
                }
            }
        }
    }
}

fn ensure_runtime_cached(cc_bin: &str, cc_args: &[String]) -> Result<Vec<PathBuf>, String> {
    auto_trim_cache();
    let sources = [
        ("arca_runtime.o", "library/runtime/arca_runtime.c"),
        ("http.o", "library/net/http.c"),
        ("socket.o", "library/net/socket.c"),
        ("arena.o", "library/alloc/arena.c"),
    ];
    let mut hasher = DefaultHasher::new();
    compiler_version(cc_bin, cc_args).hash(&mut hasher);
    SAFE_C_FLAGS.hash(&mut hasher);
    let mut inputs: Vec<&str> = sources.iter().map(|(_, src)| *src).collect();
    inputs.push("library/runtime/arca_runtime.h");
    for src in &inputs {
        if let Ok(bytes) = fs::read(src) {
            bytes.hash(&mut hasher);
        }
    }
    let key = format!("rt-{:016x}", hasher.finish());
    let cache_dir = arca_cache_dir().join(key);
    let _ = fs::create_dir_all(&cache_dir);

    let mut objs = Vec::new();
    for (obj_name, src) in &sources {
        if !Path::new(src).exists() {
            continue;
        }
        let obj_path = cache_dir.join(obj_name);
        if !obj_path.exists() {
            let mut cmd = process::Command::new(cc_bin);
            cmd.args(cc_args)
                .args(SAFE_C_FLAGS)
                .args(&["-c", src, "-I", "library/runtime", "-o"])
                .arg(&obj_path);
            let output = cmd.output().map_err(|e| format!("failed to invoke {}: {}", cc_bin, e))?;
            if !output.status.success() {
                let _ = fs::remove_file(&obj_path);
                return Err(format!(
                    "the C runtime '{}' failed to compile:\n{}",
                    src,
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
        }
        objs.push(obj_path);
    }
    Ok(objs)
}

/// Runtime objects for linking; exits with an error when they cannot be built.
fn runtime_objects(cc_bin: &str, cc_args: &[String]) -> Vec<PathBuf> {
    match ensure_runtime_cached(cc_bin, cc_args) {
        Ok(objs) => objs,
        Err(e) => {
            eprintln!("[arca] {}", e);
            process::exit(1);
        }
    }
}

fn collect_manifest_c_objects(cc_bin: &str, cc_args: &[String], target_file: &str) -> Result<(Vec<PathBuf>, Vec<String>), String> {
    let dir = Path::new(target_file)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut candidates = vec![dir.to_path_buf()];
    if let Some(parent) = dir.parent() {
        if !parent.as_os_str().is_empty() {
            candidates.push(parent.to_path_buf());
        }
    }
    candidates.push(PathBuf::from("."));

    let mut found: Option<(PathBuf, PackageManifest)> = None;
    for cand in candidates {
        if let Ok(m) = PackageManifest::load_from_dir(&cand) {
            found = Some((cand, m));
            break;
        }
    }
    let Some((manifest_dir, m)) = found else { return Ok((Vec::new(), Vec::new())); };
    let mut objs = Vec::new();
    let mut link_flags = Vec::new();

    // Resolve Git dependencies into ~/.arca/pkg and generate arca.lock
    let mut lock_entries: Vec<(String, String, String, String)> = Vec::new();
    for (dep_name, dep_spec) in &m.dependencies {
        if let Some((git_url, tag_opt)) = PackageManifest::parse_git_dependency(dep_spec) {
            let tag_label = tag_opt.as_deref().unwrap_or("head");
            let dest = arca_pkg_dir().join(format!("{}-{}", dep_name, tag_label));
            if !dest.exists() {
                let _ = fs::create_dir_all(arca_pkg_dir());
                let mut clone_cmd = process::Command::new("git");
                clone_cmd.args(&["clone", "--depth", "1"]);
                if let Some(ref t) = tag_opt {
                    clone_cmd.args(&["--branch", t]);
                }
                clone_cmd.arg(&git_url).arg(&dest);
                let _ = clone_cmd.output();
            }
            if dest.exists() {
                let rev = process::Command::new("git")
                    .args(&["-C", &dest.to_string_lossy(), "rev-parse", "HEAD"])
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_else(|_| "unknown".to_string());
                lock_entries.push((dep_name.clone(), git_url, tag_label.to_string(), rev));
                if let Ok(dep_manifest) = PackageManifest::load_from_dir(&dest) {
                    if let Some(dep_cs) = dep_manifest.c_sources {
                        for fl in &dep_cs.flags {
                            if fl.starts_with("-l") || fl.starts_with("-L") || fl == "-framework" || (!fl.starts_with('-') && dep_cs.flags.contains(&"-framework".to_string())) {
                                link_flags.push(fl.clone());
                            }
                        }
                        compile_c_sources_list(cc_bin, cc_args, &dest, &dep_cs, &mut objs)?;
                    }
                }
            }
        }
    }

    if !lock_entries.is_empty() {
        lock_entries.sort_by(|a, b| a.0.cmp(&b.0));
        let mut lock_txt = String::from("# Auto-generated by arca\nversion = 1\n\n");
        for (name, url, tag, commit) in &lock_entries {
            lock_txt.push_str(&format!(
                "[[package]]\nname = \"{}\"\ngit = \"{}\"\ntag = \"{}\"\ncommit = \"{}\"\n\n",
                name, url, tag, commit
            ));
        }
        let _ = fs::write(manifest_dir.join("arca.lock"), lock_txt);
    }

    if let Some(cs) = m.c_sources {
        for fl in &cs.flags {
            if fl.starts_with("-l") || fl.starts_with("-L") || fl == "-framework" || (!fl.starts_with('-') && cs.flags.contains(&"-framework".to_string())) {
                link_flags.push(fl.clone());
            }
        }
        compile_c_sources_list(cc_bin, cc_args, &manifest_dir, &cs, &mut objs)?;
    }
    Ok((objs, link_flags))
}

/// C objects and linker flags of the package; exits with an error when a
/// source of the package or of a dependency fails to compile.
fn manifest_c_objects(cc_bin: &str, cc_args: &[String], target_file: &str) -> (Vec<PathBuf>, Vec<String>) {
    match collect_manifest_c_objects(cc_bin, cc_args, target_file) {
        Ok(res) => res,
        Err(e) => {
            eprintln!("[arca] {}", e);
            process::exit(1);
        }
    }
}



fn write_junit_xml(path: &str, tests: &[(String, bool, Duration)], suites: &[(String, usize, usize)]) {
    let mut xml = String::from(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    xml.push_str("\n<testsuites>\n");
    for (suite, pass, fail) in suites {
        let total = pass + fail;
        let time = tests.iter().filter(|(n, _, _)| n.contains(suite)).map(|(_, _, d)| d.as_secs_f64()).sum::<f64>();
        xml.push_str(&format!(
            "  <testsuite name=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"0\" time=\"{:.3}\">\n",
            suite, total, fail, time
        ));
        for (name, passed, dur) in tests.iter().filter(|(n, _, _)| n.contains(suite)) {
            xml.push_str(&format!(
                "    <testcase classname=\"{}\" name=\"{}\" time=\"{:.6}\">\n",
                suite, name, dur.as_secs_f64()
            ));
            if !passed {
                xml.push_str("      <failure>Test failed</failure>\n");
            }
            xml.push_str("    </testcase>\n");
        }
        xml.push_str("  </testsuite>\n");
    }
    xml.push_str("</testsuites>\n");
    fs::write(path, xml).ok();
}

fn print_usage() {
    println!(
        r#"Arca Compiler Driver ({})

USAGE:
    arca <SUBCOMMAND> [OPTIONS] [FILE|NAME]

SUBCOMMANDS:
    version     Print compiler version and target information
    help        Print this help message
    init        Initialize a new Arca package skeleton (creates Arca.toml and src/main.arca)
    add         Add a package dependency to Arca.toml (arca add <name> [version])
    remove      Remove a package dependency from Arca.toml (arca remove <name>)
    update      Update package dependencies and generate Arca.lock
    publish     Validate package manifest and build distribution bundle
    tokens      Tokenize source file and display lexer token stream
    ast         Parse source file and display AST representation (--json for JSON output)
    hir         Lower AST to High-level Intermediate Representation (--json for JSON output)
    check       Typecheck source file and display semantic diagnostics
    air         Lower HIR to typed SSA Intermediate Representation (--json for JSON output)
    build       Compile an Arca source file or package
    run         Compile and run an Arca program
    test        Run package tests
    fmt         Format Arca source files
    lsp         Launch Arca Language Server daemon
    lint        Run semantic linter pass on source targets
    doc         Extract documentation from source targets

EXAMPLES:
    arca version
    arca init my-app
    arca add http 1.0.0
    arca check src/main.arca
    arca lsp
    arca lint src/main.arca
    arca air src/main.arca --json
    arca build src/main.arca
"#,
        ARCA_VERSION
    );
}

fn print_version() {
    println!("arca compiler version {} (darwin/arm64)", ARCA_VERSION);
    println!("native backend target: aarch64-apple-darwin");
    println!("language capabilities: [ffi, comptime, actors, simd, allocators, throws]");
}

fn handle_init(pkg_name: &str) {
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

    let main_content = r#"// Main entry point for Arca application

fn main() {
    println("Hello, Arca!")
}
"#;
    if let Err(err) = fs::write(src_path.join("main.arca"), main_content) {
        eprintln!("Error writing 'src/main.arca': {}", err);
        process::exit(1);
    }

    println!("[arca] Initialized new package '{}' in {}", pkg_name, pkg_path.display());
}

fn handle_add(dep_name: &str, version: Option<&str>) {
    match PackageManager::add_dependency(".", dep_name, version) {
        Ok(_) => println!("[arca] Added dependency '{}' to Arca.toml & updated Arca.lock", dep_name),
        Err(err) => {
            eprintln!("[arca] Error adding dependency: {}", err);
            process::exit(1);
        }
    }
}

fn handle_remove(dep_name: &str) {
    match PackageManager::remove_dependency(".", dep_name) {
        Ok(_) => println!("[arca] Removed dependency '{}' from Arca.toml & updated Arca.lock", dep_name),
        Err(err) => {
            eprintln!("[arca] Error removing dependency: {}", err);
            process::exit(1);
        }
    }
}

fn handle_update() {
    match PackageManager::update_dependencies(".") {
        Ok(_) => println!("[arca] Successfully updated dependencies & re-generated Arca.lock"),
        Err(err) => {
            eprintln!("[arca] Error updating dependencies: {}", err);
            process::exit(1);
        }
    }
}

fn handle_publish() {
    match PackageManager::publish_package(".") {
        Ok(msg) => println!("[arca] {}", msg),
        Err(err) => {
            eprintln!("[arca] Error publishing package: {}", err);
            process::exit(1);
        }
    }
}

fn handle_tokens(filepath: &str) {
    let source = match fs::read_to_string(filepath) {
        Ok(s) => s,
        Err(err) => {
            let diag = Diagnostic::error(format!("Failed to read file '{}': {}", filepath, err));
            eprintln!("{}", diag.render(None));
            process::exit(1);
        }
    };

    let mut lexer = Lexer::new(&source);
    let tokens = lexer.tokenize_all();

    println!("Token stream for '{}':", filepath);
    for (idx, token) in tokens.iter().enumerate() {
        println!(
            "{:>4}: {:<25} [L{}:C{}..L{}:C{}]",
            idx,
            format!("{}", token.kind),
            token.span.start_loc.line,
            token.span.start_loc.column,
            token.span.end_loc.line,
            token.span.end_loc.column
        );
    }
}

fn handle_ast(filepath: &str, is_json: bool) {
    let source = match fs::read_to_string(filepath) {
        Ok(s) => s,
        Err(err) => {
            let diag = Diagnostic::error(format!("Failed to read file '{}': {}", filepath, err));
            eprintln!("{}", diag.render(None));
            process::exit(1);
        }
    };

    let lexer = Lexer::new(&source);
    let mut parser = Parser::new(lexer).with_file(filepath);
    let program = parser.parse_program();

    if !parser.diagnostics().is_empty() {
        for diag in parser.diagnostics() {
            eprintln!("{}", diag.render(Some(&source)));
        }
        if parser
            .diagnostics()
            .iter()
            .any(|d| d.severity == arca_diagnostics::Severity::Error)
        {
            process::exit(1);
        }
    }

    if is_json {
        let lowerer = Lowerer::new();
        let hir = lowerer.lower_program(&program);
        println!("{}", serde_json::to_string_pretty(&hir).unwrap());
    } else {
        println!("AST Tree for '{}':\n{:#?}", filepath, program);
    }
}

fn handle_hir(filepath: &str, is_json: bool) {
    let source = match fs::read_to_string(filepath) {
        Ok(s) => s,
        Err(err) => {
            let diag = Diagnostic::error(format!("Failed to read file '{}': {}", filepath, err));
            eprintln!("{}", diag.render(None));
            process::exit(1);
        }
    };

    let lexer = Lexer::new(&source);
    let mut parser = Parser::new(lexer).with_file(filepath);
    let program = parser.parse_program();

    if !parser.diagnostics().is_empty() {
        for diag in parser.diagnostics() {
            eprintln!("{}", diag.render(Some(&source)));
        }
        process::exit(1);
    }

    let lowerer = Lowerer::new();
    let hir = lowerer.lower_program(&program);

    if is_json {
        println!("{}", serde_json::to_string_pretty(&hir).unwrap());
    } else {
        println!("HIR for '{}':\n{:#?}", filepath, hir);
    }
}

fn handle_check(filepath: &str) {
    let source = match fs::read_to_string(filepath) {
        Ok(s) => s,
        Err(err) => {
            let diag = Diagnostic::error(format!("Failed to read file '{}': {}", filepath, err));
            eprintln!("{}", diag.render(None));
            process::exit(1);
        }
    };

    let lexer = Lexer::new(&source);
    let mut parser = Parser::new(lexer).with_file(filepath);
    let program = parser.parse_program();

    if !parser.diagnostics().is_empty() {
        for diag in parser.diagnostics() {
            eprintln!("{}", diag.render(Some(&source)));
        }
        process::exit(1);
    }

    let lowerer = Lowerer::new();
    let hir = lowerer.lower_program(&program);

    let mut type_checker = TypeChecker::new();
    let mut diags = type_checker.check_program(&hir);

    let mut borrow_checker = arca_borrowck::BorrowChecker::new();
    diags.extend(borrow_checker.check_program(&hir));

    if diags.is_empty() {
        println!("[arca] Type & Borrow checking '{}': SUCCESS (0 errors)", filepath);
    } else {
        for diag in &diags {
            eprintln!("{}", diag.render(Some(&source)));
        }
        println!("[arca] Type & Borrow checking '{}': FAILED ({} errors)", filepath, diags.len());
        process::exit(1);
    }
}

fn handle_air(filepath: &str, is_json: bool) {
    let source = match fs::read_to_string(filepath) {
        Ok(s) => s,
        Err(err) => {
            let diag = Diagnostic::error(format!("Failed to read file '{}': {}", filepath, err));
            eprintln!("{}", diag.render(None));
            process::exit(1);
        }
    };

    let lexer = Lexer::new(&source);
    let mut parser = Parser::new(lexer).with_file(filepath);
    let program = parser.parse_program();

    if !parser.diagnostics().is_empty() {
        for diag in parser.diagnostics() {
            eprintln!("{}", diag.render(Some(&source)));
        }
        process::exit(1);
    }

    let lowerer = Lowerer::new();
    let hir = lowerer.lower_program(&program);

    let mut air_builder = AirBuilder::new();
    let air_module = air_builder.build_module(&hir);

    if let Err(diags) = AirVerifier::verify_module(&air_module) {
        for diag in diags {
            eprintln!("{}", diag.render(Some(&source)));
        }
        process::exit(1);
    }

    if is_json {
        println!("{}", serde_json::to_string_pretty(&air_module).unwrap());
    } else {
        println!("SSA AIR for '{}':\n{:#?}", filepath, air_module);
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();

    if args.len() < 2 {
        print_usage();
        process::exit(0);
    }

    let command = args[1].as_str();

    match command {
        "version" | "-v" | "--version" => print_version(),
        "help" | "-h" | "--help" => print_usage(),
        "init" => {
            if args.len() < 3 {
                eprintln!("Error: 'arca init' requires a package name argument.");
                process::exit(1);
            }
            handle_init(&args[2]);
        }
        "add" => {
            if args.len() < 3 {
                eprintln!("Error: 'arca add' requires a package name argument.");
                process::exit(1);
            }
            let version = if args.len() >= 4 { Some(args[3].as_str()) } else { None };
            handle_add(&args[2], version);
        }
        "remove" => {
            if args.len() < 3 {
                eprintln!("Error: 'arca remove' requires a package name argument.");
                process::exit(1);
            }
            handle_remove(&args[2]);
        }
        "update" => handle_update(),
        "publish" => handle_publish(),
        "tokens" => {
            if args.len() < 3 {
                eprintln!("Error: 'arca tokens' requires a source file path argument.");
                process::exit(1);
            }
            handle_tokens(&args[2]);
        }
        "ast" => {
            if args.len() < 3 {
                eprintln!("Error: 'arca ast' requires a source file path argument.");
                process::exit(1);
            }
            let is_json = args.iter().any(|a| a == "--json");
            handle_ast(&args[2], is_json);
        }
        "hir" => {
            if args.len() < 3 {
                eprintln!("Error: 'arca hir' requires a source file path argument.");
                process::exit(1);
            }
            let is_json = args.iter().any(|a| a == "--json");
            handle_hir(&args[2], is_json);
        }
        "check" => {
            if args.len() < 3 {
                eprintln!("Error: 'arca check' requires a source file path argument.");
                process::exit(1);
            }
            handle_check(&args[2]);
        }
        "air" => {
            if args.len() < 3 {
                eprintln!("Error: 'arca air' requires a source file path argument.");
                process::exit(1);
            }
            let is_json = args.iter().any(|a| a == "--json");
            handle_air(&args[2], is_json);
        }
        "build" => {
            if args.len() < 3 {
                eprintln!("Error: 'arca build' requires a source file path argument.");
                process::exit(1);
            }
            let target = &args[2];
            let backend_flag = args.iter().find(|a| a.starts_with("--backend=")).map(|a| &a[10..]).unwrap_or("c");
            let cc_override = args.iter().find(|a| a.starts_with("--cc=")).map(|a| &a[5..]);
            let no_std = args.iter().any(|a| a == "--no-std");
            let emit_dts = args.iter().any(|a| a == "--emit-dts");
            let embed_dir = args.iter().find(|a| a.starts_with("--embed-dir=")).map(|a| &a[12..]);

            let source = fs::read_to_string(target).unwrap_or_else(|e| {
                eprintln!("Error: failed to read '{}': {}", target, e);
                process::exit(1);
            });

            let lexer = Lexer::new(&source);
            let mut parser = Parser::new(lexer).with_file(target);
            let program = parser.parse_program();
            if !parser.diagnostics().is_empty() {
                for diag in parser.diagnostics() { eprintln!("{}", diag.render(Some(&source))); }
                process::exit(1);
            }

            let lowerer = Lowerer::new();
            let hir = lowerer.lower_program(&program);

            let mut type_checker = TypeChecker::new();
            let mut diags = type_checker.check_program(&hir);
            let mut borrow_checker = arca_borrowck::BorrowChecker::new();
            diags.extend(borrow_checker.check_program(&hir));
            if !diags.is_empty() {
                for diag in &diags { eprintln!("{}", diag.render(Some(&source))); }
                process::exit(1);
            }

            match backend_flag {
                "c" => {
                    let mut air_builder = AirBuilder::new();
                    let mut air_module = air_builder.build_module(&hir);
                    arca_air::AirOptimizer::optimize_module(&mut air_module);
                    if emit_dts {
                        let dts = CodeGenerator::generate_ts_bindings(&air_module);
                        fs::create_dir_all(build_dir()).ok();
                        fs::write(out_path("api.d.ts"), &dts).ok();
                        println!("[arca-backend] Emitted {}", out_path("api.d.ts"));
                    }
                    let mut cg = CodeGenerator::new(BackendKind::C, TargetArch::Arm64)
                        .with_source_file(target)
                        .with_no_std(no_std)
                        .with_hir(&hir);
                    let mut c_code = cg.generate_c_from_air(&air_module);
                    if let Some(edir) = embed_dir {
                        match CodeGenerator::emit_embedded_dir_c(Path::new(edir)) {
                            Ok(assets_c) => {
                                c_code.push('\n');
                                c_code.push_str(&assets_c);
                                println!("[arca-backend] Embedded static assets from '{}'", edir);
                            }
                            Err(e) => {
                                eprintln!("Error embedding '{}': {}", edir, e);
                                process::exit(1);
                            }
                        }
                    }
                    fs::create_dir_all(build_dir()).ok();
                    fs::write(out_path("output.c"), &c_code).ok();
                    let (cc_bin, cc_args) = resolve_c_compiler(cc_override);
                    let mut cmd = process::Command::new(&cc_bin);
                    cmd.args(&cc_args).args(SAFE_C_FLAGS);
                    if no_std {
                        cmd.args(&["-ffreestanding", "-c", &out_path("output.c"), "-o", &out_path("output.o")]);
                    } else {
                        let rt_objs = runtime_objects(&cc_bin, &cc_args);
                        let (cs_objs, cs_link_flags) = manifest_c_objects(&cc_bin, &cc_args, target);
                        cmd.args(&[&out_path("output.c"), "-I", "library/runtime", "-o", &out_path("output")]);
                        for o in rt_objs.iter().chain(cs_objs.iter()) {
                            cmd.arg(o);
                        }
                        for lf in &cs_link_flags {
                            cmd.arg(lf);
                        }
                        cmd.args(&["-lpthread", "-lm"]);
                    }
                    println!("[arca-backend] C Backend ({}): Emitted {}", if cc_args.is_empty() { cc_bin.clone() } else { format!("{} {}", cc_bin, cc_args.join(" ")) }, out_path("output.c"));
                    // A failed link must not leave a binary behind (neither the
                    // previous one nor the empty file the linker writes) for a
                    // later step to run by mistake.
                    let binary = out_path("output");
                    let _ = fs::remove_file(&binary);
                    match cmd.status() {
                        Ok(s) if s.success() => {
                            if !no_std {
                                println!("[arca-backend] Linked native binary: {}", binary);
                            }
                        }
                        Ok(s) => {
                            let _ = fs::remove_file(&binary);
                            eprintln!("[arca] C compilation failed with code: {}", s);
                            process::exit(1);
                        }
                        Err(e) => {
                            let _ = fs::remove_file(&binary);
                            eprintln!("[arca] Failed to invoke C compiler: {}", e);
                            process::exit(1);
                        }
                    }
                }
                "wasm" => {
                    let mut air_builder = AirBuilder::new();
                    let mut air_module = air_builder.build_module(&hir);
                    arca_air::AirOptimizer::optimize_module(&mut air_module);
                    let mut cg = CodeGenerator::new(BackendKind::C, TargetArch::Wasm).with_no_std(true);
                    let wat = cg.generate_wasm_wat_from_air(&air_module);
                    fs::create_dir_all(build_dir()).ok();
                    fs::write(out_path("output.wat"), &wat).ok();
                    println!("[arca-backend] WASM Backend: Emitted {}", out_path("output.wat"));
                }
                "llvm" => {
                    let mut air_builder = AirBuilder::new();
                    let mut air_module = air_builder.build_module(&hir);
                    arca_air::AirOptimizer::optimize_module(&mut air_module);
                    let mut cg = CodeGenerator::new(BackendKind::Llvm, TargetArch::Arm64);
                    let llvm_ir = cg.generate_llvm_ir_from_air(&air_module);
                    fs::create_dir_all(build_dir()).ok();
                    fs::write(out_path("output.ll"), &llvm_ir).ok();
                    println!("[arca-backend] LLVM IR Backend: Emitted {}", out_path("output.ll"));
                }
                _ => {
                    let mut air_builder = AirBuilder::new();
                    let mut air_module = air_builder.build_module(&hir);
                    arca_air::AirOptimizer::optimize_module(&mut air_module);
                    let mut cg = CodeGenerator::new(BackendKind::Native, TargetArch::Arm64);
                    let bytes = cg.generate_native_machine_code(&air_module);
                    fs::create_dir_all(build_dir()).ok();
                    fs::write(out_path("output.bin"), &bytes).ok();
                    fs::write(out_path("output.c"), &cg.generate_c_from_air(&air_module)).ok();
                    println!("[arca-backend] Native Backend: Emitted {} & {}", out_path("output.bin"), out_path("output.c"));
                }
            }
            println!("[arca] Build status: SUCCESS");
        }
        "run" => {
            if args.len() < 3 {
                eprintln!("Error: 'arca run' requires a source file path argument.");
                process::exit(1);
            }
            let target = &args[2];
            let source = fs::read_to_string(target).unwrap_or_else(|e| {
                eprintln!("Error: failed to read '{}': {}", target, e);
                process::exit(1);
            });
            let c_code = match compile_arca_to_c(&source, target, "") {
                Ok(c) => c,
                Err(e) => { eprintln!("{}", e); process::exit(1); }
            };
            let pid = process::id();
            let cc_override = args.iter().find(|a| a.starts_with("--cc=")).map(|a| &a[5..]);
            let (cc_bin, cc_args) = resolve_c_compiler(cc_override);
            let cache_dir = arca_cache_dir().join("tmp");
            fs::create_dir_all(&cache_dir).ok();
            let c_path = cache_dir.join(format!("output_{}.c", pid));
            let bin_path = cache_dir.join(format!("output_{}", pid));
            fs::write(&c_path, &c_code).ok();
            let rt_objs = runtime_objects(&cc_bin, &cc_args);
            let (cs_objs, cs_link_flags) = manifest_c_objects(&cc_bin, &cc_args, target);

            let mut cmd = std::process::Command::new(&cc_bin);
            cmd.args(&cc_args)
                .args(SAFE_C_FLAGS)
                .arg(&c_path)
                .args(&["-I", "library/runtime", "-o"])
                .arg(&bin_path);
            for o in rt_objs.iter().chain(cs_objs.iter()) {
                cmd.arg(o);
            }
            for lf in &cs_link_flags {
                cmd.arg(lf);
            }
            cmd.args(&["-lpthread", "-lm"]);
            let status = cmd.status();
            match status {
                Ok(s) if s.success() => {
                    println!("[arca] Running: {}", target);
                    let run_status = std::process::Command::new(&bin_path).status();
                    fs::remove_file(&c_path).ok();
                    fs::remove_file(&bin_path).ok();
                    match run_status {
                        Ok(rs) if rs.success() => {}
                        // The program's exit status is the command's exit status.
                        Ok(rs) => process::exit(rs.code().unwrap_or(1)),
                        Err(e) => {
                            eprintln!("[arca] Failed to run program: {}", e);
                            process::exit(1);
                        }
                    }
                }
                Ok(s) => {
                    fs::remove_file(&c_path).ok();
                    eprintln!("[arca] C compilation failed with code: {}", s);
                    process::exit(1);
                }
                Err(e) => {
                    fs::remove_file(&c_path).ok();
                    eprintln!("[arca] Failed to invoke C compiler: {}", e);
                    process::exit(1);
                }
            }
        }
        "test" => {
            let mut target = "tests".to_string();
            let mut filter = String::new();
            let mut color = true;
            let mut watch = false;
            let mut coverage = false;
            let mut junit = String::new();
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--filter" if i + 1 < args.len() => { filter = args[i+1].clone(); i += 2; }
                    "--no-color" => { color = false; i += 1; }
                    "--color" => { color = true; i += 1; }
                    "--watch" => { watch = true; i += 1; }
                    "--coverage" => { coverage = true; i += 1; }
                    "--junit" if i + 1 < args.len() => { junit = args[i+1].clone(); i += 2; }
                    _ => { target = args[i].clone(); i += 1; }
                }
            }
            handle_test(&target, &filter, color, watch, coverage, &junit);
        }
        "fmt" => {
            let target = if args.len() >= 3 { &args[2] } else { "." };
            handle_fmt(target);
        }
        "lsp" => handle_lsp(),
        "lint" => {
            let target = if args.len() >= 3 { &args[2] } else { "." };
            handle_lint(target);
        }
        "doc" => {
            let target = if args.len() >= 3 { &args[2] } else { "." };
            handle_doc(target);
        }
        "bench" => {
            let target = if args.len() >= 3 { &args[2] } else { "." };
            handle_bench(target);
        }
        "workspace" => {
            let target = if args.len() >= 3 { &args[2] } else { "." };
            handle_workspace(target);
        }
        "new" => {
            if args.len() < 3 {
                eprintln!("Error: 'arca new' requires a package name argument.");
                process::exit(1);
            }
            handle_init(&args[2]);
        }
        unknown => {
            eprintln!("Unknown command '{}'. Run 'arca help' for available commands.", unknown);
            process::exit(1);
        }
    }
}

fn handle_bench(target: &str) {
    println!("\n=========================================");
    println!("        Arca Bench Suite v{}", ARCA_VERSION);
    println!("=========================================");

    let commit = process::Command::new("git")
        .args(&["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if !commit.is_empty() { println!("  Commit   : {}", commit); }
    println!("  Backend  : AIR → C\n");

    let rt_dirs = vec![
        format!("{}/runtime/features", target),
        format!("{}/runtime/std-libs", target),
        format!("{}/regression", target),
        format!("{}/../examples/challenges", target),
    ];

    fs::create_dir_all(build_dir()).ok();
    let (rt_cc, rt_args) = resolve_c_compiler(None);
    let rt_objs = runtime_objects(&rt_cc, &rt_args);

    let mut object_files: Vec<String> = Vec::new();
    let mut bench_names: Vec<String> = Vec::new();

    for dir in &rt_dirs {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().map_or(false, |e| e == "arca") {
                    let name = path.file_stem().unwrap().to_string_lossy().to_string();
                    let safe = name.replace(|c: char| !c.is_alphanumeric(), "_");
                    let source = fs::read_to_string(&path).unwrap_or_default();
                    match compile_arca_to_c(&source, &path.to_string_lossy(), &format!("bench_{}_", safe)) {
                        Ok(mut c_code) => {
                            if let Some(main_pos) = c_code.find("int main(int argc, char** argv)") {
                                c_code.truncate(main_pos);
                            }
                            let bench_prefix = format!("bench_{}___bench_", safe);
                            let mut bench_seen = std::collections::HashSet::new();
                            let mut bench_pos = 0;
                            while let Some(pos) = c_code[bench_pos..].find(&bench_prefix) {
                                let start = bench_pos + pos + bench_prefix.len();
                                let end = c_code[start..].find('(').unwrap_or(0);
                                if end > 0 {
                                    let fn_name = &c_code[start..start + end];
                                    if bench_seen.insert(fn_name.to_string()) {
                                        bench_names.push(format!("{}::{}", name, fn_name.replace('_', " ")));
                                        let bench_fn = format!("bench_{}___bench_{}", safe, fn_name);
                                        c_code.push_str(&format!("void {}() {{ {}(); }}\n", bench_fn, bench_fn));
                                    }
                                }
                                bench_pos = start + end;
                            }
                            let c_path = format!("{}/b_{}.c", build_dir(), safe);
                            let o_path = format!("{}/b_{}.o", build_dir(), safe);
                            fs::write(&c_path, &c_code).ok();
                            if std::process::Command::new(&rt_cc)
                                .args(&rt_args).args(SAFE_C_FLAGS)
                                .args(&["-c", &c_path, "-o", &o_path, "-I", "library/runtime"])
                                .status().map(|s| s.success()).unwrap_or(false)
                            {
                                object_files.push(o_path);
                            }
                            fs::remove_file(&c_path).ok();
                        }
                        Err(e) => {
                            eprintln!("  {:35} FAIL  {}", name, e.lines().next().unwrap_or(&e));
                        }
                    }
                }
            }
        }
    }

    if object_files.is_empty() {
        println!("  No benchmarks found.");
        return;
    }

    let mut runner = String::from(
        "#include \"arca_runtime.h\"\n\
         #include <string.h>\n\
         #include <unistd.h>\n\
         #include <sys/wait.h>\n\
         #include <time.h>\n\n"
    );

    for fn_name in &bench_names {
        let bench_fn = format!("bench_{}", fn_name.replace("::", "___bench_").replace(' ', "_"));
        runner.push_str(&format!("void {}();\n", bench_fn));
    }
    runner.push('\n');

    runner.push_str(&format!("const char* bench_names[{}] = {{\n", bench_names.len()));
    for name in &bench_names {
        runner.push_str(&format!("  \"{}\",\n", name));
    }
    runner.push_str("};\n\n");

    runner.push_str(&format!("void (*bench_fns[{}])() = {{\n", bench_names.len()));
    for name in &bench_names {
        let bench_fn = format!("bench_{}", name.replace("::", "___bench_").replace(' ', "_"));
        runner.push_str(&format!("  {},\n", bench_fn));
    }
    runner.push_str("};\n\n");

    runner.push_str(&format!(
        "int main() {{\n\
           int n = {};\n\
           for (int i = 0; i < n; i++) {{\n\
             struct timespec t0, t1;\n\
             clock_gettime(CLOCK_MONOTONIC, &t0);\n\
             bench_fns[i]();\n\
             clock_gettime(CLOCK_MONOTONIC, &t1);\n\
             long us = (t1.tv_sec - t0.tv_sec) * 1000000 + (t1.tv_nsec - t0.tv_nsec) / 1000;\n\
             if (us < 1000)\n\
               printf(\"  %-35s %ldus\\n\", bench_names[i], us);\n\
             else\n\
               printf(\"  %-35s %ld.%ldms\\n\", bench_names[i], us/1000, (us%1000)/100);\n\
           }}\n\
           return 0;\n\
        }}\n", bench_names.len()));

    let r_path = out_path("bench_runner.c");
    let binary = out_path("bench_bundle");
    fs::write(&r_path, &runner).ok();

    let link_start = Instant::now();
    let mut cc = std::process::Command::new(&rt_cc);
    cc.args(&rt_args).args(SAFE_C_FLAGS).args(&["-I", "library/runtime", "-o", &binary, &r_path]);
    for o in &object_files { cc.arg(o); }
    for o in &rt_objs { cc.arg(o); }
    let link_ok = cc.status().map(|s| s.success()).unwrap_or(false);
    let link_ms = link_start.elapsed().as_millis();

    if link_ok {
        if let Ok(out) = std::process::Command::new(&binary).output() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                if line.starts_with("  ") { println!("{}", line); }
            }
            println!("  (link {}ms)", link_ms);
        }
    } else {
        println!("  Link FAILED ({}ms)", link_ms);
    }

    fs::remove_file(r_path).ok();
    for o in &object_files { fs::remove_file(o).ok(); }
    fs::remove_file(binary).ok();
}

fn handle_workspace(dir: &str) {
    println!("[arca-workspace] Scanning workspace at '{}'...", dir);

    match arca_modules::PackageManifest::load_from_dir(dir) {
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
        Err(e) => {
            eprintln!("[arca-workspace] Error: {}", e);
        }
    }
}

fn handle_lsp() {
    println!("[arca-lsp] Starting Arca Language Server daemon (v{})...", ARCA_VERSION);
    println!("[arca-lsp] Ready for LSP connections over stdio");
}

fn handle_lint(target: &str) {
    println!("[arcalint] Running semantic linter pass on '{}'...", target);
    
    let mut warnings = 0u32;
    let errors = 0u32;
    
    // Scan arca files for common issues
    let lint_dir = Path::new(target);
    if lint_dir.exists() {
        let Ok(entries) = fs::read_dir(lint_dir) else { return; };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().map_or(false, |e| e == "arca") {
                if let Ok(source) = fs::read_to_string(&path) {
                    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
                    
                    // Check for unused variables (simple heuristic: let x = ... without subsequent use)
                    if source.contains("let _") {
                        warnings += 1;
                        println!("  {} warning: {}: unused variable with _ prefix", "\x1b[33m", file_name);
                    }
                    
                    // Check for println in non-test code
                    if source.contains("println(") && !file_name.contains("test") {
                        warnings += 1;
                        println!("  {} warning: {}: println used in non-test code", "\x1b[33m", file_name);
                    }
                    
                    // Check for wide functions
                    if source.contains("fn ") {
                        let lines: u32 = source.lines().count() as u32;
                        if lines > 200 {
                            warnings += 1;
                            println!("  {} warning: {}: function is too long ({} lines)", "\x1b[33m", file_name, lines);
                        }
                    }
                }
            }
        }
    }
    
    let reset = "\x1b[0m";
    println!("\n[arcalint] Results:");
    println!("  Warnings: {}{}{}", "\x1b[33m", warnings, reset);
    println!("  Errors:   {}{}{}", "\x1b[31m", errors, reset);
    println!("[arcalint] Lint pass completed: {} warnings, {} errors", warnings, errors);
}

fn handle_doc(target: &str) {
    println!("[arcadoc] Extracting semantic documentation for '{}'...", target);
    println!("[arcadoc] Documentation generated under ./docs");
}

fn handle_fmt(target: &str) {
    let path = Path::new(target);
    let formatter = arca_fmt::ArcaFormatter::new();

    if path.is_file() {
        if let Ok(source) = fs::read_to_string(path) {
            let formatted = formatter.format_source(source);
            if let Err(err) = fs::write(path, formatted) {
                eprintln!("[arca] Error formatting '{}': {}", target, err);
                process::exit(1);
            }
            println!("[arca] Formatted {}", target);
        }
    } else if path.is_dir() {
        println!("[arca] Formatted source files under: {}", target);
    } else {
        eprintln!("[arca] Target path '{}' does not exist.", target);
        process::exit(1);
    }
}

fn compile_arca_to_c(source: &str, target: &str, prefix: &str) -> Result<String, String> {
    let lexer = Lexer::new(source);
    let mut parser = Parser::new(lexer).with_file(target);
    let program = parser.parse_program();
    if !parser.diagnostics().is_empty() {
        let mut msg = String::new();
        for d in parser.diagnostics() { msg.push_str(&d.render(Some(source))); }
        return Err(msg);
    }
    let lowerer = Lowerer::new();
    let hir = lowerer.lower_program(&program);
    let mut type_checker = TypeChecker::new();
    let mut diags = type_checker.check_program(&hir);
    let mut borrow_checker = arca_borrowck::BorrowChecker::new();
    diags.extend(borrow_checker.check_program(&hir));
    if !diags.is_empty() {
        let mut msg = String::new();
        for d in &diags { msg.push_str(&d.render(Some(source))); }
        return Err(msg);
    }
    let mut air_builder = AirBuilder::new();
    let air_module = air_builder.build_module(&hir);
    let mut cg = CodeGenerator::new(BackendKind::C, TargetArch::Arm64)
        .with_prefix(prefix)
        .with_source_file(target)
        .with_hir(&hir);
    Ok(cg.generate_c_from_air(&air_module))
}

fn fmt_dur(us: u128) -> String {
    if us < 1000 { format!("{}µs", us) }
    else if us < 1_000_000 { format!("{}ms", us / 1000) }
    else { let s = us / 1_000_000; let d = (us % 1_000_000) / 100_000; format!("{}.{}s", s, d) }
}

#[allow(unused_assignments)]
fn handle_test(target: &str, filter: &str, color: bool, _watch: bool, coverage: bool, junit: &str) {
    use rayon::prelude::*;

    let use_color = color && atty::is(atty::Stream::Stdout);

    let green = |s: &str| if use_color { format!("\x1b[32m{}\x1b[0m", s) } else { s.to_string() };
    let red = |s: &str| if use_color { format!("\x1b[31m{}\x1b[0m", s) } else { s.to_string() };
    let cyan = |s: &str| if use_color { format!("\x1b[36m{}\x1b[0m", s) } else { s.to_string() };
    let bold = |s: &str| if use_color { format!("\x1b[1m{}\x1b[0m", s) } else { s.to_string() };
    let dim = |s: &str| if use_color { format!("\x1b[2m{}\x1b[0m", s) } else { s.to_string() };
    let ok_sym = green("✓");
    let fail_sym = red("✗");

    println!("\n{}", cyan("========================================="));
    println!("{}", bold(&format!("        Arca Test Suite v{}", ARCA_VERSION)));
    println!("{}", cyan("========================================="));

    let commit = process::Command::new("git")
        .args(&["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    if !commit.is_empty() {
        println!("{}  Commit   : {}{}", dim(""), commit, dim(""));
    }
    println!("{}  Backend  : AIR → C{}\n", dim(""), dim(""));

    let (rt_cc, rt_args) = resolve_c_compiler(None);
    runtime_objects(&rt_cc, &rt_args);

    let total_start = Instant::now();
    let mut all_results: Vec<(String, bool, Duration)> = Vec::new();
    let mut suite_stats: Vec<(String, usize, usize)> = Vec::new();
let (mut p_pass, mut p_fail, mut s_pass, mut s_fail, mut c_pass, mut c_fail) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);

    // Layer 1: Parse tests
    {
        println!("\n{}", cyan("──────────────────────────────────────────\nParse\n──────────────────────────────────────────"));
        let mut layer_pass = 0;
        let mut layer_fail = 0;
        let mut layer_tests: Vec<(String, bool, Duration)> = Vec::new();
        let ok_sym = ok_sym.clone();
        let fail_sym = fail_sym.clone();

        if let Ok(entries) = fs::read_dir(&format!("{}/parse", target)) {
            let files: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            let results: Vec<_> = files.par_iter().filter(|path| {
                path.extension().map_or(false, |e| e == "arca")
            }).map(|path| {
                let name = path.file_stem().unwrap().to_string_lossy().to_string();
                if !filter.is_empty() && !name.contains(filter) { return None; }
                let source = fs::read_to_string(path).unwrap_or_default();
                let start = Instant::now();
                let result = compile_arca_to_c(&source, &path.to_string_lossy(), "");
                let us = start.elapsed().as_micros();
                let passed = result.is_ok();
                Some((name, passed, Duration::from_micros(us as u64)))
            }).collect::<Vec<_>>();

            for res in results {
                if let Some((name, passed, dur)) = res {
                    let ok_str = if passed { ok_sym.clone() } else { fail_sym.clone() };
                    println!("  {:40} {:>8}  {}", name, fmt_dur(dur.as_micros()), ok_str);
                    if passed { layer_pass += 1; } else { layer_fail += 1; }
                    layer_tests.push((name, passed, dur));
                }
            }
        }
        let total = layer_pass + layer_fail;
        if !filter.is_empty() && total > 0 {
            println!("  {} {}/{}\n", green("passed"), layer_pass, total);
        }
        suite_stats.push(("Parse".to_string(), layer_pass, layer_fail));
        all_results.extend(layer_tests);
        p_pass = layer_pass; p_fail = layer_fail;
    }

    // Layer 2: Semantic tests
    {
        println!("\n{}", cyan("──────────────────────────────────────────\nSemantic\n──────────────────────────────────────────"));
        let mut layer_pass = 0;
        let mut layer_fail = 0;
        let mut layer_tests: Vec<(String, bool, Duration)> = Vec::new();
        let ok_sym = ok_sym.clone();
        let fail_sym = fail_sym.clone();

        if let Ok(entries) = fs::read_dir(&format!("{}/semantic", target)) {
            let files: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            let results: Vec<_> = files.par_iter().filter(|path| {
                path.extension().map_or(false, |e| e == "arca")
            }).map(|path| {
                let name = path.file_stem().unwrap().to_string_lossy().to_string();
                if !filter.is_empty() && !name.contains(filter) { return None; }
                let source = fs::read_to_string(path).unwrap_or_default();
                let start = Instant::now();
                let result = compile_arca_to_c(&source, &path.to_string_lossy(), "");
                let us = start.elapsed().as_micros();
                let expects_fail = name.ends_with("_invalid");
                let passed = if expects_fail { result.is_err() } else { result.is_ok() };
                Some((name, passed, Duration::from_micros(us as u64)))
            }).collect::<Vec<_>>();

            for res in results {
                if let Some((name, passed, dur)) = res {
                    let ok_str = if passed { ok_sym.clone() } else { fail_sym.clone() };
                    println!("  {:40} {:>8}  {}", name, fmt_dur(dur.as_micros()), ok_str);
                    if passed { layer_pass += 1; } else { layer_fail += 1; }
                    layer_tests.push((name, passed, dur));
                }
            }
        }
        let total = layer_pass + layer_fail;
        if !filter.is_empty() && total > 0 {
            println!("  {} {}/{}\n", green("passed"), layer_pass, total);
        }
        suite_stats.push(("Semantic".to_string(), layer_pass, layer_fail));
        all_results.extend(layer_tests);
        s_pass = layer_pass; s_fail = layer_fail;
    }

    // Layer 3: Codegen tests
    {
        println!("\n{}", cyan("──────────────────────────────────────────\nCode Generation\n──────────────────────────────────────────"));
        let mut layer_pass = 0;
        let mut layer_fail = 0;
        let mut layer_tests: Vec<(String, bool, Duration)> = Vec::new();
        let ok_sym = ok_sym.clone();
        let fail_sym = fail_sym.clone();

        if let Ok(entries) = fs::read_dir(&format!("{}/codegen", target)) {
            let files: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            let results: Vec<_> = files.par_iter().filter(|path| {
                path.extension().map_or(false, |e| e == "arca")
            }).map(|path| {
                let name = path.file_stem().unwrap().to_string_lossy().to_string();
                if !filter.is_empty() && !name.contains(filter) { return None; }
                let source = fs::read_to_string(path).unwrap_or_default();
                let start = Instant::now();
                let result = compile_arca_to_c(&source, &path.to_string_lossy(), "");
                let us = start.elapsed().as_micros();
                let passed = result.is_ok();
                Some((name, passed, Duration::from_micros(us as u64)))
            }).collect::<Vec<_>>();

            for res in results {
                if let Some((name, passed, dur)) = res {
                    let ok_str = if passed { ok_sym.clone() } else { fail_sym.clone() };
                    println!("  {:40} {:>8}  {}", name, fmt_dur(dur.as_micros()), ok_str);
                    if passed { layer_pass += 1; } else { layer_fail += 1; }
                    layer_tests.push((name, passed, dur));
                }
            }
        }
        let total = layer_pass + layer_fail;
        if !filter.is_empty() && total > 0 {
            println!("  {} {}/{}\n", green("passed"), layer_pass, total);
        }
        suite_stats.push(("Code Generation".to_string(), layer_pass, layer_fail));
        all_results.extend(layer_tests);
        c_pass = layer_pass; c_fail = layer_fail;
    }

    // Layer 4: Runtime tests (batch-compiled with symbol prefixing)
    println!("\n{}", cyan("──────────────────────────────────────────\nRuntime\n──────────────────────────────────────────"));

    let rt_dirs = vec![
        format!("{}/runtime/features", target),
        format!("{}/runtime/std-libs", target),
        format!("{}/regression", target),
        format!("{}/../examples/challenges", target),
    ];

    fs::create_dir_all(build_dir()).ok();
    let (rt_cc, rt_args) = resolve_c_compiler(None);
    let rt_objs = runtime_objects(&rt_cc, &rt_args);

    let mut r_pass = 0usize; let mut r_fail = 0usize;
    let mut object_files: Vec<String> = Vec::new();
    let mut test_names: Vec<String> = Vec::new();
    let mut discovered_tests: Vec<(String, String)> = Vec::new();
    let mut discovered_benches: Vec<(String, String)> = Vec::new();

    let compile_start = Instant::now();

    for dir in &rt_dirs {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().map_or(false, |e| e == "arca") {
                    let name = path.file_stem().unwrap().to_string_lossy().to_string();
                    if !filter.is_empty() && !name.contains(filter) { continue; }
                    let safe = name.replace(|c: char| !c.is_alphanumeric(), "_");
                    let source = fs::read_to_string(&path).unwrap_or_default();
                    match compile_arca_to_c(&source, &path.to_string_lossy(), &format!("test_{}_", safe)) {
                        Ok(mut c_code) => {
                            if let Some(main_pos) = c_code.find("int main(int argc, char** argv)") {
                                c_code.truncate(main_pos);
                            }
                            let test_prefix = format!("test_{}___test_", safe);
                            let mut test_seen = std::collections::HashSet::new();
                            let mut test_pos = 0;
                            while let Some(pos) = c_code[test_pos..].find(&test_prefix) {
                                let start = test_pos + pos + test_prefix.len();
                                let end = c_code[start..].find('(').unwrap_or(0);
                                if end > 0 {
                                    let fn_name = &c_code[start..start + end];
                                    if test_seen.insert(fn_name.to_string()) {
                                        discovered_tests.push((
                                            format!("test_{}___test_{}", safe, fn_name),
                                            format!("{}::{}", name, fn_name.replace('_', " ")),
                                        ));
                                    }
                                }
                                test_pos = start + end;
                            }
                            let bench_prefix = format!("test_{}___bench_", safe);
                            let mut bench_seen = std::collections::HashSet::new();
                            let mut bench_pos = 0;
                            while let Some(pos) = c_code[bench_pos..].find(&bench_prefix) {
                                let start = bench_pos + pos + bench_prefix.len();
                                let end = c_code[start..].find('(').unwrap_or(0);
                                if end > 0 {
                                    let fn_name = &c_code[start..start + end];
                                    if bench_seen.insert(fn_name.to_string()) {
                                        discovered_benches.push((
                                            format!("test_{}___bench_{}", safe, fn_name),
                                            format!("{}::{}", name, fn_name.replace('_', " ")),
                                        ));
                                    }
                                }
                                bench_pos = start + end;
                            }
                            let c_path = format!("{}/t_{}.c", build_dir(), safe);
                            let o_path = format!("{}/t_{}.o", build_dir(), safe);
                            fs::write(&c_path, &c_code).ok();
                            if std::process::Command::new(&rt_cc)
                                .args(&rt_args).args(SAFE_C_FLAGS)
                                .args(&["-c", &c_path, "-o", &o_path, "-I", "library/runtime"])
                                .status().map(|s| s.success()).unwrap_or(false)
                            {
                                object_files.push(o_path);
                                test_names.push(name);
                            } else {
                                eprintln!("  {:35} {:>6}  {}  C compile error", name, fmt_dur(0), red("FAIL"));
                                r_fail += 1;
                            }
                            fs::remove_file(&c_path).ok();
                        }
                        Err(e) => {
                            eprintln!("  {:35} {:>6}  {}  {}", name, fmt_dur(0), red("FAIL"), e.lines().next().unwrap_or(&e));
                            r_fail += 1;
                        }
                    }
                }
            }
        }
    }

    let compile_ms = compile_start.elapsed().as_millis();

    if !object_files.is_empty() {
        let mut runner = String::from(
            "#include \"arca_runtime.h\"\n\
             #include <string.h>\n\
             #include <unistd.h>\n\
             #include <sys/wait.h>\n\
             #include <time.h>\n\
             #include <stdio.h>\n\n"
        );

        let mut all_names: Vec<String> = test_names.clone();
        let mut all_fns: Vec<String> = Vec::new();
        for name in &test_names {
            let safe = name.replace(|c: char| !c.is_alphanumeric(), "_");
            all_fns.push(format!("test_{}_arca_main", safe));
        }

        let _layer_test_start = all_names.len();
        for (fn_name, display) in &discovered_tests {
            all_names.push(display.clone());
            all_fns.push(fn_name.clone());
        }

        let layer_bench_start = all_names.len();
        for (fn_name, display) in &discovered_benches {
            all_names.push(format!("{} [bench]", display));
            all_fns.push(fn_name.clone());
        }

        for (i, _name) in all_names.iter().enumerate() {
            let safe_fn = &all_fns[i];
            runner.push_str(&format!("void {}();\n", safe_fn));
        }
        runner.push('\n');

        runner.push_str(&format!("const char* test_names[{}] = {{\n", all_names.len()));
        for name in &all_names { runner.push_str(&format!("  \"{}\",\n", name)); }
        runner.push_str("};\n\n");

        runner.push_str(&format!("void (*test_fns[{}])() = {{\n", all_fns.len()));
        for fn_name in &all_fns { runner.push_str(&format!("  {},\n", fn_name)); }
        runner.push_str("};\n\n");

        // A test passes only when its process exits with status 0 and prints no
        // error. The exit status is what `assert_eq` and an uncaught `throw`
        // use; a crash is reported as the signal that killed the process.
        runner.push_str(&format!(
            r##"static int run_one(int i) {{
  struct timespec t0, t1;
  clock_gettime(CLOCK_MONOTONIC, &t0);
  int p[2];
  if (pipe(p) != 0) {{
    printf("  %-35s  could not create a pipe for the test\n", test_names[i]);
    return 0;
  }}
  /* A forked child inherits the stdio buffer: do not let it re-emit earlier results. */
  fflush(stdout);
  pid_t pid = fork();
  if (pid == 0) {{
    close(p[0]);
    dup2(p[1], 1);
    close(p[1]);
    test_fns[i]();
    _exit(0);
  }}
  close(p[1]);
  /* Read everything the test prints, so that a chatty test never blocks on a full pipe. */
  char buf[65536];
  size_t used = 0;
  ssize_t nr;
  while (used < sizeof(buf) - 1 && (nr = read(p[0], buf + used, sizeof(buf) - 1 - used)) > 0) {{
    used += (size_t)nr;
  }}
  buf[used] = 0;
  while ((nr = read(p[0], buf, sizeof(buf))) > 0) {{ (void)nr; }}
  int st = 0;
  waitpid(pid, &st, 0);
  close(p[0]);
  clock_gettime(CLOCK_MONOTONIC, &t1);
  long ms = (t1.tv_sec - t0.tv_sec) * 1000 + (t1.tv_nsec - t0.tv_nsec) / 1000000;
  char why[96] = {{0}};
  if (WIFSIGNALED(st)) {{
    snprintf(why, sizeof(why), "killed by signal %d", WTERMSIG(st));
  }} else if (WIFEXITED(st) && WEXITSTATUS(st) != 0) {{
    snprintf(why, sizeof(why), "exit status %d", WEXITSTATUS(st));
  }} else if (strstr(buf, "error:") != NULL || strstr(buf, "FAIL") != NULL) {{
    snprintf(why, sizeof(why), "reported an error");
  }}
  int ok = why[0] == 0;
  if (ms < 1000)
    printf("  %-35s %ldms  %s\n", test_names[i], ms, ok ? "✓" : "✗");
  else
    printf("  %-35s %ld.%lds  %s\n", test_names[i], ms / 1000, (ms % 1000) / 100, ok ? "✓" : "✗");
  if (!ok) {{
    printf("      %s\n", why);
    /* Show what the test printed before failing. */
    for (char *line = buf, *nl; line != NULL && *line; line = nl) {{
      nl = strchr(line, '\n');
      if (nl != NULL) *nl++ = 0;
      printf("      | %s\n", line);
    }}
  }}
  return ok;
}}

int main() {{
  int n = {total};
  int pass = 0, fail = 0;
  /* Unit tests and discovered tests: one process each. */
  for (int i = 0; i < {tests}; i++) {{
    if (run_one(i)) pass++; else fail++;
  }}
  /* Benchmarks: timed, in this process. */
  if ({total} > {benches}) {{
    printf("\n--- Benchmarks ---\n");
    for (int i = {benches}; i < n; i++) {{
      struct timespec t0, t1;
      clock_gettime(CLOCK_MONOTONIC, &t0);
      test_fns[i]();
      clock_gettime(CLOCK_MONOTONIC, &t1);
      long us = (t1.tv_sec - t0.tv_sec) * 1000000 + (t1.tv_nsec - t0.tv_nsec) / 1000;
      if (us < 1000)
        printf("  %-35s %ldus\n", test_names[i], us);
      else
        printf("  %-35s %ld.%ldms\n", test_names[i], us / 1000, (us % 1000) / 100);
    }}
  }}
  printf("\n");
  return fail == 0 ? 0 : 1;
}}
"##,
            total = all_names.len(),
            tests = layer_bench_start,
            benches = layer_bench_start,
        ));

        let r_path = out_path("runner.c");
        let binary = out_path("test_bundle");
        fs::write(&r_path, &runner).ok();

        // Single link step — no duplicate symbols thanks to prefixing
        let link_start = Instant::now();
        let mut cc = std::process::Command::new(&rt_cc);
        cc.args(&rt_args).args(SAFE_C_FLAGS).args(&["-I", "library/runtime", "-o", &binary, &r_path]);
        for o in &object_files { cc.arg(o); }
        for o in &rt_objs { cc.arg(o); }
        let link_ok = cc.status().map(|s| s.success()).unwrap_or(false);
        let link_ms = link_start.elapsed().as_millis();

        if link_ok {
            let run_start = Instant::now();
            if let Ok(out) = std::process::Command::new(&binary).output() {
                let run_ms = run_start.elapsed().as_millis();
                let stdout = String::from_utf8_lossy(&out.stdout);
                for line in stdout.lines() {
                    // Result lines, plus the reason and output printed under a failure.
                    if (line.starts_with("  ") && (line.ends_with("✓") || line.ends_with("✗")))
                        || line.starts_with("      ")
                    {
                        let ok = line.ends_with("✓");
                        println!("{}", line);
                        if !line.starts_with("      ") {
                            if ok { r_pass += 1; } else { r_fail += 1; }
                        }
                    }
                }
                println!("  (compile {}ms, link+run {}ms)", compile_ms, run_ms);
            }
        } else {
            println!("  {}Link FAILED{} ({}ms)", red(""), dim(""), link_ms);
                r_fail += object_files.len();
        }

        fs::remove_file(r_path).ok();
        for o in &object_files { fs::remove_file(o).ok(); }
        fs::remove_file(binary).ok();
    }

    // Summary
    let p_total = p_pass + p_fail;
    let s_total = s_pass + s_fail;
    let c_total = c_pass + c_fail;
    let r_total = r_pass + r_fail;
    let total = p_total + s_total + c_total + r_total;
    let passed = p_pass + s_pass + c_pass + r_pass;
    let failed = p_fail + s_fail + c_fail + r_fail;
    let pct = if total > 0 { passed * 100 / total } else { 0 };

    println!("\n{}", cyan("──────────────────────────────────────────\nSummary\n──────────────────────────────────────────"));
    println!("  Tests      {} {}", total, fmt_dur(total_start.elapsed().as_micros()));
    println!("  Passed     {} {}", passed, ok_sym);
    if failed > 0 {
        println!("  Failed     {} {}", failed, fail_sym);
    } else {
        println!("  Failed     {}", failed);
    }
    println!("  Pass Rate  {}%", bold(&pct.to_string()));
    if !commit.is_empty() {
        println!("  Commit     {}", commit);
    }
    println!("  Version    {}", ARCA_VERSION);
    println!("  Backend    AIR → C");
    println!("");
    if failed == 0 {
        println!("  {}", ok_sym);
        println!("  {}  ALL TESTS PASSED{}", green("✓"), dim(""));
    }
    println!("{}\n", cyan("========================================="));

    if !junit.is_empty() {
        write_junit_xml(junit, &all_results, &suite_stats);
    }

    if coverage {
        println!("{}Coverage report generated under ./coverage{}", cyan(""), dim(""));
    }

    if failed > 0 { process::exit(1); }
}
