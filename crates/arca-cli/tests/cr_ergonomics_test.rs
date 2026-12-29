use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn arca_bin() -> &'static str {
    env!("CARGO_BIN_EXE_arca-cli")
}

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn test_cr_ergonomics_void_main_eu_and_template_and_fn_ptr() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_cli_cr_ergonomics_test");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let ok_src = tmp.join("ok.arca");
    fs::write(
        &ok_src,
        "enum State { Ready, Err(i32) }\nfn check(s: State) -> i32 {\n    match s { State.Ready => 0, State.Err(c) => c }\n}\nfn bump(x: i32) -> i32 { x + 1 }\nfn apply(x: i32, f: fn(i32) -> i32) -> i32 { f(x) }\nfn half(n: i64) -> i64 ! string {\n    if n < 0 { return fail(\"neg\") }\n    n / 2\n}\nfn main() -> void ! string {\n    let mut v = half(20)?\n    v += 2\n    let code = check(State.Err(apply(v, bump)))\n    println(`{\"v\":${v},\"code\":${code},\"ok\":${code == 13}}`)\n}\n",
    )
    .unwrap();
    let out = Command::new(arca_bin())
        .args(["run", ok_src.to_str().unwrap()])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", tmp.join("build_ok"))
        .output()
        .expect("run void ! string ergonomics program");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("{\"v\":12,\"code\":13,\"ok\":true}"), "stdout: {}", stdout);

    let err_src = tmp.join("err.arca");
    fs::write(
        &err_src,
        "fn half(n: i64) -> i64 ! string {\n    if n < 0 { return fail(\"negative input\") }\n    n / 2\n}\nfn main() -> void ! string {\n    let _x = half(-1)?\n}\n",
    )
    .unwrap();
    let out_err = Command::new(arca_bin())
        .args(["run", err_src.to_str().unwrap()])
        .current_dir(&root)
        .env("ARCA_BUILD_DIR", tmp.join("build_err"))
        .output()
        .expect("run failing void ! string program");
    assert_eq!(out_err.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out_err.stderr).contains("ERROR: negative input"));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_let_mut_and_enum_exhaustiveness_enforced() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_cli_hardening_test");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let immut_src = tmp.join("immut.arca");
    fs::write(&immut_src, "function main(): i32 {\n    const x = 1\n    x = 2\n    return x\n}\n").unwrap();
    let out1 = Command::new(arca_bin())
        .args(["check", "--json", immut_src.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .expect("check immutable reassignment");
    assert!(!out1.status.success());
    let s1 = String::from_utf8_lossy(&out1.stdout);
    assert!(s1.contains("E0213"), "expected E0213 in: {}", s1);

    let nonexh_src = tmp.join("nonexh.arca");
    fs::write(
        &nonexh_src,
        "enum Color { Red, Green, Blue }\nfn f(c: Color) -> i32 {\n    match c {\n        Color.Red => 1,\n        Color.Green => 2,\n    }\n}\nfn main() -> i32 { f(Color.Red) }\n",
    )
    .unwrap();
    let out2 = Command::new(arca_bin())
        .args(["check", "--json", nonexh_src.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .expect("check non-exhaustive enum match");
    assert!(!out2.status.success());
    let s2 = String::from_utf8_lossy(&out2.stdout);
    assert!(s2.contains("E0214"), "expected E0214 in: {}", s2);
    assert!(s2.contains("Blue"), "expected missing Blue in: {}", s2);
    let _ = fs::remove_dir_all(&tmp);
}
