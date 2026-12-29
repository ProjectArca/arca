//! End-to-end tests for Arca TS-native syntax, dual backends (Cranelift + C99),
//! ConstFloat C emission fix, inline linear-memory ops, and `arca fmt --migrate-ts`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn arca_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_arca-cli"))
}

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

#[test]
fn test_ts_native_syntax_runs_on_cranelift_and_c() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_ts_syntax_e2e");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let src = r#"
interface Describable {
    describe(): string
}

class Counter implements Describable {
    readonly base: i64
    step: i64

    total(n: i64): i64 {
        let sum = this.base
        for (let i = 0; i < n; i++) {
            sum += this.step
        }
        return sum
    }

    describe(): string {
        return `Counter(${this.base},${this.step})`
    }
}

function classify(code: i64): i64 {
    let out = 0
    switch (code) {
        case 1:
            out = 10
            break
        case 2:
            out = 20
            break
        default:
            out = 99
    }
    return out
}

function checkFloat(): i64 {
    // Regression test for C backend ConstFloat bug (`3.0 / 256.0` must not become integer `3 / 256 == 0`)
    const step: number = 3.0 / 256.0
    const scaled = step * 256.0
    if (scaled > 2.5 && scaled < 3.5) {
        return 1
    }
    return 0
}

function checkMemOps(): i64 {
    const mark = arca_lin_mark()
    const buf = arca_lin_alloc(64)
    arca_mem_zero(buf, 64)
    for (let i = 0; i < 8; i++) {
        arca_mem_store_u32(buf + (i << 2), (i + 1) * 10)
    }
    let acc = 0
    for (let i = 0; i < 8; i++) {
        acc += arca_mem_load_u32(buf + (i << 2))
    }
    arca_lin_reset(mark)
    return acc
}

@needs(Stdio)
function main(): i32 {
    const c = Counter { base: 5, step: 3 }
    const t = c.total(4)
    const ok: boolean = (t === 17) && (t !== 0)
    const sw = classify(2) + classify(99)
    const flt = checkFloat()
    const mem = checkMemOps()
    let inc = 1
    inc++
    inc++
    inc--
    console.log(`${c.describe()} t=${t} ok=${ok} sw=${sw} flt=${flt} mem=${mem} inc=${inc}`)
    return 0
}
"#;

    let file = tmp.join("ts_demo.arca");
    fs::write(&file, src).unwrap();

    // 1. Typecheck
    let chk = Command::new(arca_bin())
        .args(["check", file.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .expect("arca check");
    assert!(
        chk.status.success(),
        "arca check failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&chk.stdout),
        String::from_utf8_lossy(&chk.stderr)
    );

    let expected = "Counter(5,3) t=17 ok=true sw=119 flt=1 mem=360 inc=2";

    // 2. Build & run with Cranelift backend
    let cl_bin = tmp.join("ts_demo_cl");
    let cl_build = Command::new(arca_bin())
        .args(["build", "--backend=cranelift", file.to_str().unwrap(), "-o", cl_bin.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .expect("cranelift build");
    assert!(
        cl_build.status.success(),
        "cranelift build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&cl_build.stdout),
        String::from_utf8_lossy(&cl_build.stderr)
    );
    let cl_run = Command::new(&cl_bin).output().expect("run cranelift bin");
    assert!(cl_run.status.success());
    let cl_out = String::from_utf8_lossy(&cl_run.stdout);
    assert_eq!(cl_out.trim(), expected, "cranelift output mismatch");

    // 3. Build & run with C99 backend
    let c_bin = tmp.join("ts_demo_c");
    let c_build = Command::new(arca_bin())
        .args(["build", "--backend=c", "-O3", file.to_str().unwrap(), "-o", c_bin.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .expect("c build");
    assert!(
        c_build.status.success(),
        "c build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&c_build.stdout),
        String::from_utf8_lossy(&c_build.stderr)
    );
    let c_run = Command::new(&c_bin).output().expect("run c bin");
    assert!(c_run.status.success());
    let c_out = String::from_utf8_lossy(&c_run.stdout);
    assert_eq!(c_out.trim(), expected, "c backend output mismatch");

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_const_immutable_let_mutable_semantics() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_ts_const_let_test");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    // `let` is mutable by default in TS-native Arca
    let ok_src = tmp.join("ok.arca");
    fs::write(&ok_src, "function main(): i32 {\n    let x = 1\n    x = 2\n    x++\n    return x\n}\n").unwrap();
    let ok = Command::new(arca_bin())
        .args(["check", ok_src.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .expect("check mutable let");
    assert!(ok.status.success(), "mutable let should pass: {}", String::from_utf8_lossy(&ok.stderr));

    // `const` is immutable and triggers E0213
    let bad_src = tmp.join("bad.arca");
    fs::write(&bad_src, "function main(): i32 {\n    const x = 1\n    x = 2\n    return x\n}\n").unwrap();
    let bad = Command::new(arca_bin())
        .args(["check", "--json", bad_src.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .expect("check immutable const");
    assert!(!bad.status.success());
    let out = String::from_utf8_lossy(&bad.stdout);
    assert!(out.contains("E0213"), "expected E0213 for const reassignment, got: {}", out);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_fmt_migrate_ts_roundtrip() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_fmt_migrate_ts_test");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let src = tmp.join("legacy.arca");
    fs::write(
        &src,
        "fn add(a: i32, b: i32) -> i32 {\n    let base = a\n    let mut total = base\n    total += b\n    return total\n}\n\nfn main() -> i32 {\n    let ans = add(20, 22)\n    println(`ans=${ans}`)\n    return 0\n}\n",
    )
    .unwrap();

    let mig = Command::new(arca_bin())
        .args(["fmt", "--migrate-ts", src.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .expect("migrate-ts");
    assert!(mig.status.success(), "{}", String::from_utf8_lossy(&mig.stderr));

    let migrated = fs::read_to_string(&src).unwrap();
    assert!(migrated.contains("function add(a: i32, b: i32): i32"), "got:\n{}", migrated);
    assert!(migrated.contains("const base = a"), "got:\n{}", migrated);
    assert!(migrated.contains("let total = base"), "got:\n{}", migrated);
    assert!(migrated.contains("function main(): i32"), "got:\n{}", migrated);
    assert!(migrated.contains("const ans = add(20, 22)"), "got:\n{}", migrated);

    // Migrated file must pass `arca check` cleanly
    let chk = Command::new(arca_bin())
        .args(["check", src.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .expect("check migrated");
    assert!(chk.status.success(), "migrated file failed check: {}", String::from_utf8_lossy(&chk.stderr));

    let _ = fs::remove_dir_all(&tmp);
}
