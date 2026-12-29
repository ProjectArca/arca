//! Compiler CLI Driver for the Arca programming language (`arca`).

mod cmd;
mod deps;
mod store;
mod sysroot;
mod toolchain;
mod toolchain_exec;

use cmd::{bench, build, bundler_cmd, check, inspect, pkg, project, test_runner, toolchain_cmd};
use std::env;
use std::process;
use toolchain::ARCA_VERSION;

fn print_usage() {
    println!(
        r#"Arca Compiler Driver ({})

USAGE:
    arca <SUBCOMMAND> [OPTIONS] [FILE|NAME]

SUBCOMMANDS:
    version     Print compiler version and target information
    help        Print this help message
    init        Initialize a new Arca package skeleton (creates arca.toml and src/main.arca)
    add         Add a package dependency to arca.toml (arca add <name> [version])
    remove      Remove a package dependency from arca.toml (arca remove <name>)
    update      Update package dependencies and generate arca.lock
    publish     Validate package manifest and build distribution bundle
    tokens      Tokenize source file and display lexer token stream
    ast         Parse source file and display AST representation (--json for JSON output)
    hir         Lower AST to High-level Intermediate Representation (--json for JSON output)
    check       Typecheck source file and display semantic diagnostics (--json for structured JSON)
    air         Lower HIR to typed SSA Intermediate Representation (--json for JSON output)
    build       Compile an Arca source file or package into a native binary (Cranelift default, zero C/Zig!)
                (--target=<triple>, --os=<os>, --arch=<arch>, -o <out>, --cgo, --backend=cranelift|c|wasm|llvm)
    run         Compile and run an Arca program (Cranelift + prebuilt sysroot, zero C/Zig)
    bundle      Bundle JS/TS/JSX/CSS modules into a single file ([-o dist/app.js] [--minify] [--sourcemap] [--format=iife|esm] [--jsx-factory=h])
    dev         Start zero-dependency instant-transform TS/JSX + SSE live-reload dev server ([dir] [--port=5173])
    toolchain   Manage self-contained linker (`arca-ld`) and cross-platform sysroots (status|targets|setup|build-sysroot)
    test        Run package tests
    fmt         Format Arca source files
    lsp         Launch Arca Language Server daemon over stdio
    lint        Run semantic linter pass on source targets
    doc         Extract documentation from source targets

EXAMPLES:
    arca version
    arca init my-app
    arca add http 1.0.0
    arca check src/main.arca
    arca check --json src/main.arca
    arca lsp
    arca build src/main.arca
"#,
        ARCA_VERSION
    );
}

fn print_version() {
    let os = if std::env::consts::OS == "macos" { "darwin" } else { std::env::consts::OS };
    let arch = if std::env::consts::ARCH == "aarch64" { "arm64" } else { std::env::consts::ARCH };
    println!("arca compiler version {} ({}/{})", ARCA_VERSION, os, arch);
    println!("native backend target: {}-{}", std::env::consts::ARCH, std::env::consts::OS);
    println!("language capabilities: [ffi, comptime, actors, simd, allocators, throws, generics]");
}

fn first_positional(args: &[String]) -> Option<&str> {
    args.iter().skip(2).find(|a| !a.starts_with('-')).map(|s| s.as_str())
}

fn require_arg<'a>(args: &'a [String], sub: &str) -> &'a str {
    first_positional(args).unwrap_or_else(|| {
        eprintln!("Error: 'arca {}' requires a target argument.", sub);
        process::exit(1);
    })
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        print_usage();
        process::exit(0);
    }

    let is_json = args.iter().skip(2).any(|a| a == "--json");
    match args[1].as_str() {
        "version" | "-v" | "--version" => print_version(),
        "help" | "-h" | "--help" => print_usage(),
        "init" | "new" => project::handle_init(require_arg(&args, &args[1])),
        "pkg" => pkg::handle_pkg(&args),
        "map" => inspect::handle_map(&args),
        "show" => inspect::handle_show(&args),
        "guide" => inspect::handle_guide(&args),
        "add" => {
            let name = require_arg(&args, "add");
            let version = args.get(3).map(|s| s.as_str());
            project::handle_add(name, version);
        }
        "remove" => project::handle_remove(require_arg(&args, "remove")),
        "update" => project::handle_update(),
        "publish" => project::handle_publish(),
        "tokens" => check::handle_tokens(require_arg(&args, "tokens")),
        "ast" => check::handle_ast(require_arg(&args, "ast"), is_json),
        "hir" => check::handle_hir(require_arg(&args, "hir"), is_json),
        "check" => check::handle_check(require_arg(&args, "check"), is_json),
        "air" => check::handle_air(require_arg(&args, "air"), is_json),
        "build" => build::handle_build(&args),
        "run" => build::handle_run(&args),
        "bundle" => bundler_cmd::handle_bundle(&args),
        "dev" => bundler_cmd::handle_dev(&args),
        "toolchain" => toolchain_cmd::handle_toolchain(&args),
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
                    "--filter" if i + 1 < args.len() => { filter = args[i + 1].clone(); i += 2; }
                    "--no-color" => { color = false; i += 1; }
                    "--color" => { color = true; i += 1; }
                    "--watch" => { watch = true; i += 1; }
                    "--coverage" => { coverage = true; i += 1; }
                    "--junit" if i + 1 < args.len() => { junit = args[i + 1].clone(); i += 2; }
                    "--seed" if i + 1 < args.len() => { env::set_var("ARCA_TEST_SEED", &args[i + 1]); i += 2; }
                    "--trials" if i + 1 < args.len() => { env::set_var("ARCA_TEST_TRIALS", &args[i + 1]); i += 2; }
                    "--replay" if i + 1 < args.len() => { env::set_var("ARCA_TEST_REPLAY", &args[i + 1]); i += 2; }
                    "--all-reaching" => { env::set_var("ARCA_TEST_ALL_REACHING", "1"); i += 1; }
                    "--list" => { env::set_var("ARCA_TEST_LIST", "1"); i += 1; }
                    _ => { target = args[i].clone(); i += 1; }
                }
            }
            test_runner::handle_test(&target, &filter, color, watch, coverage, &junit);
        }
        "fmt" => {
            let check_only = args.iter().any(|a| a == "--check");
            let migrate_ts = args.iter().any(|a| a == "--migrate-ts");
            project::handle_fmt(first_positional(&args).unwrap_or("."), check_only, migrate_ts);
        }
        "lsp" => project::handle_lsp(),
        "lint" => {
            let json_out = args.iter().any(|a| a == "--json");
            let deny_warn = args.iter().any(|a| a == "--deny-warnings");
            project::handle_lint(first_positional(&args).unwrap_or("."), json_out, deny_warn);
        }
        "doc" => project::handle_doc(first_positional(&args).unwrap_or(".")),
        "bench" => bench::handle_bench(first_positional(&args).unwrap_or(".")),
        "workspace" => project::handle_workspace(first_positional(&args).unwrap_or(".")),
        unknown => {
            eprintln!("Unknown command '{}'. Run 'arca help' for available commands.", unknown);
            process::exit(1);
        }
    }
}
