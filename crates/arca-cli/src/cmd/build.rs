//! Build and run commands (`arca build`, `arca run`).

use super::check::{compile_arca_to_c, front_end_or_exit};
use crate::deps::manifest_c_objects;
use crate::toolchain::{
    arca_cache_dir, build_c_cached, build_dir, opt_level_from_args, out_path, resolve_c_compiler,
    resolve_timeout_secs, run_status_with_timeout, runtime_include_dir, runtime_objects, OPT_DEBUG,
    OPT_RELEASE, SAFE_C_FLAGS,
};
use arca_air::AirBuilder;
use arca_backend::{BackendKind, CodeGenerator, TargetArch};
use std::fs;
use std::path::Path;
use std::process;

pub fn handle_build(args: &[String]) {
    if args.len() < 3 {
        eprintln!("Error: 'arca build' requires a source file path argument.");
        process::exit(1);
    }
    let target = args
        .iter()
        .skip(2)
        .find(|a| !a.starts_with('-'))
        .map(|s| s.as_str())
        .unwrap_or_else(|| args[2].as_str());
    let backend_flag = args
        .iter()
        .find(|a| a.starts_with("--backend="))
        .map(|a| &a[10..])
        .unwrap_or("c");
    let cc_override = args.iter().find(|a| a.starts_with("--cc=")).map(|a| &a[5..]);
    let no_std = args.iter().any(|a| a == "--no-std");
    let emit_c = args.iter().any(|a| a == "--emit-c");
    let emit_dts = args.iter().any(|a| a == "--emit-dts");
    let embed_dir = args.iter().find(|a| a.starts_with("--embed-dir=")).map(|a| &a[12..]);

    let hir = front_end_or_exit(target);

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

            if emit_c {
                println!("[arca-backend] C Backend: Emitted {}", out_path("output.c"));
                println!("[arca] Build status: SUCCESS");
                return;
            }

            let (cc_bin, cc_args) = resolve_c_compiler(cc_override);
            let opt = opt_level_from_args(args, OPT_RELEASE);
            let mut toolchain = cc_args.to_vec();
            toolchain.push(opt.to_string());
            let cc_label = format!("{} {}", cc_bin, toolchain.join(" "));
            println!("[arca-backend] C Backend ({}): Emitted {}", cc_label, out_path("output.c"));
            if no_std {
                let mut cmd = process::Command::new(&cc_bin);
                cmd.args(&cc_args)
                    .arg(opt)
                    .args(SAFE_C_FLAGS)
                    .args(&["-ffreestanding", "-c", &out_path("output.c"), "-o", &out_path("output.o")]);
                match cmd.status() {
                    Ok(s) if s.success() => {}
                    Ok(s) => {
                        eprintln!("[arca] C compilation failed with code: {}", s);
                        process::exit(1);
                    }
                    Err(e) => {
                        eprintln!("[arca] Failed to invoke C compiler: {}", e);
                        process::exit(1);
                    }
                }
            } else {
                let rt_objs = runtime_objects(&cc_bin, &cc_args, opt);
                let (cs_objs, cs_link_flags) = manifest_c_objects(&cc_bin, &cc_args, opt, target);
                let rt_inc = runtime_include_dir();
                let binary = out_path("output");
                match build_c_cached(
                    &cc_bin,
                    &cc_args,
                    opt,
                    Path::new(&out_path("output.c")),
                    &c_code,
                    &rt_inc,
                    &rt_objs,
                    &cs_objs,
                    &cs_link_flags,
                    Path::new(&binary),
                ) {
                    Ok(()) => println!("[arca-backend] Linked native binary: {}", binary),
                    Err(e) => {
                        eprintln!("[arca] {}", e);
                        process::exit(1);
                    }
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
        "cranelift" => {
            let mut air_builder = AirBuilder::new();
            let mut air_module = air_builder.build_module(&hir);
            arca_air::AirOptimizer::optimize_module(&mut air_module);
            let mut cg = CodeGenerator::new(BackendKind::Cranelift, TargetArch::Arm64)
                .with_source_file(target)
                .with_no_std(no_std)
                .with_hir(&hir);
            let obj_bytes = match cg.generate_cranelift_object(&air_module) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("[arca-backend] Cranelift error: {}", e);
                    process::exit(1);
                }
            };
            fs::create_dir_all(build_dir()).ok();
            let obj_path = out_path("output.cranelift.o");
            fs::write(&obj_path, &obj_bytes).ok();
            let (cc_bin, cc_args) = resolve_c_compiler(cc_override);
            let opt = opt_level_from_args(args, OPT_RELEASE);
            let rt_objs = runtime_objects(&cc_bin, &cc_args, opt);
            let (cs_objs, cs_link_flags) = manifest_c_objects(&cc_bin, &cc_args, opt, target);
            let binary = out_path("output");
            let _ = fs::remove_file(&binary);
            let mut lcmd = if cfg!(target_os = "macos") && cc_override.is_none() {
                let mut c = process::Command::new("cc");
                c.arg("-Wl,-w");
                c
            } else {
                let mut c = process::Command::new(&cc_bin);
                c.args(&cc_args);
                c
            };
            lcmd.arg(&obj_path).arg("-o").arg(&binary);
            for o in rt_objs.iter().chain(cs_objs.iter()) {
                lcmd.arg(o);
            }
            for lf in &cs_link_flags {
                lcmd.arg(lf);
            }
            lcmd.args(&["-lpthread", "-lm"]);
            match lcmd.status() {
                Ok(s) if s.success() => {
                    println!("[arca-backend] Cranelift Backend: Linked native binary: {}", binary);
                }
                Ok(s) => {
                    eprintln!("[arca] Cranelift link failed with code: {}", s);
                    process::exit(1);
                }
                Err(e) => {
                    eprintln!("[arca] Failed to invoke linker: {}", e);
                    process::exit(1);
                }
            }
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

pub fn handle_run(args: &[String]) {
    if args.len() < 3 {
        eprintln!("Error: 'arca run' requires a source file path argument.");
        process::exit(1);
    }
    let target = &args[2];
    let c_code = match compile_arca_to_c(target, "") {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{}", e);
            process::exit(1);
        }
    };
    let pid = process::id();
    let cc_override = args.iter().find(|a| a.starts_with("--cc=")).map(|a| &a[5..]);
    let (cc_bin, cc_args) = resolve_c_compiler(cc_override);
    let opt = opt_level_from_args(args, OPT_DEBUG);
    let cache_dir = arca_cache_dir().join("tmp");
    fs::create_dir_all(&cache_dir).ok();
    let c_path = cache_dir.join(format!("output_{}.c", pid));
    let bin_path = cache_dir.join(format!("output_{}", pid));
    fs::write(&c_path, &c_code).ok();

    let rt_objs = runtime_objects(&cc_bin, &cc_args, opt);
    let (cs_objs, cs_link_flags) = manifest_c_objects(&cc_bin, &cc_args, opt, target);
    let rt_inc = runtime_include_dir();

    let mut cmd = process::Command::new(&cc_bin);
    cmd.args(&cc_args)
        .arg(opt)
        .args(SAFE_C_FLAGS)
        .arg(&c_path)
        .args(&["-I", &rt_inc, "-o"])
        .arg(&bin_path);
    for o in rt_objs.iter().chain(cs_objs.iter()) {
        cmd.arg(o);
    }
    for lf in &cs_link_flags {
        cmd.arg(lf);
    }
    cmd.args(&["-lpthread", "-lm"]);

    match cmd.status() {
        Ok(s) if s.success() => {
            println!("[arca] Running: {}", target);
            let timeout = resolve_timeout_secs(args, "ARCA_RUN_TIMEOUT_SECS", 0);
            let run_status = run_status_with_timeout(process::Command::new(&bin_path), timeout);
            fs::remove_file(&c_path).ok();
            fs::remove_file(&bin_path).ok();
            match run_status {
                Ok(rs) if rs.success() => {}
                Ok(rs) => process::exit(rs.code().unwrap_or(1)),
                Err(e) => {
                    eprintln!("[arca] {}", e);
                    process::exit(124);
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
