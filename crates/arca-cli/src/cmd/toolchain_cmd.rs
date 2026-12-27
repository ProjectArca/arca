//! `arca toolchain` subcommand — manage bundled `arca-ld` linker and prebuilt cross-platform sysroots.

use crate::sysroot::{
    arca_home_dir, build_sysroot_for_target, ensure_arca_ld_installed, find_prebuilt_pkg,
    find_prebuilt_rt, FIRST_PARTY_NATIVE_PKGS,
};
use arca_backend::TargetSpec;
use arca_linker::find_linker;
use std::fs;
use std::process;

const DEFAULT_CROSS_TARGETS: &[&str] = &[
    "aarch64-apple-darwin",
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "x86_64-pc-windows-gnu",
];

pub fn handle_toolchain(args: &[String]) {
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("status");
    match sub {
        "status" => print_status(),
        "targets" => {
            println!("Supported cross-compilation targets:");
            for t in [
                "aarch64-apple-darwin       (macos-arm64)",
                "x86_64-apple-darwin        (macos-x64)",
                "x86_64-unknown-linux-musl  (linux-x64, static ELF64)",
                "x86_64-unknown-linux-gnu   (linux-x64-gnu)",
                "aarch64-unknown-linux-musl (linux-arm64, static ELF64)",
                "aarch64-unknown-linux-gnu  (linux-arm64-gnu)",
                "x86_64-pc-windows-gnu      (windows-x64, PE32+ .exe)",
                "x86_64-pc-windows-msvc     (windows-x64-msvc)",
                "wasm32-unknown-unknown     (wasm)",
            ] {
                println!("  {}", t);
            }
        }
        "setup" | "build-sysroot" => {
            let cc_override = args.iter().find(|a| a.starts_with("--cc=")).map(|a| &a[5..]);
            let all = args.iter().any(|a| a == "--all");
            let explicit_target = args.iter().find(|a| a.starts_with("--target=")).map(|a| &a[9..]);

            match ensure_arca_ld_installed() {
                Ok(p) => println!("[arca-toolchain] arca-ld ready: {}", p.display()),
                Err(e) => eprintln!("[arca-toolchain] warning: {}", e),
            }

            let targets: Vec<TargetSpec> = if all {
                DEFAULT_CROSS_TARGETS
                    .iter()
                    .filter_map(|t| TargetSpec::parse(t).ok())
                    .collect()
            } else if let Some(t) = explicit_target {
                match TargetSpec::parse(t) {
                    Ok(spec) => vec![spec],
                    Err(e) => {
                        eprintln!("Error: {}", e);
                        process::exit(1);
                    }
                }
            } else {
                vec![TargetSpec::host()]
            };

            for t in &targets {
                println!("[arca-toolchain] Building self-contained sysroot for {}...", t.triple);
                match build_sysroot_for_target(t, cc_override) {
                    Ok(dir) => println!("[arca-toolchain] Sysroot ready: {}", dir.display()),
                    Err(e) => {
                        eprintln!("[arca-toolchain] Failed to build sysroot for {}: {}", t.triple, e);
                        process::exit(1);
                    }
                }
            }
        }
        other => {
            eprintln!("Unknown toolchain subcommand '{}'. Use: status | targets | setup | build-sysroot [--target=<triple>|--all]", other);
            process::exit(1);
        }
    }
}

fn print_status() {
    let host = TargetSpec::host();
    println!("Arca Self-Contained Toolchain Status");
    println!("  ARCA_HOME: {}", arca_home_dir().display());
    println!("  Host:      {}", host.triple);
    match find_linker(&host) {
        Some(l) => println!("  Linker:    {} ({})", l.path.display(), if l.is_lld { "lld" } else { "system ld" }),
        None => println!("  Linker:    not installed (run `arca toolchain setup`)"),
    }
    let sr_root = arca_home_dir().join("sysroot");
    println!("  Sysroots:");
    let mut found_any = false;
    if let Ok(rd) = fs::read_dir(&sr_root) {
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Ok(spec) = TargetSpec::parse(&name) {
                let has_rt = find_prebuilt_rt(&spec).is_some();
                let pkgs: Vec<&str> = FIRST_PARTY_NATIVE_PKGS
                    .iter()
                    .copied()
                    .filter(|p| find_prebuilt_pkg(&spec, p).is_some())
                    .collect();
                println!(
                    "    - {:<28} rt={}  pkgs=[{}]",
                    spec.triple,
                    if has_rt { "ok" } else { "missing" },
                    pkgs.join(", ")
                );
                found_any = true;
            }
        }
    }
    if !found_any {
        println!("    (none installed yet — run `arca toolchain build-sysroot`)");
    }
}
