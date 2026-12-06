//! C toolchain discovery, compilation cache, and Arca C runtime builder.

use std::collections::hash_map::DefaultHasher;
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process;
use std::time::Duration;

pub const ARCA_VERSION: &str = "0.2026.13";
pub const SAFE_C_FLAGS: &[&str] = &["-fno-strict-aliasing", "-fwrapv"];
pub const HARDENED_C_FLAGS: &[&str] = &["-fstack-protector-strong", "-fPIE"];

pub fn hardened_c_flags(opt: &str) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = HARDENED_C_FLAGS.to_vec();
    if opt != "-O0" {
        out.push("-D_FORTIFY_SOURCE=2");
    }
    out
}
/// C optimization levels accepted by `arca build` / `arca run` as `-O<level>`.
pub const OPT_LEVELS: &[&str] = &["-O0", "-O1", "-O2", "-O3", "-Os", "-Oz"];
/// Default of `arca build` and `arca bench`: an optimized production binary.
pub const OPT_RELEASE: &str = "-O3";
/// Default of `arca run` and `arca test`: the fastest edit -> run turnaround.
pub const OPT_DEBUG: &str = "-O0";

/// The last `-O<level>` among `args`, or `default`. An unknown `-O` value is an error.
pub fn opt_level_from_args(args: &[String], default: &'static str) -> &'static str {
    let mut level = default;
    for a in args {
        if !a.starts_with("-O") {
            continue;
        }
        match OPT_LEVELS.iter().copied().find(|l| l == a) {
            Some(l) => level = l,
            None => {
                eprintln!("Error: unknown optimization level '{}'. Expected one of: {}", a, OPT_LEVELS.join(", "));
                process::exit(1);
            }
        }
    }
    level
}

pub fn resolve_c_compiler(cc_override: Option<&str>) -> (String, Vec<String>) {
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
    if find_exe_in_path("zig").is_some() {
        return ("zig".into(), vec!["cc".into()]);
    }
    ("cc".into(), Vec::new())
}

fn find_exe_in_path(bin: &str) -> Option<PathBuf> {
    let p = Path::new(bin);
    if p.is_absolute() || bin.contains('/') || bin.contains('\\') {
        return p.is_file().then(|| p.to_path_buf());
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let cand = dir.join(bin);
        if cand.is_file() {
            return Some(cand);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{}.exe", bin));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

fn exe_fingerprint(bin: &str) -> Option<String> {
    let resolved = find_exe_in_path(bin)?;
    let canon = fs::canonicalize(&resolved).unwrap_or(resolved);
    let meta = fs::metadata(&canon).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some(format!("{}|{}|{}", canon.to_string_lossy(), meta.len(), mtime))
}

/// `$ARCA_CACHE_DIR` when set (hermetic builds such as benchmarks and CI), else `~/.arca/cache`.
pub fn arca_cache_dir() -> PathBuf {
    if let Ok(dir) = env::var("ARCA_CACHE_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(home) = env::var("HOME") {
        PathBuf::from(home).join(".arca").join("cache")
    } else {
        env::temp_dir().join("arca_cache")
    }
}

pub fn build_dir() -> String {
    env::var("ARCA_BUILD_DIR").unwrap_or_else(|_| "build".to_string())
}

pub fn out_path(name: &str) -> String {
    format!("{}/{}", build_dir(), name)
}

/// Locate the `library` directory containing `runtime/arca_runtime.h`.
pub fn find_library_root() -> PathBuf {
    if Path::new("library/runtime/arca_runtime.h").exists() {
        return PathBuf::from("library");
    }
    if let Ok(exe) = env::current_exe() {
        let mut cur = exe.parent();
        while let Some(dir) = cur {
            let direct = dir.join("library");
            if direct.join("runtime/arca_runtime.h").exists() {
                return direct;
            }
            let nested = dir.join("arca/library");
            if nested.join("runtime/arca_runtime.h").exists() {
                return nested;
            }
            cur = dir.parent();
        }
    }
    PathBuf::from("library")
}

pub fn runtime_include_dir() -> String {
    find_library_root().join("runtime").to_string_lossy().to_string()
}

pub fn compiler_version(cc_bin: &str, cc_args: &[String]) -> String {
    static VERSIONS: std::sync::Mutex<Option<Vec<(String, String)>>> = std::sync::Mutex::new(None);
    let key = format!("{} {}", cc_bin, cc_args.join(" "));
    if let Ok(cache) = VERSIONS.lock() {
        if let Some(entries) = cache.as_ref() {
            if let Some((_, v)) = entries.iter().find(|(k, _)| *k == key) {
                return v.clone();
            }
        }
    }
    let fp = exe_fingerprint(cc_bin);
    let cache_file = arca_cache_dir().join("cc_version.txt");
    if let (Some(ref cur_fp), Ok(raw)) = (&fp, fs::read_to_string(&cache_file)) {
        let mut lines = raw.lines();
        if let (Some(k), Some(f), Some(v)) = (lines.next(), lines.next(), lines.next()) {
            if k == key && f == cur_fp && !v.is_empty() {
                if let Ok(mut cache) = VERSIONS.lock() {
                    cache.get_or_insert_with(Vec::new).push((key, v.to_string()));
                }
                return v.to_string();
            }
        }
    }
    let version = process::Command::new(cc_bin)
        .args(cc_args)
        .arg("--version")
        .current_dir(env::temp_dir())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string())
        .unwrap_or_default();
    if let Some(ref cur_fp) = fp {
        if !version.is_empty() {
            let _ = fs::create_dir_all(arca_cache_dir());
            let _ = fs::write(&cache_file, format!("{}\n{}\n{}\n", key, cur_fp, version));
        }
    }
    if let Ok(mut cache) = VERSIONS.lock() {
        cache.get_or_insert_with(Vec::new).push((key, version.clone()));
    }
    version
}

pub fn compile_c_sources_list(
    cc_bin: &str,
    cc_args: &[String],
    opt: &str,
    base_dir: &Path,
    cs: &arca_modules::CSourcesConfig,
    objs: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let base_dir = &fs::canonicalize(base_dir).unwrap_or_else(|_| base_dir.to_path_buf());
    let mut hasher = DefaultHasher::new();
    compiler_version(cc_bin, cc_args).hash(&mut hasher);
    SAFE_C_FLAGS.hash(&mut hasher);
    HARDENED_C_FLAGS.hash(&mut hasher);
    opt.hash(&mut hasher);
    cs.flags.hash(&mut hasher);
    cs.include_dirs.hash(&mut hasher);

    let mut inputs: Vec<PathBuf> = cs.files.iter().map(|f| base_dir.join(f)).collect();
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
            cmd.current_dir(&cache_dir);
            // A manifest's own flags come last, so its `-O` level (if any) wins over `opt`.
            cmd.args(cc_args).arg(opt).args(SAFE_C_FLAGS).args(hardened_c_flags(opt));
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

pub fn ensure_runtime_cached(cc_bin: &str, cc_args: &[String], opt: &str) -> Result<Vec<PathBuf>, String> {
    auto_trim_cache();
    let lib_root = find_library_root();
    let rt_inc = lib_root.join("runtime");
    let sources = [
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

    let mut hasher = DefaultHasher::new();
    compiler_version(cc_bin, cc_args).hash(&mut hasher);
    SAFE_C_FLAGS.hash(&mut hasher);
    HARDENED_C_FLAGS.hash(&mut hasher);
    opt.hash(&mut hasher);
    if let Ok(bytes) = fs::read(rt_inc.join("arca_runtime.h")) {
        bytes.hash(&mut hasher);
    }
    for (_, rel) in &sources {
        if let Ok(bytes) = fs::read(lib_root.join(rel)) {
            bytes.hash(&mut hasher);
        }
    }
    let cache_dir = arca_cache_dir().join(format!("rt-{:016x}", hasher.finish()));
    let _ = fs::create_dir_all(&cache_dir);

    let mut objs = Vec::new();
    for (obj_name, rel) in &sources {
        let src_path = lib_root.join(rel);
        if !src_path.exists() {
            continue;
        }
        let obj_path = cache_dir.join(obj_name);
        if !obj_path.exists() {
            let mut cmd = process::Command::new(cc_bin);
            cmd.args(cc_args)
                .arg(opt)
                .args(SAFE_C_FLAGS)
                .args(hardened_c_flags(opt))
                .arg("-c")
                .arg(&src_path)
                .arg("-I")
                .arg(&rt_inc)
                .arg("-o")
                .arg(&obj_path);
            let output = cmd.output().map_err(|e| format!("failed to invoke {}: {}", cc_bin, e))?;
            if !output.status.success() {
                let _ = fs::remove_file(&obj_path);
                return Err(format!(
                    "the C runtime '{}' failed to compile:\n{}",
                    src_path.display(),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
        }
        objs.push(obj_path);
    }
    Ok(objs)
}

pub fn runtime_objects(cc_bin: &str, cc_args: &[String], opt: &str) -> Vec<PathBuf> {
    match ensure_runtime_cached(cc_bin, cc_args, opt) {
        Ok(objs) => objs,
        Err(e) => {
            eprintln!("[arca] {}", e);
            process::exit(1);
        }
    }
}

/// Content-addressed object cache for generated C (`output.c` -> `objs/out-<hash>.o`)
/// and linked native binaries (`bins/bin-<hash>`), keeping warm builds fast.
pub fn build_c_cached(
    cc_bin: &str,
    cc_args: &[String],
    opt: &str,
    c_path: &Path,
    c_code: &str,
    rt_inc: &str,
    rt_objs: &[PathBuf],
    cs_objs: &[PathBuf],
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
