//! Build and run commands (`arca build`, `arca run`) with self-contained Cranelift + `arca-linker`,
//! cross-platform `--target=<triple>`, prebuilt sysroots, and Go-style CGO (`ARCA_CGO=0|1`).

use super::check::{
    check_program, compile_arca_to_c, front_end_loaded_or_exit, load_program_or_exit,
    render_check_errors,
};
use crate::deps::{collect_manifest_native_for_target, manifest_c_objects};
use crate::sysroot::{find_prebuilt_rt, sysroot_dir_for};
use crate::toolchain::{
    arca_cache_dir, build_c_cached, build_dir, opt_level_from_args, out_path, resolve_c_compiler,
    resolve_timeout_secs, run_status_with_timeout, runtime_include_dir, runtime_objects, OPT_DEBUG,
    OPT_RELEASE, SAFE_C_FLAGS,
};
use arca_air::AirBuilder;
use arca_backend::{BackendKind, CodeGenerator, TargetArch, TargetSpec};
use arca_ffi::cgo::CgoUnit;
use arca_linker::{find_linker, link_native, LinkOptions};
use std::collections::hash_map::DefaultHasher;
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process;

fn resolve_target_spec(args: &[String]) -> TargetSpec {
    if let Some(t) = args.iter().find(|a| a.starts_with("--target=")).map(|a| &a[9..]) {
        return TargetSpec::parse(t).unwrap_or_else(|e| {
            eprintln!("Error: {}", e);
            process::exit(1);
        });
    }
    let os_flag = args.iter().find(|a| a.starts_with("--os=")).map(|a| &a[5..]);
    let arch_flag = args.iter().find(|a| a.starts_with("--arch=")).map(|a| &a[7..]);
    let env_os = env::var("ARCA_OS").ok().filter(|s| !s.is_empty());
    let env_arch = env::var("ARCA_ARCH").ok().filter(|s| !s.is_empty());
    let os = os_flag.or(env_os.as_deref());
    let arch = arch_flag.or(env_arch.as_deref());
    if os.is_some() || arch.is_some() {
        let host = TargetSpec::host();
        let o = os.unwrap_or_else(|| host.cgo_os_name());
        let a = arch.unwrap_or_else(|| host.cgo_arch_name());
        return TargetSpec::from_os_arch(o, a).unwrap_or_else(|e| {
            eprintln!("Error: {}", e);
            process::exit(1);
        });
    }
    TargetSpec::host()
}

fn resolve_cgo_enabled(args: &[String]) -> bool {
    if args.iter().any(|a| a == "--no-cgo") {
        return false;
    }
    if args.iter().any(|a| a == "--cgo") {
        return true;
    }
    if let Ok(v) = env::var("ARCA_CGO") {
        return v == "1" || v.eq_ignore_ascii_case("true");
    }
    if let Ok(v) = env::var("CGO_ENABLED") {
        return v == "1" || v.eq_ignore_ascii_case("true");
    }
    false
}

fn resolve_output_path(args: &[String], target: &TargetSpec) -> PathBuf {
    for (idx, a) in args.iter().enumerate() {
        if let Some(p) = a.strip_prefix("--out=") {
            return PathBuf::from(p);
        }
        if a == "-o" {
            if let Some(next) = args.get(idx + 1) {
                return PathBuf::from(next);
            }
        }
    }
    PathBuf::from(out_path(&format!("output{}", target.exe_ext())))
}

