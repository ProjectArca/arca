use std::fs;
use std::process::Command;

#[test]
fn v2_pure_ui_flexbox_and_declarative_tree_end_to_end() {
    let dir = std::env::temp_dir().join(format!(
        "arca_v2_ui_flex_test_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src")).unwrap();

    let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let ui_path = repo_root.join("pkg/ui");

    fs::write(
        dir.join("arca.toml"),
        format!(
            r#"[package]
name = "ui_flex_e2e"
version = "0.1.0"
arca = "0.2027.01"
edition = "2026"
caps = []

[dependencies]
ui = {{ path = "{}" }}
"#,
            ui_path.display()
        ),
    )
    .unwrap();

    fs::write(
        dir.join("src/main.arca"),
        r#"import { List } from "std/list"
import {
    Bounds, FlexItem, bounds, flex_fixed, flex_grow,
    solve_row, split_3_cols, solve_grid, solve_wrap_row,
    responsive_centered, UiTree
} from "ui"

fn f2i(v: f64) -> i64 {
    let mut n = 0
    while ((n + 1) * 1.0) <= (v + 0.001) {
        n = n + 1
    }
    return n
}

fn main() {
    // 1. Flexbox row with fixed + grow + fixed
    let items = List<FlexItem>.new()
    items.push(flex_fixed(52.0))
    items.push(flex_grow(1.0, min_size: 200.0))
    items.push(flex_fixed(200.0))
    let r1 = solve_row(bounds(0.0, 0.0, 1000.0, 600.0), items, gap: 10.0)
    let c_w = f2i(r1.get(1).w) // 1000 - 52 - 200 - 20 = 728

    // 2. Responsive 3-column IDE layout at 1440px vs 640px
    let wide = split_3_cols(bounds(0.0, 0.0, 1440.0, 800.0), 260.0, 300.0, gap: 8.0, min_center: 320.0)
    let narrow = split_3_cols(bounds(0.0, 0.0, 640.0, 500.0), 260.0, 300.0, gap: 8.0, min_center: 320.0)
    let wide_center = f2i(wide.get(1).w)       // 1440 - 260 - 300 - 16 = 864
    let narrow_right = f2i(narrow.get(2).w)    // auto-shed to 0 on 640px!
    let narrow_center = f2i(narrow.get(1).w)   // >= 320 guaranteed!

    // 3. Responsive auto-fit Grid
    let g_narrow = solve_grid(bounds(0.0, 0.0, 460.0, 400.0), 6, 220.0, 80.0, gap: 12.0)
    let row2_y_narrow = f2i(g_narrow.get(2).y) // 2 cols on 460px -> item 2 wraps to y=92

    // 4. Wrap row for chips
    let ws = List<f64>.new()
    ws.push(120.0)
    ws.push(120.0)
    ws.push(120.0)
    let wrapped = solve_wrap_row(bounds(0.0, 0.0, 260.0, 200.0), ws, 28.0, gap_x: 8.0, gap_y: 8.0)
    let wrap_y = f2i(wrapped.get(2).y) // 120+8+120=248 <= 260, 3rd wraps to y=36

    // 5. Declarative UiTree build + layout + hit-test + hover cursor
    let tree = UiTree.new()
    let root = tree.col(-1, pad_x: 16.0, pad_y: 12.0, gap: 8.0)
    let bar = tree.row(root, h: 36.0, gap: 8.0, align: 2)
    let b1 = tree.button(bar, 101, "New", w: 100.0, h: 30.0)
    let _sp = tree.spacer(bar, flex_grow: 1.0)
    let b2 = tree.button(bar, 202, "Run", w: 90.0, h: 30.0)
    let _body = tree.col(root, flex_grow: 1.0)
    tree.layout(800.0, 600.0)

    let b1r = tree.bounds_of(b1)
    let b2r = tree.bounds_of(b2)
    let hit1 = tree.hit_action(b1r.x + 10.0, b1r.y + 10.0)
    let hit2 = tree.hit_action(b2r.x + 10.0, b2r.y + 10.0)
    let cur2 = tree.hover_cursor(b2r.x + 10.0, b2r.y + 10.0)
    let b2x = f2i(b2r.x) // 16 + (768 - 90) = 694

    println(`CW=${c_w} WC=${wide_center} NR=${narrow_right} NC=${narrow_center} GN=${row2_y_narrow} WY=${wrap_y} H1=${hit1} H2=${hit2} C2=${cur2} B2X=${b2x}`)
}
"#,
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_arca-cli");
    let out = Command::new(bin)
        .current_dir(&dir)
        .args(["run", "src/main.arca"])
        .output()
        .expect("run arca-cli");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "arca run failed:\nstdout:\n{}\nstderr:\n{}",
        stdout,
        stderr
    );
    assert!(
        stdout.contains("CW=728 WC=864 NR=0 NC=372 GN=92 WY=36 H1=101 H2=202 C2=1 B2X=694"),
        "unexpected output:\n{}\nstderr:\n{}",
        stdout,
        stderr
    );

    let _ = fs::remove_dir_all(&dir);
}
