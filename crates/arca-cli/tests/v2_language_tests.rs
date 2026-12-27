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
    let d = std::env::temp_dir().join(format!("arca_v2_e2e_{}_{}", tag, ts));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn v2_end_to_end_generic_list_dict_closures_named_defaults_and_single_manifest() {
    let dir = temp_dir("all");
    fs::write(
        dir.join("arca.toml"),
        "[package]\nname = \"v2_demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::create_dir_all(dir.join("core/models")).unwrap();
    fs::create_dir_all(dir.join("app")).unwrap();

    fs::write(
        dir.join("core/models/session.arca"),
        r#"
export struct Session {
    id: i64,
    title: string,
    score: f64
}

export fn make_session(id: i64, title: string = "Untitled", score: f64 = 1.0) -> Session {
    return Session { id: id, title: title, score: score }
}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("core/models/index.arca"),
        "export * from \"./session\"\n",
    )
    .unwrap();

    fs::write(
        dir.join("app/main.arca"),
        r#"
import { List } from "std/list"
import { Dict } from "std/dict"
import { Session, make_session } from "@/core/models"

fn apply_i64(x: i64, f: (i64) -> i64) -> i64 {
    return f(x)
}

fn box_area(w: i64 = 10, h: i64 = 5) -> i64 {
    return w * h
}

fn run_scoped_raii() -> i64 {
    let items = List<Session>.new()
    items.push(make_session(1, title: "Alpha", score: 9.5))
    items.push(make_session(2, score: 7.0))
    let first = items.get(0)
    let second = items.get(1)

    let by_name = Dict<Session>.new()
    by_name.set(first.title, first)
    by_name.set(second.title, second)
    let got = by_name.get("Alpha")

    // Both `items` and `by_name` are automatically RAII-dropped on return!
    return got.id * 100 + items.len() * 10 + by_name.len()
}

fn main() {
    let r = run_scoped_raii()
    let tripled = apply_i64(14, (x: i64) => x * 3)
    let area1 = box_area(h: 4, w: 6)
    let area2 = box_area()
    println(`R=${r} T=${tripled} A1=${area1} A2=${area2}`)
}
"#,
    )
    .unwrap();

    let out = Command::new(arca_bin())
        .current_dir(&dir)
        .env("ARCA_STD_DIR", repo_root().join("library/std"))
        .args(["run", "app/main.arca"])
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
        stdout.contains("R=122 T=42 A1=24 A2=50"),
        "unexpected output:\nSTDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );

    let _ = fs::remove_dir_all(&dir);
}