fn compile_cgo_units(
    units: &[CgoUnit],
    target: &TargetSpec,
    cc_override: Option<&str>,
    opt: &str,
) -> Result<(Vec<PathBuf>, Vec<String>), String> {
    if units.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let (cc_bin, cc_args) = resolve_c_compiler(cc_override);
    let is_zig = cc_bin == "zig" || cc_bin.ends_with("/zig");
    let mut objs = Vec::new();
    let mut ldflags = Vec::new();
    let cache = arca_cache_dir().join("cgo");
    fs::create_dir_all(&cache).ok();

    for (idx, unit) in units.iter().enumerate() {
        let cflags = unit.cflags_for(target.cgo_os_name(), target.cgo_arch_name());
        ldflags.extend(unit.ldflags_for(target.cgo_os_name(), target.cgo_arch_name()));

        let mut hasher = DefaultHasher::new();
        target.triple.hash(&mut hasher);
        opt.hash(&mut hasher);
        unit.c_code.hash(&mut hasher);
        cflags.hash(&mut hasher);
        let key = format!("cgo_{}_{:016x}", idx, hasher.finish());
        let c_path = cache.join(format!("{}.c", key));
        let obj_path = cache.join(format!("{}.o", key));

        if !obj_path.exists() {
            fs::write(&c_path, &unit.c_code).map_err(|e| format!("cgo write failed: {}", e))?;
            let mut cmd = process::Command::new(&cc_bin);
            cmd.args(&cc_args);
            if is_zig {
                cmd.args(["-target", target.zig_target_str()]);
            } else if !target.is_host() {
                cmd.args(["--target", &target.triple]);
            }
            cmd.arg(opt).args(SAFE_C_FLAGS);
            if !target.is_windows() {
                cmd.arg("-fPIC");
            }
            if let Some(src_dir) = unit.source_file.parent() {
                if !src_dir.as_os_str().is_empty() {
                    cmd.arg("-I").arg(src_dir);
                }
            }
            for cf in &cflags {
                cmd.arg(cf);
            }
            cmd.arg("-c").arg(&c_path).arg("-o").arg(&obj_path);
            let out = cmd.output().map_err(|e| format!("cgo failed to invoke {}: {}", cc_bin, e))?;
            if !out.status.success() {
                let _ = fs::remove_file(&obj_path);
                return Err(format!(
                    "CGO compilation failed for '{}':\n{}",
                    unit.source_file.display(),
                    String::from_utf8_lossy(&out.stderr)
                ));
            }
        }
        objs.push(obj_path);
    }
    Ok((objs, ldflags))
}

fn find_source_arg(args: &[String]) -> Option<&str> {
    let mut skip_next = false;
    for a in args.iter().skip(2) {
        if skip_next {
            skip_next = false;
            continue;
        }
        if a == "-o" {
            skip_next = true;
            continue;
        }
        if !a.starts_with('-') {
            return Some(a.as_str());
        }
    }
    None
}

