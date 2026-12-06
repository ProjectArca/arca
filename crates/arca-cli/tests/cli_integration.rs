use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../")
}

fn arca_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_arca-cli"))
}

/// A build directory of its own for one test: tests run in parallel and must
/// not overwrite each other's generated files.
fn isolated_build_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("arca_cli_build_{}_{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

#[test]
fn test_cli_run_with_zig_or_fallback_and_cache() {
    let root = project_root();
    let out = Command::new(arca_bin())
        .args(["run", "tests/corpus/01_primitives.arca"])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", isolated_build_dir("run"))
        .output()
        .expect("failed to execute arca-cli run");
    assert!(
        out.status.success(),
        "arca run failed: stdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    if let Ok(home) = std::env::var("HOME") {
        let cache = PathBuf::from(home).join(".arca/cache");
        assert!(cache.exists(), "Expected ~/.arca/cache to exist");
    }
}

#[test]
fn test_cli_build_wasm_emit_dts_and_embed_dir() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_cli_integ_test");
    let dist_dir = tmp.join("dist");
    let _ = fs::create_dir_all(&dist_dir);
    fs::write(dist_dir.join("index.html"), "<h1>Arca</h1>").unwrap();
    let build = isolated_build_dir("wasm");

    // 1. --backend=wasm
    let wasm_out = Command::new(arca_bin())
        .args(["build", "tests/corpus/01_primitives.arca", "--backend=wasm"])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", &build)
        .output()
        .expect("failed to execute arca build --backend=wasm");
    assert!(wasm_out.status.success(), "{}", text(&wasm_out.stderr));
    let wat = fs::read_to_string(build.join("output.wat")).expect("missing output.wat");
    assert!(wat.contains("(module"));
    assert!(wat.contains("(func $main"));

    // 2. --emit-dts & --embed-dir
    let dts_out = Command::new(arca_bin())
        .args([
            "build",
            "tests/corpus/06_structs.arca",
            "--emit-dts",
            &format!("--embed-dir={}", dist_dir.display()),
        ])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", &build)
        .output()
        .expect("failed to execute arca build --emit-dts --embed-dir");
    assert!(dts_out.status.success(), "{}", text(&dts_out.stderr));
    let dts = fs::read_to_string(build.join("api.d.ts")).expect("missing api.d.ts");
    assert!(dts.contains("Auto-generated api.d.ts"));
    let c_out = fs::read_to_string(build.join("output.c")).expect("missing output.c");
    assert!(c_out.contains("arca_embedded_asset"));
    assert!(c_out.contains("/index.html"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_cli_manifest_c_sources_resolution() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_cli_csources_test");
    let _ = fs::create_dir_all(tmp.join("src"));
    let _ = fs::create_dir_all(tmp.join("csrc"));

    fs::write(
        tmp.join("arca.toml"),
        r#"
[package]
name = "csources-demo"
version = "0.2026.12"
edition = "2026"

[c_sources]
files = ["csrc/helper.c"]
include_dirs = ["csrc"]
flags = ["-O2"]
"#,
    )
    .unwrap();
    fs::write(
        tmp.join("csrc/helper.c"),
        "#include <stdint.h>\nint64_t custom_c_add(int64_t a, int64_t b) { return a + b; }\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/main.arca"),
        "fn main() {\n    println(42);\n}\n",
    )
    .unwrap();

    let out = Command::new(arca_bin())
        .args(["build", tmp.join("src/main.arca").to_str().unwrap()])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", isolated_build_dir("csources"))
        .output()
        .expect("failed to build with arca.toml [c_sources]");
    assert!(
        out.status.success(),
        "build failed: {}",
        text(&out.stderr)
    );
    let _ = fs::remove_dir_all(&tmp);
}

/// A C source of the package that does not compile fails the build with a
/// non-zero exit status instead of being skipped silently.
#[test]
fn test_cli_build_fails_when_a_package_c_source_fails() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_cli_csources_broken_test");
    let _ = fs::remove_dir_all(&tmp);
    let _ = fs::create_dir_all(tmp.join("src"));
    let _ = fs::create_dir_all(tmp.join("csrc"));
    fs::write(
        tmp.join("arca.toml"),
        "[package]\nname = \"broken\"\nversion = \"0.2026.12\"\nedition = \"2026\"\n\n[c_sources]\nfiles = [\"csrc/broken.c\"]\n",
    )
    .unwrap();
    fs::write(tmp.join("csrc/broken.c"), "this is not C\n").unwrap();
    fs::write(tmp.join("src/main.arca"), "fn main() {\n    println(42);\n}\n").unwrap();

    let out = Command::new(arca_bin())
        .args(["build", tmp.join("src/main.arca").to_str().unwrap()])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", isolated_build_dir("broken"))
        .output()
        .expect("failed to run arca build");
    assert!(!out.status.success(), "a broken C source must fail the build");
    assert!(text(&out.stderr).contains("C compilation failed"), "stderr: {}", text(&out.stderr));
    assert!(!text(&out.stdout).contains("SUCCESS"), "stdout: {}", text(&out.stdout));
    let _ = fs::remove_dir_all(&tmp);
}

