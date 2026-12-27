use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn arca_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_arca-cli"))
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn temp_dir(tag: &str) -> PathBuf {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("arca_sc_cgo_{}_{}", tag, ts));
    fs::create_dir_all(&d).unwrap();
    d
}

fn host_triple() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    { "aarch64-apple-darwin" }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    { "x86_64-apple-darwin" }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    { "x86_64-unknown-linux-musl" }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    { "aarch64-unknown-linux-musl" }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    { "x86_64-pc-windows-gnu" }
}

fn home_arca_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".arca"))
}

#[test]
fn cgo_blocked_by_default_enforces_ffi_cap_and_runs_with_flag() {
    let dir = temp_dir("cgo");
    fs::write(
        dir.join("arca.toml"),
        "[package]\nname = \"cgo_e2e\"\nversion = \"0.1.0\"\ncaps = [\"Ffi\"]\nallow_ffi = true\n",
    )
    .unwrap();

    // 1. Source with an exported fn calling C WITHOUT `needs { Ffi }` -> must fail capability check even with --cgo
    let src_no_cap = dir.join("no_cap.arca");
    fs::write(
        &src_no_cap,
        r#"// #cgo CFLAGS: -O2
// #include <stdint.h>
// static int64_t c_add_pair(int64_t a, int64_t b) { return a + b; }
import "C"

export fn bad_wrapper() -> i64 {
    return C.c_add_pair(20, 22)
}

fn main() {
    println(bad_wrapper())
}
"#,
    )
    .unwrap();

    // 1a. Default build (ARCA_CGO=0) must reject `import "C"` cleanly.
    let blocked = Command::new(arca_bin())
        .current_dir(&dir)
        .env("ARCA_STD_DIR", repo_root().join("library/std"))
        .env_remove("ARCA_CGO")
        .args(["build", "no_cap.arca", "-o", "build/blocked"])
        .output()
        .expect("invoke arca build");
    assert!(
        !blocked.status.success(),
        "expected build without --cgo to fail"
    );
    let blocked_err = String::from_utf8_lossy(&blocked.stderr);
    assert!(
        blocked_err.contains("ARCA_CGO=0") || blocked_err.contains("--cgo"),
        "expected actionable CGO error, got:\n{}",
        blocked_err
    );

    // 1b. With --cgo, omitting `needs { Ffi }` must fail capability check!
    let no_ffi = Command::new(arca_bin())
        .current_dir(&dir)
        .env("ARCA_STD_DIR", repo_root().join("library/std"))
        .args(["check", "--cgo", "no_cap.arca"])
        .output()
        .expect("invoke arca check --cgo");
    assert!(
        !no_ffi.status.success(),
        "expected missing `needs {{ Ffi }}` to fail check:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&no_ffi.stdout),
        String::from_utf8_lossy(&no_ffi.stderr),
    );
    let no_ffi_all = format!(
        "{}\n{}",
        String::from_utf8_lossy(&no_ffi.stdout),
        String::from_utf8_lossy(&no_ffi.stderr)
    );
    assert!(
        no_ffi_all.contains("Ffi"),
        "expected Ffi capability diagnostic, got:\n{}",
        no_ffi_all
    );

    // 2. Valid CGO program with `needs { Ffi }` + `// #cgo` flags + `import "C"`
    let src_ok = dir.join("ok.arca");
    fs::write(
        &src_ok,
        r#"// #cgo CFLAGS: -O2
// #include <stdint.h>
// #include <math.h>
// static int64_t c_mul_add(int64_t a, int64_t b, int64_t c) { return a * b + c; }
// static double c_hypot2(double x, double y) { return sqrt(x * x + y * y); }
import "C"

fn main() needs { Ffi } {
    let v = C.c_mul_add(6, 7, 1)
    let h = C.c_hypot2(3.0, 4.0)
    println(`V=${v} H=${h}`)
}
"#,
    )
    .unwrap();

    let out_bin = dir.join("build/cgo_ok");
    let built = Command::new(arca_bin())
        .current_dir(&dir)
        .env("ARCA_STD_DIR", repo_root().join("library/std"))
        .args(["build", "--cgo", "ok.arca", "-o", out_bin.to_str().unwrap()])
        .output()
        .expect("invoke arca build --cgo");
    assert!(
        built.status.success(),
        "arca build --cgo failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr),
    );
    assert!(out_bin.exists(), "expected output binary at {:?}", out_bin);

    let run = Command::new(&out_bin).output().expect("execute cgo binary");
    assert!(
        run.status.success(),
        "cgo binary exited non-zero: {:?}",
        run.status
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        stdout.contains("V=43 H=5"),
        "unexpected cgo output: {}",
        stdout
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn self_contained_hermetic_zero_path_build_and_run() {
    let Some(arca_home) = home_arca_dir() else { return };
    let ld = arca_home.join("bin").join("arca-ld");
    let sysroot_rt = arca_home
        .join("sysroot")
        .join(host_triple())
        .join("lib")
        .join("libarca_rt.a");
    if !ld.exists() || !sysroot_rt.exists() {
        eprintln!(
            "skipping hermetic test: toolchain sysroot not installed at {:?}",
            sysroot_rt
        );
        return;
    }

    let dir = temp_dir("hermetic");
    fs::write(
        dir.join("main.arca"),
        r#"
struct Vec2 { x: i64, y: i64 }
fn add(a: Vec2, b: Vec2) -> Vec2 {
    return Vec2 { x: a.x + b.x, y: a.y + b.y }
}
fn main() {
    let r = add(Vec2 { x: 19, y: 23 }, Vec2 { x: 1, y: 2 })
    println(`HERMETIC=${r.x},${r.y}`)
}
"#,
    )
    .unwrap();

    let out_bin = dir.join("build/hermetic_app");
    let build = Command::new(arca_bin())
        .current_dir(&dir)
        .env_clear()
        .env("HOME", std::env::var_os("HOME").unwrap())
        .env("PATH", "")
        .env("ARCA_STD_DIR", repo_root().join("library/std"))
        .args(["build", "main.arca", "-o", out_bin.to_str().unwrap()])
        .output()
        .expect("invoke hermetic arca build");
    assert!(
        build.status.success(),
        "hermetic zero-PATH build failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr),
    );
    assert!(out_bin.exists(), "expected binary at {:?}", out_bin);

    let run = Command::new(&out_bin).output().expect("run hermetic binary");
    assert!(
        run.status.success(),
        "hermetic binary failed (signing/runtime issue?): status={:?} stderr={}",
        run.status,
        String::from_utf8_lossy(&run.stderr),
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        stdout.contains("HERMETIC=20,25"),
        "unexpected hermetic output: {}",
        stdout
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cross_compile_linux_x86_64_static_elf_hermetic() {
    let Some(arca_home) = home_arca_dir() else { return };
    let ld = arca_home.join("bin").join("arca-ld");
    let linux_rt = arca_home
        .join("sysroot")
        .join("x86_64-unknown-linux-musl")
        .join("lib")
        .join("libarca_rt.a");
    if !ld.exists() || !linux_rt.exists() {
        eprintln!(
            "skipping linux cross-compile test: sysroot not installed at {:?}",
            linux_rt
        );
        return;
    }

    let dir = temp_dir("cross_linux");
    fs::write(
        dir.join("hello.arca"),
        "fn main() {\n    println(\"hello from linux elf64\")\n}\n",
    )
    .unwrap();

    let out_bin = dir.join("build/hello-linux-x64");
    let build = Command::new(arca_bin())
        .current_dir(&dir)
        .env_clear()
        .env("HOME", std::env::var_os("HOME").unwrap())
        .env("PATH", "")
        .env("ARCA_STD_DIR", repo_root().join("library/std"))
        .args([
            "build",
            "--target=x86_64-unknown-linux-musl",
            "hello.arca",
            "-o",
            out_bin.to_str().unwrap(),
        ])
        .output()
        .expect("invoke hermetic cross build");
    assert!(
        build.status.success(),
        "hermetic linux cross-build failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr),
    );

    let bytes = fs::read(&out_bin).expect("read linux binary");
    assert!(bytes.len() > 64, "ELF binary unexpectedly small");
    // ELF magic: 0x7f 'E' 'L' 'F', class=2 (64-bit), data=1 (little-endian), e_machine=0x3e (x86_64)
    assert_eq!(&bytes[0..4], b"\x7fELF", "missing ELF magic");
    assert_eq!(bytes[4], 2, "expected ELF64");
    assert_eq!(bytes[5], 1, "expected little-endian ELF");
    let e_machine = u16::from_le_bytes([bytes[18], bytes[19]]);
    assert_eq!(e_machine, 0x3e, "expected EM_X86_64 (0x3e), got {:#x}", e_machine);

    let _ = fs::remove_dir_all(&dir);
}
