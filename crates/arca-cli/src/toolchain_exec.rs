//! Content-addressed C object/binary caching and timeout-guarded subprocess execution.

use crate::toolchain::{arca_cache_dir, compiler_version, hardened_c_flags, SAFE_C_FLAGS};
use std::collections::hash_map::DefaultHasher;
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::process;
use std::time::Duration;

/// Content-addressed object cache for generated C (`output.c` -> `objs/out-<hash>.o`)
/// and linked native binaries (`bins/bin-<hash>`), keeping warm builds fast.
pub fn build_c_cached(
    cc_bin: &str,
    cc_args: &[String],
    opt: &str,
    c_path: &Path,
    c_code: &str,
    rt_inc: &str,
    rt_objs: &[std::path::PathBuf],
    cs_objs: &[std::path::PathBuf],
    cs_link_flags: &[String],
    out_bin: &Path,
) -> Result<(), String> {
    let mut obj_hasher = DefaultHasher::new();
    compiler_version(cc_bin, cc_args).hash(&mut obj_hasher);
    SAFE_C_FLAGS.hash(&mut obj_hasher);
    opt.hash(&mut obj_hasher);
    c_code.hash(&mut obj_hasher);
    if let Ok(hdr) = fs::read(Path::new(rt_inc).join("arca_runtime.h")) {
        hdr.hash(&mut obj_hasher);
    }
    let obj_hash = obj_hasher.finish();

    let mut link_hasher = DefaultHasher::new();
    obj_hash.hash(&mut link_hasher);
    for o in rt_objs.iter().chain(cs_objs.iter()) {
        o.hash(&mut link_hasher);
    }
    cs_link_flags.hash(&mut link_hasher);
    let link_hash = link_hasher.finish();

    let cache_root = arca_cache_dir();
    let objs_dir = cache_root.join("objs");
    let bins_dir = cache_root.join("bins");
    let _ = fs::create_dir_all(&objs_dir);
    let _ = fs::create_dir_all(&bins_dir);

    let cached_bin = bins_dir.join(format!("bin-{:016x}", link_hash));
    if cached_bin.exists() {
        let _ = fs::remove_file(out_bin);
        if fs::copy(&cached_bin, out_bin).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(out_bin, fs::Permissions::from_mode(0o755));
            }
            return Ok(());
        }
    }

    let cached_obj = objs_dir.join(format!("out-{:016x}.o", obj_hash));
    if !cached_obj.exists() {
        let mut ccmd = process::Command::new(cc_bin);
        ccmd.args(cc_args)
            .arg(opt)
            .args(SAFE_C_FLAGS)
            .args(hardened_c_flags(opt))
            .arg("-c")
            .arg(c_path)
            .args(&["-I", rt_inc, "-o"])
            .arg(&cached_obj);
        let st = ccmd.status().map_err(|e| format!("Failed to invoke C compiler: {}", e))?;
        if !st.success() {
            let _ = fs::remove_file(&cached_obj);
            return Err(format!("C compilation failed with code: {}", st));
        }
    }

    let _ = fs::remove_file(out_bin);
    let mut lcmd = process::Command::new(cc_bin);
    lcmd.args(cc_args).arg(opt).arg("-fstack-protector-strong").arg(&cached_obj).arg("-o").arg(out_bin);
    #[cfg(target_os = "linux")]
    lcmd.args(&["-pie", "-Wl,-z,relro,-z,now,-z,noexecstack"]);
    for o in rt_objs.iter().chain(cs_objs.iter()) {
        lcmd.arg(o);
    }
    for lf in cs_link_flags {
        lcmd.arg(lf);
    }
    lcmd.args(&["-lpthread", "-lm"]);
    let st = lcmd.status().map_err(|e| format!("Failed to invoke C linker: {}", e))?;
    if !st.success() {
        let _ = fs::remove_file(out_bin);
        return Err(format!("C compilation failed with code: {}", st));
    }
    let _ = fs::copy(out_bin, &cached_bin);
    Ok(())
}

/// Resolve an optional timeout in seconds from `--timeout=<secs>` CLI flag or env var.
pub fn resolve_timeout_secs(args: &[String], env_key: &str, default_secs: u64) -> u64 {
    if let Some(flag) = args.iter().find(|a| a.starts_with("--timeout=")) {
        if let Ok(v) = flag[10..].parse::<u64>() {
            return v;
        }
    }
    if let Ok(raw) = env::var(env_key) {
        if let Ok(v) = raw.trim().parse::<u64>() {
            return v;
        }
    }
    default_secs
}

fn wait_with_timeout(child: &mut process::Child, timeout_secs: u64) -> Result<process::ExitStatus, String> {
    if timeout_secs == 0 {
        return child.wait().map_err(|e| format!("failed to wait on child process: {}", e));
    }
    let start = std::time::Instant::now();
    let limit = Duration::from_secs(timeout_secs);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {
                if start.elapsed() >= limit {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("execution timed out after {}s", timeout_secs));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("failed polling child process: {}", e)),
        }
    }
}

/// Run a command with inherited stdio and optional wall-clock timeout guard.
pub fn run_status_with_timeout(mut cmd: process::Command, timeout_secs: u64) -> Result<process::ExitStatus, String> {
    if timeout_secs == 0 {
        return cmd.status().map_err(|e| format!("failed to invoke process: {}", e));
    }
    let mut child = cmd.spawn().map_err(|e| format!("failed to spawn process: {}", e))?;
    wait_with_timeout(&mut child, timeout_secs)
}

/// Capture stdout/stderr from a command with optional wall-clock timeout guard.
pub fn run_output_with_timeout(mut cmd: process::Command, timeout_secs: u64) -> Result<process::Output, String> {
    if timeout_secs == 0 {
        return cmd.output().map_err(|e| format!("failed to capture output: {}", e));
    }
    use std::io::Read;
    cmd.stdout(process::Stdio::piped()).stderr(process::Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("failed to spawn process: {}", e))?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_h = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut r) = out_pipe { let _ = r.read_to_end(&mut buf); }
        buf
    });
    let err_h = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut r) = err_pipe { let _ = r.read_to_end(&mut buf); }
        buf
    });
    let res = wait_with_timeout(&mut child, timeout_secs);
    let stdout = out_h.join().unwrap_or_default();
    let stderr = err_h.join().unwrap_or_default();
    match res {
        Ok(status) => Ok(process::Output { status, stdout, stderr }),
        Err(e) => Err(e),
    }
}