/// A program that cannot be linked fails the build, leaves no binary behind
/// and never reports success; `run` returns the program's own exit status.
#[test]
fn test_cli_build_and_run_report_failure() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_cli_failure_test");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let build = isolated_build_dir("failure");

    let good = tmp.join("good.arca");
    fs::write(&good, "fn main() {\n    println(1);\n}\n").unwrap();
    let out = Command::new(arca_bin())
        .args(["build", good.to_str().unwrap()])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", &build)
        .output()
        .unwrap();
    assert!(out.status.success() && text(&out.stdout).contains("SUCCESS"), "{}", text(&out.stderr));
    assert!(build.join("output").exists(), "the first build must produce a binary");

    // The link step fails: the symbol does not exist anywhere.
    let bad = tmp.join("bad.arca");
    fs::write(&bad, "extern fn arca_no_such_symbol_anywhere() -> i64\nfn main() {\n    println(arca_no_such_symbol_anywhere());\n}\n").unwrap();
    let out = Command::new(arca_bin())
        .args(["build", bad.to_str().unwrap()])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", &build)
        .output()
        .unwrap();
    assert!(!out.status.success(), "a failed link must exit non-zero");
    assert!(text(&out.stderr).contains("C compilation failed"), "stderr: {}", text(&out.stderr));
    assert!(!text(&out.stdout).contains("SUCCESS"), "stdout: {}", text(&out.stdout));
    assert!(!build.join("output").exists(), "the previous binary must not be left to be run by mistake");

    let throws = tmp.join("throws.arca");
    fs::write(&throws, "fn main() {\n    println(\"before\");\n    throw 7;\n}\n").unwrap();
    let out = Command::new(arca_bin())
        .args(["run", throws.to_str().unwrap()])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", &build)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(70), "an uncaught throw exits with 70: {}", text(&out.stderr));
    assert!(text(&out.stdout).contains("before"));
    assert!(text(&out.stderr).contains("Uncaught exception: 7"));

    let _ = fs::remove_dir_all(&tmp);
    let _ = fs::remove_dir_all(&build);
}

#[test]
fn test_cli_git_dependency_fetch_and_lockfile() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_cli_gitdep_test");
    let _ = fs::remove_dir_all(&tmp);
    let dep_repo = tmp.join("my-c-dep");
    let app_dir = tmp.join("app");
    fs::create_dir_all(dep_repo.join("csrc")).unwrap();
    fs::create_dir_all(app_dir.join("src")).unwrap();

    fs::write(
        dep_repo.join("arca.toml"),
        "[package]\nname = \"my-c-dep\"\nversion = \"0.2026.12\"\nedition = \"2026\"\n\n[c_sources]\nfiles = [\"csrc/dep.c\"]\ninclude_dirs = [\"csrc\"]\nflags = [\"-O2\"]\n",
    )
    .unwrap();
    fs::write(
        dep_repo.join("csrc/dep.c"),
        "#include <stdint.h>\nint64_t arca_dep_magic(void) { return 777; }\n",
    )
    .unwrap();

    // Initialize local git repo and tag v0.2026.12
    assert!(Command::new("git").args(["init"]).current_dir(&dep_repo).status().unwrap().success());
    assert!(Command::new("git").args(["config", "user.email", "test@arca.dev"]).current_dir(&dep_repo).status().unwrap().success());
    assert!(Command::new("git").args(["config", "user.name", "Arca Test"]).current_dir(&dep_repo).status().unwrap().success());
    assert!(Command::new("git").args(["add", "."]).current_dir(&dep_repo).status().unwrap().success());
    assert!(Command::new("git").args(["commit", "-m", "init"]).current_dir(&dep_repo).status().unwrap().success());
    assert!(Command::new("git").args(["tag", "0.2026.12"]).current_dir(&dep_repo).status().unwrap().success());

    let dep_url = format!("file://{}", dep_repo.display());
    fs::write(
        app_dir.join("arca.toml"),
        format!(
            "[package]\nname = \"app\"\nversion = \"0.2026.12\"\nedition = \"2026\"\n\n[dependencies]\nmy-c-dep = {{ git = \"{}\", tag = \"0.2026.12\" }}\n",
            dep_url
        ),
    )
    .unwrap();
    fs::write(
        app_dir.join("src/main.arca"),
        "fn main() {\n    println(42);\n}\n",
    )
    .unwrap();

    let pkg_cache_entry = PathBuf::from(std::env::var("HOME").unwrap())
        .join(".arca/pkg/my-c-dep-0.2026.12");
    let _ = fs::remove_dir_all(&pkg_cache_entry);

    let out = Command::new(arca_bin())
        .args(["build", app_dir.join("src/main.arca").to_str().unwrap()])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", isolated_build_dir("gitdep"))
        .output()
        .expect("failed to build with git dependency");
    assert!(out.status.success(), "build failed: {}", String::from_utf8_lossy(&out.stderr));
    assert!(pkg_cache_entry.exists(), "expected ~/.arca/pkg/my-c-dep-0.2026.12 to be cloned");
    let lock_content = fs::read_to_string(app_dir.join("arca.lock")).expect("expected arca.lock");
    assert!(lock_content.contains("name = \"my-c-dep\""));
    assert!(lock_content.contains("tag = \"0.2026.12\""));
    assert!(lock_content.contains("commit = "));

    let _ = fs::remove_dir_all(&tmp);
    let _ = fs::remove_dir_all(&pkg_cache_entry);
}