pub fn handle_build(args: &[String]) {
    let Some(target_file) = find_source_arg(args) else {
        eprintln!("Error: 'arca build' requires a source file path argument.");
        process::exit(1);
    };
    let target_spec = resolve_target_spec(args);
    let cgo_enabled = resolve_cgo_enabled(args);
    let emit_c = args.iter().any(|a| a == "--emit-c");
    let emit_dts = args.iter().any(|a| a == "--emit-dts");
    let no_std = args.iter().any(|a| a == "--no-std");
    let cc_override = args.iter().find(|a| a.starts_with("--cc=")).map(|a| &a[5..]);
    let embed_dir = args.iter().find(|a| a.starts_with("--embed-dir=")).map(|a| &a[12..]);
    let explicit_backend = args.iter().find(|a| a.starts_with("--backend=")).map(|a| &a[10..]);

    let backend_flag = if let Some(b) = explicit_backend {
        b
    } else if emit_c || embed_dir.is_some() || no_std {
        "c"
    } else if target_spec.is_wasm() {
        "wasm"
    } else {
        "cranelift"
    };

    let loaded = load_program_or_exit(target_file);
    if !loaded.cgo_units.is_empty() && !cgo_enabled {
        eprintln!(
            "error: '{}' uses Go-style CGO (`import \"C\"`), which is disabled under ARCA_CGO=0.\n  hint: re-run with `--cgo` or `ARCA_CGO=1`.",
            target_file
        );
        process::exit(1);
    }
    let diags = check_program(&loaded.hir);
    if !diags.is_empty() {
        eprintln!("{}", render_check_errors(target_file, &diags));
        process::exit(1);
    }
    let hir = loaded.hir;

    let opt = opt_level_from_args(args, OPT_RELEASE);
    let (cgo_objs, cgo_ldflags) = match compile_cgo_units(&loaded.cgo_units, &target_spec, cc_override, opt) {
        Ok(res) => res,
        Err(e) => {
            eprintln!("[arca] {}", e);
            process::exit(1);
        }
    };

    match backend_flag {
        "cranelift" => {
            let mut air_builder = AirBuilder::new();
            let mut air_module = air_builder.build_module(&hir);
            arca_air::AirOptimizer::optimize_module(&mut air_module);
            if emit_dts {
                let dts = CodeGenerator::generate_ts_bindings(&air_module);
                fs::create_dir_all(build_dir()).ok();
                fs::write(out_path("api.d.ts"), &dts).ok();
                println!("[arca-backend] Emitted {}", out_path("api.d.ts"));
            }

            let mut cg = CodeGenerator::new(BackendKind::Cranelift, TargetArch::Arm64)
                .with_source_file(target_file)
                .with_no_std(no_std)
                .with_hir(&hir);
            let obj_bytes = match cg.generate_cranelift_object_for_target(&air_module, &target_spec) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("[arca-backend] Cranelift error: {}", e);
                    process::exit(1);
                }
            };

            fs::create_dir_all(build_dir()).ok();
            let obj_path = PathBuf::from(out_path(&format!("output.{}.o", target_spec.triple)));
            if let Err(e) = fs::write(&obj_path, &obj_bytes) {
                eprintln!("[arca] failed to write object '{}': {}", obj_path.display(), e);
                process::exit(1);
            }

            let (dep_objs, mut archives, mut link_flags) =
                match collect_manifest_native_for_target(&target_spec, target_file, cgo_enabled, cc_override, opt) {
                    Ok(res) => res,
                    Err(e) => {
                        eprintln!("[arca] {}", e);
                        process::exit(1);
                    }
                };
            link_flags.extend(cgo_ldflags);

            let mut objects = vec![obj_path];
            objects.extend(dep_objs);
            objects.extend(cgo_objs);

            let sr_dir = sysroot_dir_for(&target_spec);
            let binary = resolve_output_path(args, &target_spec);
            let _ = fs::remove_file(&binary);

            // Self-contained zero-C-compiler path: prebuilt `libarca_rt.a` + `arca-linker`!
            if let Some(rt_ar) = find_prebuilt_rt(&target_spec) {
                archives.push(rt_ar);
                let lopts = LinkOptions {
                    target: target_spec.clone(),
                    objects,
                    archives,
                    link_flags,
                    output: binary.clone(),
                    sysroot_dir: sr_dir.exists().then_some(sr_dir),
                    dead_strip: opt != "-O0",
                };
                match link_native(&lopts) {
                    Ok(linker_lbl) => {
                        println!(
                            "[arca-backend] Cranelift ({}) + {}: Linked {}",
                            target_spec.triple,
                            linker_lbl,
                            binary.display()
                        );
                    }
                    Err(e) => {
                        eprintln!("[arca] {}", e);
                        process::exit(1);
                    }
                }
            } else if !target_spec.is_host() {
                eprintln!(
                    "[arca] Missing prebuilt sysroot for target '{}'.\n  hint: run `arca toolchain build-sysroot --target={}` first.",
                    target_spec.triple, target_spec.triple
                );
                process::exit(1);
            } else {
                // Host dev fallback before `arca toolchain build-sysroot` has been run
                let (cc_bin, cc_args) = resolve_c_compiler(cc_override);
                let rt_objs = runtime_objects(&cc_bin, &cc_args, opt);
                objects.extend(rt_objs);
                if (target_spec.is_macos() || sr_dir.exists()) && find_linker(&target_spec).is_some() {
                    let lopts = LinkOptions {
                        target: target_spec.clone(),
                        objects,
                        archives,
                        link_flags,
                        output: binary.clone(),
                        sysroot_dir: sr_dir.exists().then_some(sr_dir),
                        dead_strip: opt != "-O0",
                    };
                    match link_native(&lopts) {
                        Ok(linker_lbl) => {
                            println!(
                                "[arca-backend] Cranelift ({}) + {}: Linked {}",
                                target_spec.triple,
                                linker_lbl,
                                binary.display()
                            );
                        }
                        Err(e) => {
                            eprintln!("[arca] {}", e);
                            process::exit(1);
                        }
                    }
                } else {
                    let _ = fs::remove_file(&binary);
                    let mut lcmd = process::Command::new(&cc_bin);
                    lcmd.args(&cc_args).arg("-o").arg(&binary);
                    for o in &objects { lcmd.arg(o); }
                    for a in &archives { lcmd.arg(a); }
                    for lf in &link_flags { lcmd.arg(lf); }
                    lcmd.args(["-lpthread", "-lm"]);
                    match lcmd.status() {
                        Ok(s) if s.success() => {
                            println!("[arca-backend] Cranelift Backend: Linked native binary: {}", binary.display());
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
            }
        }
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
                .with_source_file(target_file)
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
            let mut toolchain = cc_args.to_vec();
            toolchain.push(opt.to_string());
            let cc_label = format!("{} {}", cc_bin, toolchain.join(" "));
            println!("[arca-backend] C Backend ({}): Emitted {}", cc_label, out_path("output.c"));
            if no_std {
                let mut cmd = process::Command::new(&cc_bin);
                cmd.args(&cc_args)
                    .arg(opt)
                    .args(SAFE_C_FLAGS)
                    .args(["-ffreestanding", "-c", &out_path("output.c"), "-o", &out_path("output.o")]);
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
                let (mut cs_objs, mut cs_link_flags) = manifest_c_objects(&cc_bin, &cc_args, opt, target_file);
                cs_objs.extend(cgo_objs);
                cs_link_flags.extend(cgo_ldflags);
                let rt_inc = runtime_include_dir();
                let binary = resolve_output_path(args, &target_spec);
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
                    &binary,
                ) {
                    Ok(()) => println!("[arca-backend] Linked native binary: {}", binary.display()),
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
            let abi = if target_spec.abi == arca_backend::TargetAbi::Wasi
                || args.iter().any(|a| a == "--wasi")
            {
                arca_backend::WasmAbi::Wasi
            } else {
                arca_backend::WasmAbi::Js
            };
            let title = Path::new(target_file)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("arca_app");
            let wasm_out = match arca_backend::emit_wasm_module_with_hir(&air_module, Some(&hir), abi, title) {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("[arca-backend] WASM error: {}", e);
                    process::exit(1);
                }
            };
            fs::create_dir_all(build_dir()).ok();
            let wasm_path = if args.iter().any(|a| a == "-o" || a.starts_with("--out=")) {
                resolve_output_path(args, &target_spec)
            } else {
                PathBuf::from(out_path("output.wasm"))
            };
            if let Some(parent) = wasm_path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent).ok();
                }
            }
            fs::write(&wasm_path, &wasm_out.wasm_bytes).ok();
            println!(
                "[arca-backend] WASM ({:?}, zero-dep binary): Emitted {} ({} bytes)",
                abi,
                wasm_path.display(),
                wasm_out.wasm_bytes.len()
            );
            if args.iter().any(|a| a == "--emit-js" || a == "--wasm-js") {
                let js_path = wasm_path.with_extension("js");
                fs::write(&js_path, &wasm_out.js_loader).ok();
                println!("[arca-backend] WASM JS runtime: Emitted {}", js_path.display());
            }
            if args.iter().any(|a| a == "--bundle-html") {
                let html_path = wasm_path.with_extension("html");
                fs::write(&html_path, &wasm_out.html_bundle).ok();
                println!("[arca-backend] WASM standalone HTML: Emitted {}", html_path.display());
            }
            let mut cg = CodeGenerator::new(BackendKind::C, TargetArch::Wasm).with_no_std(true);
            let wat = cg.generate_wasm_wat_from_air(&air_module);
            fs::write(out_path("output.wat"), &wat).ok();
            if args.iter().any(|a| a == "--emit-wat") {
                println!("[arca-backend] WASM WAT: Emitted {}", out_path("output.wat"));
            }
            if emit_dts {
                let dts = CodeGenerator::generate_ts_bindings(&air_module);
                fs::write(out_path("api.d.ts"), &dts).ok();
                println!("[arca-backend] Emitted {}", out_path("api.d.ts"));
            }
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

