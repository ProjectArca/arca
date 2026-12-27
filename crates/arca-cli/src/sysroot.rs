//! Prebuilt Sysroot Management (`~/.arca/sysroot/<triple>/`) & Bundled `arca-ld` Installer.
//!
//! Once a target sysroot is installed (via release bundle or `arca toolchain build-sysroot`),
//! `arca build` links `libarca_rt.a`, `libarca_<pkg>.a`, and minimal OS stubs directly via
//! `arca-ld` + pure-Rust Mach-O signer with **ZERO** C compiler (`zig`, `clang`, `gcc`) or Xcode!

use crate::toolchain::{find_library_root, resolve_c_compiler, SAFE_C_FLAGS};
use arca_backend::{TargetOs, TargetSpec};
use arca_linker::{find_linker, write_static_archive};
use arca_modules::PackageManifest;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const RUNTIME_C_SOURCES: &[(&str, &str)] = &[
    ("arca_runtime.o", "runtime/arca_runtime.c"),
    ("arca_collections.o", "runtime/arca_collections.c"),
    ("arca_rt_extra.o", "runtime/arca_rt_extra.c"),
    ("arca_string.o", "runtime/arca_string.c"),
    ("arca_json.o", "runtime/arca_json.c"),
    ("arca_fs.o", "runtime/arca_fs.c"),
    ("arca_system.o", "runtime/arca_system.c"),
    ("arca_regex.o", "runtime/arca_regex.c"),
    ("arca_std_ext.o", "runtime/arca_std_ext.c"),
    ("arca_bytes.o", "runtime/arca_bytes.c"),
    ("arca_testing.o", "runtime/arca_testing.c"),
    ("http.o", "net/http.c"),
    ("http_client.o", "net/http_client.c"),
    ("socket.o", "net/socket.c"),
    ("arena.o", "alloc/arena.c"),
];

pub const FIRST_PARTY_NATIVE_PKGS: &[&str] = &["native", "raster", "jsc"];

pub fn arca_home_dir() -> PathBuf {
    if let Ok(d) = env::var("ARCA_HOME") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    if let Ok(home) = env::var("HOME") {
        PathBuf::from(home).join(".arca")
    } else {
        env::temp_dir().join("arca_home")
    }
}

/// Resolve the sysroot directory for `target` (`$ARCA_SYSROOT_DIR/<triple>`, sibling `sysroot/<triple>`, or `~/.arca/sysroot/<triple>`).
pub fn sysroot_dir_for(target: &TargetSpec) -> PathBuf {
    if let Ok(d) = env::var("ARCA_SYSROOT_DIR") {
        if !d.is_empty() {
            let p = PathBuf::from(d).join(&target.triple);
            if p.exists() {
                return p;
            }
        }
    }
    if let Ok(exe) = env::current_exe().and_then(fs::canonicalize) {
        if let Some(dir) = exe.parent() {
            for cand in [dir.join("sysroot").join(&target.triple), dir.join("../sysroot").join(&target.triple)] {
                if cand.exists() {
                    return cand;
                }
            }
        }
    }
    arca_home_dir().join("sysroot").join(&target.triple)
}

pub fn find_prebuilt_rt(target: &TargetSpec) -> Option<PathBuf> {
    let p = sysroot_dir_for(target).join("lib/libarca_rt.a");
    p.is_file().then_some(p)
}

