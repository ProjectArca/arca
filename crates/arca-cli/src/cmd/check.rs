//! Front-end inspection and verification commands (`tokens`, `ast`, `hir`, `check`, `air`).

use crate::deps;
use crate::store::VerdictStore;
use arca_air::{AirBuilder, AirVerifier};
use arca_backend::{BackendKind, CodeGenerator, TargetArch};
use arca_diagnostics::Diagnostic;
use arca_hir::Lowerer;
use arca_lexer::Lexer;
use arca_parser::Parser;
use arca_typechecker::TypeChecker;
use std::fs;
use std::path::Path;
use std::process;

pub fn handle_tokens(filepath: &str) {
    let source = read_or_exit(filepath, false);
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

pub fn handle_ast(filepath: &str, is_json: bool) {
    let source = read_or_exit(filepath, false);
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
        let hir = Lowerer::new().lower_program(&program);
        println!("{}", serde_json::to_string_pretty(&hir).unwrap());
    } else {
        println!("AST Tree for '{}':\n{:#?}", filepath, program);
    }
}

pub fn handle_hir(filepath: &str, is_json: bool) {
    deps::ensure_deps_fetched(filepath);
    let hir = match arca_modules::ModuleLoader::new().load(Path::new(filepath)) {
        Ok(loaded) => loaded.hir,
        Err(errors) => {
            eprint!("{}", render_load_errors(&errors));
            process::exit(1);
        }
    };
    if is_json {
        println!("{}", serde_json::to_string_pretty(&hir).unwrap());
    } else {
        println!("HIR for '{}':\n{:#?}", filepath, hir);
    }
}

pub fn handle_check(filepath: &str, is_json: bool) {
    let source = read_or_exit(filepath, is_json);
    let mut store = VerdictStore::load();
    if store.is_cached_ok(filepath, &source) {
        if is_json {
            println!("[]");
        } else {
            println!("[arca] Type & Borrow checking '{}': SUCCESS (0 errors, cached)", filepath);
        }
        return;
    }
    deps::ensure_deps_fetched(filepath);

    let hir = match arca_modules::ModuleLoader::new().load(Path::new(filepath)) {
        Ok(loaded) => loaded.hir,
        Err(errors) => {
            if is_json {
                let diags: Vec<Diagnostic> = errors.into_iter().map(|e| e.diagnostic).collect();
                println!("{}", arca_diagnostics::render_json_array(&diags, filepath));
            } else {
                eprint!("{}", render_load_errors(&errors));
            }
            process::exit(1);
        }
    };

    let mut diags = check_program(&hir);
    let mut cap_reg = arca_capabilities::CapabilityRegistry::new();
    diags.extend(cap_reg.validate_program_capabilities(&hir, &arca_typechecker::TypeEnv::new()));

    if diags.is_empty() {
        store.record_ok(filepath, &source);
        store.save();
    } else {
        store.invalidate(filepath);
        store.save();
    }

    if is_json {
        println!("{}", arca_diagnostics::render_json_array(&diags, filepath));
        if !diags.is_empty() {
            process::exit(1);
        }
        return;
    }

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

pub fn handle_air(filepath: &str, is_json: bool) {
    let source = read_or_exit(filepath, false);
    deps::ensure_deps_fetched(filepath);
    let hir = match arca_modules::ModuleLoader::new().load(Path::new(filepath)) {
        Ok(loaded) => loaded.hir,
        Err(errors) => {
            eprint!("{}", render_load_errors(&errors));
            process::exit(1);
        }
    };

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

fn read_or_exit(filepath: &str, is_json: bool) -> String {
    match fs::read_to_string(filepath) {
        Ok(s) => s,
        Err(err) => {
            let diag = Diagnostic::error(format!("Failed to read file '{}': {}", filepath, err))
                .with_code("E0001")
                .with_hint("Check that the file path exists and is readable");
            if is_json {
                println!("{}", arca_diagnostics::render_json_array(&[diag], filepath));
            } else {
                eprintln!("{}", diag.render(None));
            }
            process::exit(1);
        }
    }
}

pub fn render_load_errors(errors: &[arca_modules::LoadError]) -> String {
    let mut text = String::new();
    for error in errors {
        let source = fs::read_to_string(&error.file).ok();
        text.push_str(&error.diagnostic.render(source.as_deref()));
        text.push('\n');
    }
    text
}

pub fn check_program(hir: &arca_hir::HirProgram) -> Vec<Diagnostic> {
    let mut diags = TypeChecker::new().check_program(hir);
    diags.extend(arca_borrowck::BorrowChecker::new().check_program(hir));
    diags
}

pub fn render_check_errors(entry: &str, diags: &[Diagnostic]) -> String {
    let source = fs::read_to_string(entry).ok();
    diags.iter().map(|d| d.render(source.as_deref())).collect::<Vec<_>>().join("\n")
}

pub fn load_program_or_exit(entry: &str) -> arca_modules::LoadedProgram {
    deps::ensure_deps_fetched(entry);
    match arca_modules::ModuleLoader::new().load(Path::new(entry)) {
        Ok(loaded) => loaded,
        Err(errors) => {
            eprint!("{}", render_load_errors(&errors));
            process::exit(1);
        }
    }
}

pub fn front_end_loaded_or_exit(entry: &str) -> arca_modules::LoadedProgram {
    let loaded = load_program_or_exit(entry);
    let diags = check_program(&loaded.hir);
    if !diags.is_empty() {
        eprintln!("{}", render_check_errors(entry, &diags));
        process::exit(1);
    }
    loaded
}

#[allow(dead_code)]
pub fn front_end_or_exit(entry: &str) -> arca_hir::HirProgram {
    front_end_loaded_or_exit(entry).hir
}

pub fn compile_arca_to_c(target: &str, prefix: &str) -> Result<String, String> {
    deps::ensure_deps_fetched(target);
    let hir = match arca_modules::ModuleLoader::new().load(Path::new(target)) {
        Ok(loaded) => loaded.hir,
        Err(errors) => return Err(render_load_errors(&errors)),
    };
    let diags = check_program(&hir);
    if !diags.is_empty() {
        return Err(render_check_errors(target, &diags));
    }
    let mut air_builder = AirBuilder::new();
    let air_module = air_builder.build_module(&hir);
    let mut cg = CodeGenerator::new(BackendKind::C, TargetArch::Arm64)
        .with_prefix(prefix)
        .with_source_file(target)
        .with_hir(&hir);
    Ok(cg.generate_c_from_air(&air_module))
}
