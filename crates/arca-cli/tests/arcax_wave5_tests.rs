use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn arca_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_arca-cli"))
}

fn temp_dir(tag: &str) -> PathBuf {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("arca_w5_e2e_{}_{}", tag, ts));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn wave5_arca_lint_catches_hooks_tailwind_key_raw_draw_and_style_rules() {
    let dir = temp_dir("lint");
    fs::create_dir_all(dir.join("src")).unwrap();

    fs::write(
        dir.join("src/Bad.arcax"),
        r#"
fn BadComp(cond: bool, items: i64) -> i64 {
    let unused_val = 123
    let a = 1; let b = 2
    if cond {
        let _x = useState(0)
    }
    push_quad(0, 0.0, 0.0, 10.0, 10.0, 0.0, 0)
    let _el = (
        <Col className="p-4 bg-notarealcolor rounded-lg">
            {for item in items {
                <Row className="p-2">{item}</Row>
            }}
        </Col>
    )
    return a + b
}
"#,
    )
    .unwrap();

    let out = Command::new(arca_bin())
        .current_dir(&dir)
        .args(["lint", "src", "--json"])
        .output()
        .expect("failed to run arca lint");

    assert!(!out.status.success(), "expected arca lint to fail on ARCA-HOOK-001 error");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("ARCA-HOOK-001"), "missing ARCA-HOOK-001:\n{}", stdout);
    assert!(stdout.contains("ARCA-TW-001"), "missing ARCA-TW-001:\n{}", stdout);
    assert!(stdout.contains("ARCA-JSX-001"), "missing ARCA-JSX-001:\n{}", stdout);
    assert!(stdout.contains("ARCA-UI-001"), "missing ARCA-UI-001:\n{}", stdout);
    assert!(stdout.contains("ARCA-STYLE-001"), "missing ARCA-STYLE-001:\n{}", stdout);
    assert!(stdout.contains("ARCA-DEAD-001"), "missing ARCA-DEAD-001:\n{}", stdout);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wave5_arca_fmt_formats_arcax_idempotently_and_passes_check_and_deny_warnings() {
    let dir = temp_dir("fmt");
    fs::create_dir_all(dir.join("src")).unwrap();

    fs::write(
        dir.join("src/Clean.arcax"),
        "export fn Card(title: string) -> i64 {\nlet a = 1; let b = 2\nlet _view = (\n<Col className=\"p-4 gap-2 bg-surface rounded-lg\">\n<Text className=\"text-sm font-semibold text-primary\">{title}</Text>\n</Col>\n)\nreturn a + b\n}\n",
    )
    .unwrap();

    // Before fmt: --check should fail
    let chk1 = Command::new(arca_bin())
        .current_dir(&dir)
        .args(["fmt", "src", "--check"])
        .output()
        .unwrap();
    assert!(!chk1.status.success(), "expected fmt --check to fail before formatting");

    // Run fmt
    let fmt_run = Command::new(arca_bin())
        .current_dir(&dir)
        .args(["fmt", "src"])
        .output()
        .unwrap();
    assert!(fmt_run.status.success(), "arca fmt failed");

    // After fmt: --check must succeed (idempotent!)
    let chk2 = Command::new(arca_bin())
        .current_dir(&dir)
        .args(["fmt", "src", "--check"])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "expected fmt --check to pass after formatting:\n{}\n{}",
        String::from_utf8_lossy(&chk2.stdout),
        String::from_utf8_lossy(&chk2.stderr)
    );

    // And lint --deny-warnings must pass with 0 errors and 0 warnings!
    let lint = Command::new(arca_bin())
        .current_dir(&dir)
        .args(["lint", "src", "--deny-warnings"])
        .output()
        .unwrap();
    assert!(
        lint.status.success(),
        "expected arca lint --deny-warnings to pass:\n{}\n{}",
        String::from_utf8_lossy(&lint.stdout),
        String::from_utf8_lossy(&lint.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}
