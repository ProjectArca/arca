//! Hybrid Self-Contained Linker Driver (`arca-ld` / `lld` / Mach-O / ELF / PE + Pure-Rust Signer).

use crate::macho_sign;
use arca_backend::{TargetCpu, TargetOs, TargetSpec};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct LinkOptions {
    pub target: TargetSpec,
    pub objects: Vec<PathBuf>,
    pub archives: Vec<PathBuf>,
    pub link_flags: Vec<String>,
    pub output: PathBuf,
    pub sysroot_dir: Option<PathBuf>,
    pub dead_strip: bool,
}

#[derive(Debug, Clone)]
pub struct ResolvedLinker {
    pub path: PathBuf,
    pub is_lld: bool,
}

/// Locate a self-contained linker binary (`$ARCA_LD` -> sibling `arca-ld` -> `~/.arca/bin/arca-ld`
/// -> `lld` / `rust-lld` -> host `/usr/bin/ld`).
pub fn find_linker(target: &TargetSpec) -> Option<ResolvedLinker> {
    if let Ok(p) = env::var("ARCA_LD") {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            let is_lld = pb.to_string_lossy().contains("lld") || pb.file_name().and_then(|n| n.to_str()) == Some("arca-ld");
            return Some(ResolvedLinker { path: pb, is_lld });
        }
    }
    if let Ok(exe) = env::current_exe().and_then(fs::canonicalize) {
        if let Some(dir) = exe.parent() {
            for name in ["arca-ld", "arca-ld.exe", "lld", "rust-lld"] {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(ResolvedLinker { path: cand, is_lld: true });
                }
            }
        }
    }
    if let Ok(home) = env::var("HOME") {
        let h = PathBuf::from(&home);
        for rel in [
            ".arca/bin/arca-ld",
            ".arca/bin/lld",
        ] {
            let cand = h.join(rel);
            if cand.is_file() {
                return Some(ResolvedLinker { path: cand, is_lld: true });
            }
        }
        // Check rustup's bundled self-contained `rust-lld`
        let rustup_tc = h.join(".rustup/toolchains");
        if let Ok(rd) = fs::read_dir(&rustup_tc) {
            for entry in rd.flatten() {
                let lib_dir = entry.path().join("lib/rustlib");
                if let Ok(targets) = fs::read_dir(&lib_dir) {
                    for t in targets.flatten() {
                        let lld = t.path().join("bin/rust-lld");
                        if lld.is_file() {
                            return Some(ResolvedLinker { path: lld, is_lld: true });
                        }
                    }
                }
            }
        }
        // Check user Homebrew Cellar `lld`
        for cellar in [h.join("homebrew/Cellar"), PathBuf::from("/opt/homebrew/Cellar"), PathBuf::from("/usr/local/Cellar")] {
            if let Ok(rd) = fs::read_dir(&cellar) {
                for entry in rd.flatten() {
                    let nm = entry.file_name();
                    if nm.to_string_lossy().starts_with("lld") {
                        if let Ok(vers) = fs::read_dir(entry.path()) {
                            for v in vers.flatten() {
                                let bin = v.path().join("bin/lld");
                                if bin.is_file() {
                                    return Some(ResolvedLinker { path: bin, is_lld: true });
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    // Host native `/usr/bin/ld` works directly for host Darwin targets
    if target.is_macos() && cfg!(target_os = "macos") {
        let sys_ld = PathBuf::from("/usr/bin/ld");
        if sys_ld.is_file() {
            return Some(ResolvedLinker { path: sys_ld, is_lld: false });
        }
    }
    None
}

fn find_macos_sdk_root(sysroot_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(sr) = sysroot_dir {
        let stubs = sr.join("sdk");
        if stubs.is_dir() {
            return Some(stubs);
        }
    }
    if let Ok(sdk) = env::var("SDKROOT") {
        let p = PathBuf::from(sdk);
        if p.is_dir() {
            return Some(p);
        }
    }
    for cand in [
        "/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk",
        "/Applications/Xcode.app/Contents/Developer/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk",
    ] {
        let p = PathBuf::from(cand);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

/// Link objects + prebuilt static archives into a runnable native executable (zero C/Zig compiler!).
pub fn link_native(opts: &LinkOptions) -> Result<String, String> {
    let linker = find_linker(&opts.target).ok_or_else(|| {
        format!(
            "No self-contained linker (`arca-ld` / `lld`) found for target '{}'. Run `arca toolchain setup` to install `arca-ld`.",
            opts.target.triple
        )
    })?;

    if let Some(parent) = opts.output.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let _ = fs::remove_file(&opts.output);

    match opts.target.os {
        TargetOs::Macos => link_darwin(&linker, opts),
        TargetOs::Linux => link_linux(&linker, opts),
        TargetOs::Windows => link_windows(&linker, opts),
        TargetOs::Wasm => link_wasm(&linker, opts),
    }
}

fn link_darwin(linker: &ResolvedLinker, opts: &LinkOptions) -> Result<String, String> {
    let mut cmd = Command::new(&linker.path);
    if linker.is_lld {
        cmd.args(["-flavor", "darwin"]);
    }
    let arch = match opts.target.arch {
        TargetCpu::Aarch64 => "arm64",
        _ => "x86_64",
    };
    cmd.args(["-arch", arch]);
    cmd.args(["-platform_version", "macos", "13.0.0", "13.0.0"]);
    if let Some(sdk) = find_macos_sdk_root(opts.sysroot_dir.as_deref()) {
        cmd.arg("-syslibroot").arg(&sdk);
        let fw_dir = sdk.join("System/Library/Frameworks");
        if fw_dir.is_dir() {
            cmd.arg("-F").arg(&fw_dir);
        }
    }
    if opts.dead_strip {
        cmd.arg("-dead_strip");
    }
    cmd.arg("-o").arg(&opts.output);

    for obj in &opts.objects {
        cmd.arg(obj);
    }
    for ar in &opts.archives {
        cmd.arg(ar);
    }
    // Pass framework / library flags from manifests or CGO
    let mut skip_next = false;
    for (idx, fl) in opts.link_flags.iter().enumerate() {
        if skip_next {
            skip_next = false;
            continue;
        }
        if fl == "-framework" {
            if let Some(next) = opts.link_flags.get(idx + 1) {
                cmd.arg("-framework").arg(next);
                skip_next = true;
            }
        } else if fl.starts_with("-l") || fl.starts_with("-L") || fl.starts_with("-F") {
            cmd.arg(fl);
        }
    }
    cmd.arg("-lSystem");

    let out = cmd.output().map_err(|e| format!("failed to run linker '{}': {}", linker.path.display(), e))?;
    if !out.status.success() {
        return Err(format!(
            "Darwin link failed ({}):\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }

    // Pure-Rust Mach-O Ad-Hoc Code Sign (zero external `codesign` tool!)
    macho_sign::sign_macho_adhoc(&opts.output)?;
    Ok(format!("arca-ld ({}, signed)", if linker.is_lld { "ld64.lld" } else { "ld" }))
}

fn link_linux(linker: &ResolvedLinker, opts: &LinkOptions) -> Result<String, String> {
    if !linker.is_lld {
        return Err("Cross-linking Linux ELF targets requires `arca-ld` (`lld`).".into());
    }
    let mut cmd = Command::new(&linker.path);
    cmd.args(["-flavor", "gnu"]);
    match opts.target.arch {
        TargetCpu::Aarch64 => cmd.args(["-m", "aarch64linux"]),
        TargetCpu::Riscv64 => cmd.args(["-m", "elf64lriscv"]),
        _ => cmd.args(["-m", "elf_x86_64"]),
    };
    if opts.target.is_musl() {
        cmd.arg("-static");
    }
    let has_crt = opts
        .sysroot_dir
        .as_ref()
        .map(|sr| sr.join("crt/crt1.o").is_file())
        .unwrap_or(false);
    if opts.dead_strip && has_crt {
        cmd.arg("--gc-sections");
    }
    cmd.arg("-o").arg(&opts.output);

    // Add sysroot CRT startup objects (crt1.o, crti.o) if present
    let mut crtn_path: Option<PathBuf> = None;
    if let Some(sr) = &opts.sysroot_dir {
        let crt_dir = sr.join("crt");
        for crt in ["crt1.o", "crti.o"] {
            let p = crt_dir.join(crt);
            if p.is_file() {
                cmd.arg(&p);
            }
        }
        let crtn = crt_dir.join("crtn.o");
        if crtn.is_file() {
            crtn_path = Some(crtn);
        }
        let lib_dir = sr.join("lib");
        if lib_dir.is_dir() {
            cmd.arg("-L").arg(&lib_dir);
        }
    }

    for obj in &opts.objects {
        cmd.arg(obj);
    }
    cmd.arg("--start-group");
    for ar in &opts.archives {
        cmd.arg(ar);
    }
    if let Some(sr) = &opts.sysroot_dir {
        let lib_dir = sr.join("lib");
        if let Ok(rd) = fs::read_dir(&lib_dir) {
            let mut syslibs: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let nm = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    nm.ends_with(".a") && !nm.starts_with("libarca_")
                })
                .collect();
            syslibs.sort();
            for p in syslibs {
                cmd.arg(&p);
            }
        }
    }
    for fl in &opts.link_flags {
        if fl.starts_with("-l") || fl.starts_with("-L") {
            if opts.target.is_musl() && (fl == "-lm" || fl == "-lpthread" || fl == "-ldl" || fl == "-lrt") {
                continue;
            }
            cmd.arg(fl);
        }
    }
    cmd.arg("--end-group");
    if let Some(crtn) = crtn_path {
        cmd.arg(crtn);
    }

    let out = cmd.output().map_err(|e| format!("failed to run linker '{}': {}", linker.path.display(), e))?;
    if !out.status.success() {
        return Err(format!(
            "Linux ELF link failed ({}):\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok("arca-ld (ld.lld ELF)".into())
}

fn link_windows(linker: &ResolvedLinker, opts: &LinkOptions) -> Result<String, String> {
    if !linker.is_lld {
        return Err("Cross-linking Windows PE targets requires `arca-ld` (`lld`).".into());
    }
    let mut cmd = Command::new(&linker.path);
    cmd.args(["-flavor", "link"]);
    let mach = match opts.target.arch {
        TargetCpu::Aarch64 => "/machine:arm64",
        _ => "/machine:x64",
    };
    cmd.arg(mach);
    cmd.arg("/subsystem:console");
    cmd.arg("/entry:mainCRTStartup");
    cmd.arg(format!("/out:{}", opts.output.display()));

    if let Some(sr) = &opts.sysroot_dir {
        let lib_dir = sr.join("lib");
        if lib_dir.is_dir() {
            cmd.arg(format!("/libpath:{}", lib_dir.display()));
        }
        let crt_dir = sr.join("crt");
        if crt_dir.is_dir() {
            for crt in ["crt2.o", "crtbegin.o"] {
                let p = crt_dir.join(crt);
                if p.is_file() {
                    cmd.arg(&p);
                }
            }
        }
    }
    for obj in &opts.objects {
        cmd.arg(obj);
    }
    for ar in &opts.archives {
        cmd.arg(ar);
    }
    if let Some(sr) = &opts.sysroot_dir {
        let lib_dir = sr.join("lib");
        if let Ok(rd) = fs::read_dir(&lib_dir) {
            let mut libs: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().map_or(false, |ext| ext == "lib" || ext == "a"))
                .collect();
            libs.sort();
            for lib in libs {
                cmd.arg(lib);
            }
        }
    }
    for fl in &opts.link_flags {
        if let Some(lib) = fl.strip_prefix("-l") {
            cmd.arg(format!("{}.lib", lib));
        } else if let Some(dir) = fl.strip_prefix("-L") {
            cmd.arg(format!("/libpath:{}", dir));
        }
    }

    let out = cmd.output().map_err(|e| format!("failed to run linker '{}': {}", linker.path.display(), e))?;
    if !out.status.success() {
        return Err(format!(
            "Windows PE link failed ({}):\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok("arca-ld (lld-link PE)".into())
}

fn link_wasm(linker: &ResolvedLinker, opts: &LinkOptions) -> Result<String, String> {
    if !linker.is_lld {
        return Err("Linking WASM targets requires `arca-ld` (`lld`).".into());
    }
    let mut cmd = Command::new(&linker.path);
    cmd.args(["-flavor", "wasm", "--no-entry", "--export-all"]);
    cmd.arg("-o").arg(&opts.output);
    for obj in &opts.objects {
        cmd.arg(obj);
    }
    for ar in &opts.archives {
        cmd.arg(ar);
    }
    let out = cmd.output().map_err(|e| format!("failed to run wasm-ld: {}", e))?;
    if !out.status.success() {
        return Err(format!(
            "WASM link failed ({}):\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok("arca-ld (wasm-ld)".into())
}