pub fn handle_run(args: &[String]) {
    let Some(target_file) = find_source_arg(args) else {
        eprintln!("Error: 'arca run' requires a source file path argument.");
        process::exit(1);
    };
    let explicit_backend = args.iter().find(|a| a.starts_with("--backend=")).map(|a| &a[10..]);
    let cgo_enabled = resolve_cgo_enabled(args);
    let cc_override = args.iter().find(|a| a.starts_with("--cc=")).map(|a| &a[5..]);
    let host = TargetSpec::host();
    let pid = process::id();
    let cache_dir = arca_cache_dir().join("tmp");
    fs::create_dir_all(&cache_dir).ok();
    let bin_path = cache_dir.join(format!("run_{}{}", pid, host.exe_ext()));

    // Fast zero-C-compiler path: Cranelift + prebuilt `libarca_rt.a` + `arca-linker`!
    if explicit_backend != Some("c") && find_prebuilt_rt(&host).is_some() && find_linker(&host).is_some() {
        let loaded = front_end_loaded_or_exit(target_file);
        if !loaded.cgo_units.is_empty() && !cgo_enabled {
            eprintln!(
                "error: '{}' uses Go-style CGO (`import \"C\"`), which is disabled under ARCA_CGO=0.\n  hint: re-run with `--cgo` or `ARCA_CGO=1`.",
                target_file
            );
            process::exit(1);
        }
        let opt = opt_level_from_args(args, OPT_DEBUG);
        let (cgo_objs, cgo_ldflags) = match compile_cgo_units(&loaded.cgo_units, &host, cc_override, opt) {
            Ok(res) => res,
            Err(e) => {
                eprintln!("[arca] {}", e);
                process::exit(1);
            }
        };
        let mut air_builder = AirBuilder::new();
        let mut air_module = air_builder.build_module(&loaded.hir);
        arca_air::AirOptimizer::optimize_module(&mut air_module);
        let mut cg = CodeGenerator::new(BackendKind::Cranelift, TargetArch::Arm64)
            .with_source_file(target_file)
            .with_hir(&loaded.hir);
        let obj_bytes = match cg.generate_cranelift_object_for_target(&air_module, &host) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("[arca-backend] Cranelift error: {}", e);
                process::exit(1);
            }
        };
        let obj_path = cache_dir.join(format!("run_{}.o", pid));
        fs::write(&obj_path, &obj_bytes).ok();

        let (dep_objs, mut archives, mut link_flags) =
            match collect_manifest_native_for_target(&host, target_file, cgo_enabled, cc_override, opt) {
                Ok(res) => res,
                Err(e) => {
                    eprintln!("[arca] {}", e);
                    process::exit(1);
                }
            };
        archives.push(find_prebuilt_rt(&host).unwrap());
        link_flags.extend(cgo_ldflags);
        let mut objects = vec![obj_path.clone()];
        objects.extend(dep_objs);
        objects.extend(cgo_objs);

        let sr_dir = sysroot_dir_for(&host);
        let lopts = LinkOptions {
            target: host,
            objects,
            archives,
            link_flags,
            output: bin_path.clone(),
            sysroot_dir: sr_dir.exists().then_some(sr_dir),
            dead_strip: false,
        };
        if let Err(e) = link_native(&lopts) {
            let _ = fs::remove_file(&obj_path);
            eprintln!("[arca] {}", e);
            process::exit(1);
        }
        let _ = fs::remove_file(&obj_path);
        println!("[arca] Running: {}", target_file);
        let timeout = resolve_timeout_secs(args, "ARCA_RUN_TIMEOUT_SECS", 0);
        let run_status = run_status_with_timeout(process::Command::new(&bin_path), timeout);
        let _ = fs::remove_file(&bin_path);
        match run_status {
            Ok(rs) if rs.success() => return,
            Ok(rs) => process::exit(rs.code().unwrap_or(1)),
            Err(e) => {
                eprintln!("[arca] {}", e);
                process::exit(124);
            }
        }
    }

    // Fallback C backend run when sysroot is not built yet or `--backend=c` was explicitly requested
    let c_code = match compile_arca_to_c(target_file, "") {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{}", e);
            process::exit(1);
        }
    };
    let (cc_bin, cc_args) = resolve_c_compiler(cc_override);
    let opt = opt_level_from_args(args, OPT_DEBUG);
    let c_path = cache_dir.join(format!("output_{}.c", pid));
    fs::write(&c_path, &c_code).ok();

    let rt_objs = runtime_objects(&cc_bin, &cc_args, opt);
    let (cs_objs, cs_link_flags) = manifest_c_objects(&cc_bin, &cc_args, opt, target_file);
    let rt_inc = runtime_include_dir();

    let mut cmd = process::Command::new(&cc_bin);
    cmd.args(&cc_args)
        .arg(opt)
        .args(SAFE_C_FLAGS)
        .arg(&c_path)
        .args(["-I", &rt_inc, "-o"])
        .arg(&bin_path);
    for o in rt_objs.iter().chain(cs_objs.iter()) {
        cmd.arg(o);
    }
    for lf in &cs_link_flags {
        cmd.arg(lf);
    }
    cmd.args(["-lpthread", "-lm"]);

    match cmd.status() {
        Ok(s) if s.success() => {
            println!("[arca] Running: {}", target_file);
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