#[test]
fn test_cli_check_json_diagnostics() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_cli_check_json_test");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let ok_file = tmp.join("ok.arca");
    fs::write(&ok_file, "fn main() -> i64 {\n    0\n}\n").unwrap();
    let out_ok = Command::new(arca_bin())
        .args(["check", "--json", ok_file.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(out_ok.status.success(), "stderr: {}", text(&out_ok.stderr));
    assert_eq!(text(&out_ok.stdout).trim(), "[]");

    let bad_file = tmp.join("bad.arca");
    fs::write(&bad_file, "fn add(a: i64) -> i64 { a }\nfn main() {\n    let x: i64 = \"wrong\";\n    println(x);\n}\n").unwrap();
    let out_bad = Command::new(arca_bin())
        .args(["check", bad_file.to_str().unwrap(), "--json"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(!out_bad.status.success());
    let stdout = text(&out_bad.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&stdout).expect("valid JSON array");
    let arr = parsed.as_array().expect("JSON array");
    assert!(!arr.is_empty(), "expected at least one diagnostic: {}", stdout);
    assert!(arr[0].get("file").is_some());
    assert!(arr[0].get("line").is_some());
    assert!(arr[0].get("col").is_some());
    assert!(arr[0].get("code").is_some());
    assert!(arr[0].get("message").is_some());
    assert!(arr[0].get("hint").is_some());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_cli_cross_package_import_without_extern_fn_in_app() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_cli_cross_pkg_test");
    let _ = fs::remove_dir_all(&tmp);
    let pkg_dir = tmp.join("counter-pkg");
    let app_dir = tmp.join("my-app");
    fs::create_dir_all(pkg_dir.join("src")).unwrap();
    fs::create_dir_all(pkg_dir.join("csrc")).unwrap();
    fs::create_dir_all(app_dir.join("src")).unwrap();

    fs::write(
        pkg_dir.join("arca.toml"),
        "[package]\nname = \"counter-pkg\"\nversion = \"0.2026.12\"\nedition = \"2026\"\n\n[c_sources]\nfiles = [\"csrc/counter.c\"]\ninclude_dirs = [\"csrc\"]\nflags = [\"-O2\"]\n",
    )
    .unwrap();
    fs::write(
        pkg_dir.join("csrc/counter.c"),
        "#include <stdint.h>\nint64_t arca_ext_bump(int64_t x, int64_t d) { return x + d; }\n",
    )
    .unwrap();
    fs::write(
        pkg_dir.join("src/lib.arca"),
        "extern fn arca_ext_bump(x: i64, d: i64) -> i64\nexport struct Counter {\n    value: i64,\n}\nextend Counter {\n    export fn bump(self, delta: i64) -> i64 {\n        arca_ext_bump(self.value, delta)\n    }\n}\n",
    )
    .unwrap();

    fs::write(
        app_dir.join("arca.toml"),
        "[package]\nname = \"my-app\"\nversion = \"0.2026.12\"\nedition = \"2026\"\n\n[dependencies]\ncounter-pkg = { path = \"../counter-pkg\" }\n",
    )
    .unwrap();
    let main_src = "import { Counter } from \"counter-pkg\"\nfn main() {\n    let c = Counter { value: 30 }\n    println(c.bump(12))\n}\n";
    assert!(!main_src.contains("extern fn"));
    fs::write(app_dir.join("src/main.arca"), main_src).unwrap();

    let out = Command::new(arca_bin())
        .args(["run", app_dir.join("src/main.arca").to_str().unwrap()])
        .current_dir(&root)
        .output()
        .expect("run app importing cross-package typed struct+method");
    assert!(out.status.success(), "stderr: {}\nstdout: {}", text(&out.stderr), text(&out.stdout));
    assert!(text(&out.stdout).lines().any(|l| l.trim() == "42"), "stdout: {}", text(&out.stdout));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_cli_main_error_union_fail_exits_1() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_cli_main_eu_test");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let tmpl = |denom: &str| format!(
        "fn divide(a: i64, b: i64) -> i64 ! string {{\n    if b == 0 {{ return fail(\"division by zero\") }}\n    a / b\n}}\nfn main() -> i32 ! string {{\n    let x = divide(10, {})?\n    println(x)\n    0\n}}\n",
        denom
    );
    let src = tmp.join("main_eu.arca");
    fs::write(&src, tmpl("0")).unwrap();
    let out = Command::new(arca_bin())
        .args(["run", src.to_str().unwrap()])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", isolated_build_dir("main_eu_fail"))
        .output()
        .expect("run failing main() ! string");
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    assert!(text(&out.stderr).contains("ERROR: division by zero"));

    let ok = tmp.join("main_eu_ok.arca");
    fs::write(&ok, tmpl("2")).unwrap();
    let out = Command::new(arca_bin())
        .args(["run", ok.to_str().unwrap()])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", isolated_build_dir("main_eu_ok"))
        .output()
        .expect("run ok main() ! string");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", text(&out.stderr));
    assert!(text(&out.stdout).lines().any(|l| l.trim() == "5"));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_cli_cranelift_differential_parity() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_cli_cranelift_parity");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let src = tmp.join("parity.arca");
    fs::write(
        &src,
        "struct Pair { a: i64, b: i64 }\nextend Pair { fn sum(self) -> i64 { self.a + self.b } }\nfn mul2(x: i64) -> i64 { x * 2 }\nfn apply(f: fn(i64) -> i64, v: i64) -> i64 { f(v) }\nfn main() -> i32 {\n    let p = Pair { a: 17, b: 25 }\n    println(p.sum())\n    println(apply(mul2, 21))\n    println(`cl:${p.a + 1}`)\n    0\n}\n",
    )
    .unwrap();

    let b_c = isolated_build_dir("cl_parity_c");
    let b_cl = isolated_build_dir("cl_parity_cl");
    let c_build = Command::new(arca_bin())
        .args(["build", src.to_str().unwrap()])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", &b_c)
        .output()
        .unwrap();
    assert!(c_build.status.success(), "C build failed: {}", text(&c_build.stderr));
    let cl_build = Command::new(arca_bin())
        .args(["build", src.to_str().unwrap(), "--backend=cranelift"])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", &b_cl)
        .output()
        .unwrap();
    assert!(cl_build.status.success(), "Cranelift build failed: {}", text(&cl_build.stderr));

    let out_c = Command::new(b_c.join("output")).output().unwrap();
    let out_cl = Command::new(b_cl.join("output")).output().unwrap();
    assert_eq!(out_c.status.code(), Some(0));
    assert_eq!(out_cl.status.code(), Some(0));
    assert_eq!(out_c.stdout, out_cl.stdout);
    assert!(text(&out_cl.stdout).contains("cl:18"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_cli_run_timeout_guard() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_cli_timeout_test");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let src = tmp.join("hang.arca");
    fs::write(&src, "fn main() -> i32 {\n    while true {}\n    0\n}\n").unwrap();

    let out = Command::new(arca_bin())
        .args(["run", src.to_str().unwrap(), "--timeout=1"])
        .current_dir(&root)
        .output()
        .expect("run with --timeout=1");
    assert_eq!(out.status.code(), Some(124), "stderr: {}", text(&out.stderr));
    assert!(text(&out.stderr).contains("timed out after 1s"));
    let _ = fs::remove_dir_all(&tmp);
}
