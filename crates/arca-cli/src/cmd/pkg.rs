//! `arca pkg` subcommand: Blood-style package management and capability auditing.

use arca_modules::PackageManifest;
use arca_pkg::PackageManager;
use std::process;

pub fn handle_pkg(args: &[String]) {
    if args.len() < 3 {
        print_pkg_usage();
        process::exit(0);
    }

    let is_json = args.iter().skip(3).any(|a| a == "--json");
    let sub = args[2].as_str();

    match sub {
        "help" | "-h" | "--help" => print_pkg_usage(),
        "add" => {
            let name = args.get(3).map(|s| s.as_str()).unwrap_or_else(|| {
                eprintln!("Error: 'arca pkg add' requires a package name.");
                process::exit(1);
            });
            let version = args.get(4).filter(|s| !s.starts_with('-')).map(|s| s.as_str());
            if let Err(e) = PackageManager::add_dependency(".", name, version) {
                eprintln!("Error: {}", e);
                process::exit(1);
            }
            println!("Added package '{}'. Run 'arca pkg audit' to verify capabilities.", name);
        }
        "remove" => {
            let name = args.get(3).map(|s| s.as_str()).unwrap_or_else(|| {
                eprintln!("Error: 'arca pkg remove' requires a package name.");
                process::exit(1);
            });
            if let Err(e) = PackageManager::remove_dependency(".", name) {
                eprintln!("Error: {}", e);
                process::exit(1);
            }
            println!("Removed package '{}'.", name);
        }
        "update" | "lock" => {
            if let Err(e) = PackageManager::update_dependencies(".") {
                eprintln!("Error: {}", e);
                process::exit(1);
            }
            println!("Updated Arca.lock.");
        }
        "why" => {
            let target = args.get(3).map(|s| s.as_str()).unwrap_or_else(|| {
                eprintln!("Error: 'arca pkg why' requires a package name.");
                process::exit(1);
            });
            match PackageManager::why_dependency(".", target) {
                Ok(chains) => {
                    if is_json {
                        println!("{}", serde_json::to_string_pretty(&chains).unwrap_or_default());
                    } else if chains.is_empty() {
                        println!("Package '{}' is not in the dependency graph.", target);
                    } else {
                        for chain in chains {
                            println!("{}", chain.join(" -> "));
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    process::exit(1);
                }
            }
        }
        "info" => {
            let dir = args.get(3).filter(|s| !s.starts_with('-')).map(|s| s.as_str()).unwrap_or(".");
            match PackageManifest::load_from_dir(dir) {
                Ok(m) => {
                    if is_json {
                        println!("{}", serde_json::to_string_pretty(&m).unwrap_or_default());
                    } else {
                        println!("{} v{}", m.package.name, m.package.version);
                        let caps = match &m.package.caps {
                            Some(c) if c.is_empty() => "[] (pure / sans-I/O)".to_string(),
                            Some(c) => format!("[{}]", c.join(", ")),
                            None => "<unrestricted>".to_string(),
                        };
                        println!("  caps: {}", caps);
                        println!("  deps: {}", m.dependencies.len());
                        println!("  grants: {}", m.grants.len());
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    process::exit(1);
                }
            }
        }
        "audit" => {
            let dir = args.get(3).filter(|s| !s.starts_with('-')).map(|s| s.as_str()).unwrap_or(".");
            match PackageManager::audit_capabilities(dir) {
                Ok(()) => {
                    if is_json {
                        println!("{{\"status\":\"ok\",\"violations\":[]}}");
                    } else {
                        println!("Capability audit passed: all direct and transitive capabilities are authorized.");
                    }
                }
                Err(violations) => {
                    if is_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&violations).unwrap_or_default()
                        );
                    } else {
                        for v in &violations {
                            eprintln!("error[{}]: {}", v.code, v.message);
                            eprintln!("  help: add to arca.toml:\n{}\n", v.suggestion);
                        }
                    }
                    process::exit(1);
                }
            }
        }
        other => {
            eprintln!("Unknown 'arca pkg' subcommand '{}'. Run 'arca pkg help'.", other);
            process::exit(1);
        }
    }
}

fn print_pkg_usage() {
    println!(
        r#"Arca Package & Capability Manager

USAGE:
    arca pkg <SUBCOMMAND> [OPTIONS]

SUBCOMMANDS:
    add <NAME> [VER]    Add a dependency to arca.toml and update lockfile
    remove <NAME>       Remove a dependency from arca.toml
    update | lock       Refresh lockfile from arca.toml
    why <NAME>          Show dependency chains leading to <NAME> (--json)
    info [DIR]          Show package metadata, caps, deps, and grants (--json)
    audit [DIR]         Verify all direct and transitive host capabilities (--json)
"#
    );
}
