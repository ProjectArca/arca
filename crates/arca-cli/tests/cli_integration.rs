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
