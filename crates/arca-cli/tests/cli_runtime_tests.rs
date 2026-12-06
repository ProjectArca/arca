use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../")
}

fn arca_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_arca-cli"))
}

fn isolated_build_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("arca_cli_rt_{}_{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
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