pub fn find_prebuilt_pkg(target: &TargetSpec, pkg_name: &str) -> Option<(PathBuf, Vec<String>)> {
    let lib_dir = sysroot_dir_for(target).join("lib");
    let archive = lib_dir.join(format!("libarca_{}.a", pkg_name));
    if !archive.is_file() {
        return None;
    }
    let flags_file = lib_dir.join(format!("libarca_{}.flags", pkg_name));
    let flags = fs::read_to_string(&flags_file)
        .map(|s| s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default();
    Some((archive, flags))
}

/// Locate the Arca monorepo `pkg/` directory containing first-party native adapters.
pub fn find_pkg_root() -> Option<PathBuf> {
    let lib_root = find_library_root();
    if let Some(parent) = lib_root.parent() {
        let p = parent.join("pkg");
        if p.is_dir() {
            return Some(p);
        }
    }
    let cwd_pkg = PathBuf::from("pkg");
    if cwd_pkg.is_dir() {
        return Some(cwd_pkg);
    }
    None
}

/// Ensure `~/.arca/bin/arca-ld` points to a self-contained `lld` binary so linking works even with `PATH=""`.
pub fn ensure_arca_ld_installed() -> Result<PathBuf, String> {
    let bin_dir = arca_home_dir().join("bin");
    fs::create_dir_all(&bin_dir).map_err(|e| format!("failed to create '{}': {}", bin_dir.display(), e))?;
    let dest = bin_dir.join("arca-ld");
    if dest.is_file() {
        return Ok(dest);
    }
    let host = TargetSpec::host();
    if let Some(found) = find_linker(&host) {
        if found.is_lld {
            #[cfg(unix)]
            {
                let _ = fs::remove_file(&dest);
                std::os::unix::fs::symlink(&found.path, &dest)
                    .or_else(|_| fs::copy(&found.path, &dest).map(|_| ()))
                    .map_err(|e| format!("failed to install arca-ld from '{}': {}", found.path.display(), e))?;
            }
            #[cfg(not(unix))]
            {
                fs::copy(&found.path, &dest)
                    .map_err(|e| format!("failed to install arca-ld from '{}': {}", found.path.display(), e))?;
            }
            return Ok(dest);
        }
    }
    Err("Could not locate an `lld` / `rust-lld` binary to install as `~/.arca/bin/arca-ld`.".into())
}

fn compile_c_for_target(
    cc_bin: &str,
    cc_args: &[String],
    target: &TargetSpec,
    src: &Path,
    out_obj: &Path,
    include_dirs: &[PathBuf],
    extra_flags: &[String],
) -> Result<(), String> {
    let use_host_cc = target.is_macos() && cfg!(target_os = "macos") && cc_bin.contains("zig");
    let mut cmd = if use_host_cc {
        let mut c = Command::new("cc");
        let arch = if target.arch == arca_backend::TargetCpu::Aarch64 { "arm64" } else { "x86_64" };
        c.args(["-arch", arch, "-mmacosx-version-min=13.0"]);
        c
    } else {
        let mut c = Command::new(cc_bin);
        c.args(cc_args);
        let is_zig = cc_bin == "zig" || cc_bin.ends_with("/zig");
        if is_zig {
            c.args(["-target", target.zig_target_str()]);
        } else if !target.is_host() {
            c.args(["--target", &target.triple]);
        }
        if target.is_macos() {
            c.arg("-mmacosx-version-min=13.0");
        }
        c
    };
    cmd.arg("-O2").args(SAFE_C_FLAGS);
    if !target.is_windows() {
        cmd.arg("-fPIC");
    }
    for inc in include_dirs {
        cmd.arg("-I").arg(inc);
    }
    for fl in extra_flags {
        // Filter out link-only flags when compiling with `-c`
        if fl == "-framework" || fl.starts_with("-l") || fl.starts_with("-L") {
            continue;
        }
        // Skip framework names immediately following `-framework`
        if !fl.starts_with('-') {
            continue;
        }
        cmd.arg(fl);
    }
    cmd.arg("-c").arg(src).arg("-o").arg(out_obj);
    let out = cmd.output().map_err(|e| format!("failed to invoke {}: {}", cc_bin, e))?;
    if !out.status.success() {
        return Err(format!(
            "compiling '{}' for {} failed:\n{}",
            src.display(),
            target.triple,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

/// Build the complete prebuilt sysroot for `target`:
/// - `lib/libarca_rt.a`
/// - `lib/libarca_{native,raster,jsc}.a` + `.flags`
/// - `crt/` & `lib/` / `sdk/` minimal OS link stubs (so user builds need ZERO Zig/GCC/Xcode!)
pub fn build_sysroot_for_target(target: &TargetSpec, cc_override: Option<&str>) -> Result<PathBuf, String> {
    let _ = ensure_arca_ld_installed();
    let (cc_bin, cc_args) = resolve_c_compiler(cc_override);
    let sr = arca_home_dir().join("sysroot").join(&target.triple);
    let lib_dir = sr.join("lib");
    let obj_tmp = sr.join("tmp_objs");
    let _ = fs::remove_dir_all(&obj_tmp);
    fs::create_dir_all(&lib_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&obj_tmp).map_err(|e| e.to_string())?;

    let lib_root = find_library_root();
    let rt_inc = lib_root.join("runtime");

    // 1. Build `libarca_rt.a`
    let mut rt_objs = Vec::new();
    for (obj_name, rel) in RUNTIME_C_SOURCES {
        let src = lib_root.join(rel);
        if !src.exists() {
            continue;
        }
        let dst = obj_tmp.join(obj_name);
        compile_c_for_target(&cc_bin, &cc_args, target, &src, &dst, &[rt_inc.clone()], &[])?;
        rt_objs.push(dst);
    }
    let rt_refs: Vec<&Path> = rt_objs.iter().map(|p| p.as_path()).collect();
    let rt_archive = lib_dir.join("libarca_rt.a");
    write_static_archive(&rt_archive, &rt_refs, target.is_macos())?;
    println!("  [sysroot] built {}", rt_archive.display());

    // 2. Build first-party native packages (`native`, `raster`, `jsc`)
    if let Some(pkg_root) = find_pkg_root() {
        for pkg_name in FIRST_PARTY_NATIVE_PKGS {
            let pdir = pkg_root.join(pkg_name);
            let Ok(manifest) = PackageManifest::load_from_dir(&pdir) else {
                continue;
            };
            let Some(cs_all) = manifest.c_sources else {
                continue;
            };
            let cs = cs_all.for_os(target.os_name());
            if cs.files.is_empty() {
                continue;
            }
            // Note: Objective-C `.m` files can only be cross-compiled on macOS with Cocoa SDK headers
            if cs.files.iter().any(|f| f.ends_with(".m")) && !cfg!(target_os = "macos") {
                continue;
            }
            let pkg_tmp = obj_tmp.join(pkg_name);
            fs::create_dir_all(&pkg_tmp).ok();
            let mut incs: Vec<PathBuf> = cs
                .include_dirs
                .iter()
                .map(|d| {
                    let dp = Path::new(d);
                    if dp.is_absolute() { dp.to_path_buf() } else { pdir.join(dp) }
                })
                .collect();
            incs.push(rt_inc.clone());

            let mut pkg_objs = Vec::new();
            for (idx, rel) in cs.files.iter().enumerate() {
                let src = pdir.join(rel);
                let dst = pkg_tmp.join(format!("{}_{}.o", pkg_name, idx));
                compile_c_for_target(&cc_bin, &cc_args, target, &src, &dst, &incs, &cs.flags)?;
                pkg_objs.push(dst);
            }
            let obj_refs: Vec<&Path> = pkg_objs.iter().map(|p| p.as_path()).collect();
            let pkg_ar = lib_dir.join(format!("libarca_{}.a", pkg_name));
            write_static_archive(&pkg_ar, &obj_refs, target.is_macos())?;

            // Save link-only flags so user builds never need to re-parse or recompile C
            let mut lflags = Vec::new();
            let has_fw = cs.flags.iter().any(|f| f == "-framework");
            for fl in &cs.flags {
                if fl.starts_with("-l")
                    || fl.starts_with("-L")
                    || fl == "-framework"
                    || (!fl.starts_with('-') && has_fw)
                {
                    lflags.push(fl.clone());
                }
            }
            let _ = fs::write(lib_dir.join(format!("libarca_{}.flags", pkg_name)), lflags.join("\n"));
            println!("  [sysroot] built {}", pkg_ar.display());
        }
    }

    // 3. Provision minimal OS link stubs / CRT for zero-external-toolchain linking (`PATH=""`)
    match target.os {
        TargetOs::Macos => {
            if cfg!(target_os = "macos") {
                populate_macos_tbd_stubs(&sr)?;
            }
        }
        TargetOs::Linux => {
            if cc_bin == "zig" || cc_bin.ends_with("/zig") {
                populate_cross_crt_from_zig(&cc_bin, target, &sr)?;
            }
        }
        TargetOs::Windows => {
            if cc_bin == "zig" || cc_bin.ends_with("/zig") {
                populate_cross_crt_from_zig(&cc_bin, target, &sr)?;
            }
        }
        TargetOs::Wasm => {}
    }

    let _ = fs::remove_dir_all(&obj_tmp);
    Ok(sr)
}

fn copy_tbd_tree(src_dir: &Path, dst_dir: &Path) {
    let Ok(rd) = fs::read_dir(src_dir) else { return };
    let _ = fs::create_dir_all(dst_dir);
    for entry in rd.flatten() {
        let p = entry.path();
        let dst = dst_dir.join(entry.file_name());
        let Ok(meta) = fs::symlink_metadata(&p) else { continue };
        if meta.file_type().is_symlink() {
            #[cfg(unix)]
            if let Ok(link_target) = fs::read_link(&p) {
                let _ = fs::remove_file(&dst);
                let _ = std::os::unix::fs::symlink(&link_target, &dst);
            }
        } else if meta.is_dir() {
            let nm = entry.file_name();
            let ns = nm.to_string_lossy();
            // Skip Headers/Modules/Resources — we only need `.tbd` link stubs!
            if matches!(ns.as_ref(), "Headers" | "PrivateHeaders" | "Modules" | "Resources" | "Frameworks" | "XPCServices") {
                continue;
            }
            copy_tbd_tree(&p, &dst);
        } else if p.extension().map_or(false, |x| x == "tbd") {
            let _ = fs::copy(&p, &dst);
        }
    }
}

fn populate_macos_tbd_stubs(sr: &Path) -> Result<(), String> {
    let host_sdk = [
        "/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk",
        "/Applications/Xcode.app/Contents/Developer/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_dir());

    let Some(sdk) = host_sdk else {
        return Ok(());
    };
    let dst_sdk = sr.join("sdk");
    let _ = fs::remove_dir_all(&dst_sdk);
    let dst_usr_lib = dst_sdk.join("usr/lib");
    let dst_fw = dst_sdk.join("System/Library/Frameworks");
    fs::create_dir_all(&dst_usr_lib).ok();
    fs::create_dir_all(&dst_fw).ok();

    // Copy all `.tbd` stubs under `usr/lib` (tiny text YAML files, ~3 MB total)
    copy_tbd_tree(&sdk.join("usr/lib"), &dst_usr_lib);
    // Copy framework `.tbd` stubs preserving `Versions/A|C/` + `Current` symlinks (so re-exports resolve!)
    if let Ok(rd) = fs::read_dir(sdk.join("System/Library/Frameworks")) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().map_or(false, |e| e == "framework") {
                copy_tbd_tree(&p, &dst_fw.join(entry.file_name()));
            }
        }
    }
    println!("  [sysroot] bundled minimal macOS .tbd SDK stubs in {}", dst_sdk.display());
    Ok(())
}

/// Harvest target CRT objects (`crt1.o`/`crt2.o`) & libc/import archives once from `zig cc -v`
/// into `~/.arca/sysroot/<triple>/{crt,lib}/` so all subsequent cross-builds run with **ZERO Zig**.
fn populate_cross_crt_from_zig(zig_bin: &str, target: &TargetSpec, sr: &Path) -> Result<(), String> {
    let probe_dir = sr.join("tmp_probe");
    fs::create_dir_all(&probe_dir).ok();
    let probe_c = probe_dir.join("probe.c");
    let probe_out = probe_dir.join(format!("probe{}", target.exe_ext()));
    let _ = fs::write(
        &probe_c,
        "#include <stdio.h>\n#include <math.h>\n#include <pthread.h>\nint main(void){ printf(\"%f\", sin(1.0)); return 0; }\n",
    );

    let mut cmd = Command::new(zig_bin);
    cmd.args(["cc", "-target", target.zig_target_str(), "-v"]);
    if target.is_musl() {
        cmd.arg("-static");
    }
    cmd.arg(&probe_c).arg("-o").arg(&probe_out).args(["-lm", "-lpthread"]);
    let out = cmd.output().map_err(|e| format!("probe failed: {}", e))?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let crt_dir = sr.join("crt");
    let lib_dir = sr.join("lib");
    fs::create_dir_all(&crt_dir).ok();
    fs::create_dir_all(&lib_dir).ok();

    let mut harvested = 0usize;
    for raw_line in combined.lines() {
        for raw_tok in raw_line.split_whitespace() {
            let clean = raw_tok.trim_matches('"').trim_matches('\'');
            let p = Path::new(clean);
            if !p.is_file() {
                continue;
            }
            let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if fname.contains("probe") || fname.ends_with("_zcu.o") {
                continue;
            }
            if fname.ends_with(".o") && (fname.starts_with("crt") || fname.starts_with("Scrt") || fname.starts_with("rcrt")) {
                let dst = crt_dir.join(fname);
                if !dst.exists() && fs::copy(p, &dst).is_ok() {
                    harvested += 1;
                }
            } else if fname.ends_with(".a") || fname.ends_with(".lib") {
                let dst = lib_dir.join(fname);
                if !dst.exists() && fs::copy(p, &dst).is_ok() {
                    harvested += 1;
                }
            }
        }
    }
    let _ = fs::remove_dir_all(&probe_dir);
    println!(
        "  [sysroot] bundled {} CRT/libc archives for {} into {}",
        harvested,
        target.triple,
        sr.display()
    );
    Ok(())
}
