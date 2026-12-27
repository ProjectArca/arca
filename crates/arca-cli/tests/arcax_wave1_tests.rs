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
    let d = std::env::temp_dir().join(format!("arca_w1_e2e_{}_{}", tag, ts));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn wave1_capturing_closures_destructuring_ternary_and_arcax_resolution() {
    let dir = temp_dir("all");
    fs::write(
        dir.join("arca.toml"),
        "[package]\nname = \"w1_demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();

    fs::write(
        dir.join("src/widget.arcax"),
        r#"
export struct StatePair {
    value: i64,
    set: (i64) -> i64
}

export struct CardProps {
    title: string,
    count: i64,
    onAction: (i64) -> i64
}

export fn make_pair(base: i64, mult: i64) -> StatePair {
    let updater = (x: i64) => (x + base) * mult
    return StatePair { value: base, set: updater }
}

export fn render_card({ title, count, onAction }: CardProps) -> string {
    let next = onAction(count)
    let badge = next > 20 ? "HIGH" : "LOW"
    return `${title}:${next}:${badge}`
}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("src/main.arca"),
        r#"
import { StatePair, CardProps, make_pair, render_card } from "./widget"

fn double_it(v: i64) -> i64 {
    return v * 2
}

fn apply(v: i64, f: (i64) -> i64) -> i64 {
    return f(v)
}

fn make_adder(k: i64) -> (i64) -> i64 {
    return (x: i64) => x + k
}

fn main() {
    let factor = 3
    let bias = 5
    let affine = (x: i64) => x * factor + bias
    let a = apply(4, affine)
    let b = apply(7, double_it)
    let add10 = make_adder(10)
    let c = add10(25)
    let d = make_adder(8)(4)

    let [val, set_fn] = make_pair(2, 4)
    let e = set_fn(5)

    let props = CardProps { title: "Task", count: 6, onAction: (n: i64) => n * factor + val }
    let { title, count } = props
    let card = render_card(props)

    let nested = a > 10 ? (b == 14 ? 99 : 1) : 0
    println(`A=${a} B=${b} C=${c} D=${d} E=${e} V=${val} T=${title}/${count} CARD=${card} N=${nested}`)
}
"#,
    )
    .unwrap();

    let out = Command::new(arca_bin())
        .current_dir(&dir)
        .env("ARCA_STD_DIR", repo_root().join("library/std"))
        .args(["run", "src/main.arca"])
        .output()
        .expect("failed to invoke arca-cli");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "arca run failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );
    assert!(
        stdout.contains("A=17 B=14 C=35 D=12 E=28 V=2 T=Task/6 CARD=Task:20:LOW N=99"),
        "unexpected output:\nSTDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );

    let _ = fs::remove_dir_all(&dir);
}
