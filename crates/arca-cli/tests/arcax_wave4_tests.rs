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
    let d = std::env::temp_dir().join(format!("arca_w4_e2e_{}_{}", tag, ts));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn wave4_pkg_ui_arcax_components_layout_tailwind_and_native_mount_check() {
    let dir = temp_dir("ui_native");
    let react_path = repo_root().join("pkg/react");
    let ui_path = repo_root().join("pkg/ui");
    fs::write(
        dir.join("arca.toml"),
        format!(
            "[package]\nname = \"w4_ui_demo\"\nversion = \"0.1.0\"\ncaps = []\n\n[dependencies]\nreact = {{ path = \"{}\" }}\nui = {{ path = \"{}\" }}\n",
            react_path.display(),
            ui_path.display()
        ),
    )
    .unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();

    fs::write(
        dir.join("src/CounterCard.arcax"),
        r#"
import { Element, useState, react_reset, react_render, react_dispatch_click, el_get } from "react"
import {
    Col, Row, Text, Button, Badge, Switch, Spacer, Divider,
    cn, dark_theme, light_theme, tw_resolve_color,
    react_layout_tree, react_hit_test
} from "ui"

export fn run_ui_test() {
    react_reset()
    let render_app = () => {
        let [count, setCount] = useState<i64>(0)
        let [dark, setDark] = useState<bool>(true)
        let btn_cls = cn("px-4 py-2 rounded-lg cursor-pointer", dark ? "bg-accent text-white" : "bg-surface text-primary")
        return (
            <Col className="w-full h-full p-4 gap-3 bg-bg">
                <Row className="h-10 items-center justify-between px-3 bg-surface rounded-lg border border-subtle">
                    <Text className="text-sm font-semibold text-primary">ArcaX Studio</Text>
                    <Spacer />
                    <Badge label={`Count ${count}`} />
                </Row>
                <Divider />
                <Row className="gap-2 items-center">
                    <Button className={btn_cls} onClick={() => setCount(count + 1)}>Increment</Button>
                    <Switch checked={dark} onToggle={(next: bool) => setDark(next)} />
                </Row>
            </Col>
        )
    }

    let t1 = react_render(render_app)
    let boxes1 = react_layout_tree(t1, 800.0, 600.0)
    let mut btn_cx = 0.0
    let mut btn_cy = 0.0
    let mut badge_text1 = ""
    let mut i = 0
    while i < boxes1.len() {
        let b = boxes1.get(i)
        let node = el_get(b.el_id)
        if node.tag == "Button" {
            btn_cx = b.x + b.w * 0.5
            btn_cy = b.y + b.h * 0.5
        }
        if node.tag == "Badge" {
            badge_text1 = node.text
        }
        i = i + 1
    }

    let hit_id = react_hit_test(boxes1, btn_cx, btn_cy)
    react_dispatch_click(hit_id)

    let t2 = react_render(render_app)
    let boxes2 = react_layout_tree(t2, 800.0, 600.0)
    let mut badge_text2 = ""
    let mut j = 0
    while j < boxes2.len() {
        let node = el_get(boxes2.get(j).el_id)
        if node.tag == "Badge" {
            badge_text2 = node.text
        }
        j = j + 1
    }

    let dt = dark_theme()
    let lt = light_theme()
    let dark_bg = tw_resolve_color(-2, dt)
    let light_bg = tw_resolve_color(-2, lt)
    println(`BOXES=${boxes1.len()} HIT=${hit_id >= 0} B1=${badge_text1} B2=${badge_text2} DIFF_THEME=${dark_bg != light_bg}`)
}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("src/main.arca"),
        "import { run_ui_test } from \"./CounterCard\"\nfn main() { run_ui_test() }\n",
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
        stdout.contains("HIT=true B1=Count 0 B2=Count 1 DIFF_THEME=true"),
        "unexpected output:\nSTDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );

    // Verify `arca pkg audit` passes with caps = [] for both react & ui!
    let audit = Command::new(arca_bin())
        .current_dir(&dir)
        .env("ARCA_STD_DIR", repo_root().join("library/std"))
        .args(["pkg", "audit"])
        .output()
        .expect("failed to run arca pkg audit");
    assert!(
        audit.status.success(),
        "arca pkg audit failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&audit.stdout),
        String::from_utf8_lossy(&audit.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wave4_dynamic_el_list_children_and_tw_runtime_parse() {
    let dir = temp_dir("ellist_tw");
    let react_path = repo_root().join("pkg/react");
    let ui_path = repo_root().join("pkg/ui");
    fs::write(
        dir.join("arca.toml"),
        format!(
            "[package]\nname = \"w4_ellist_tw\"\nversion = \"0.1.0\"\ncaps = []\n\n[dependencies]\nreact = {{ path = \"{}\" }}\nui = {{ path = \"{}\" }}\n",
            react_path.display(),
            ui_path.display()
        ),
    )
    .unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();

    fs::write(
        dir.join("src/TestElList.arcax"),
        r#"
import { Element, el_arena_reset, el_list_new, el_list_push, el_get } from "react"
import { Col, Row, Text, cn, tw_parse_cached, react_layout_tree } from "ui"

fn build_sub_items() -> i64 {
    let ch = el_list_new()
    el_list_push(ch, <Text>Alpha</Text>)
    el_list_push(ch, <Text>Beta</Text>)
    return ch
}

export fn run_check() {
    el_arena_reset()
    let items = el_list_new()
    el_list_push(items, <Text>TabOne</Text>)
    el_list_push(items, <Text>TabTwo</Text>)
    let sub = build_sub_items()
    let dyn_cls = cn("w-9 h-[34px] rounded-lg cursor-pointer", "bg-active border border-accent text-cyan-400")
    let tw = tw_parse_cached(dyn_cls)
    let tree = (
        <Col className="w-full h-full">
            <Row className={dyn_cls}>{items}</Row>
            <Col>{sub}</Col>
        </Col>
    )
    let boxes = react_layout_tree(tree, 600.0, 400.0)
    let mut found = ""
    let mut i = 0
    while i < boxes.len() {
        let node = el_get(boxes.get(i).el_id)
        if node.tag == "Text" {
            found = found + node.text + "|"
        }
        i = i + 1
    }
    println(`TEXTS=${found} W=${tw.w} H=${tw.h} BG=${tw.bg} BDR=${tw.border_color} BW=${tw.border_w} TC=${tw.text_color}`)
}
"#,
    )
    .unwrap();
    fs::write(
        dir.join("src/main.arca"),
        "import { run_check } from \"./TestElList\"\nfn main() { run_check() }\n",
    )
    .unwrap();

    let out = Command::new(arca_bin())
        .current_dir(&dir)
        .env("ARCA_STD_DIR", repo_root().join("library/std"))
        .args(["run", "src/main.arca"])
        .output()
        .expect("failed to run arca-cli");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "arca run failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );
    assert!(
        stdout.contains("TEXTS=TabOne|TabTwo|Alpha|Beta|")
            && stdout.contains("W=36")
            && stdout.contains("H=34")
            && stdout.contains("BG=-8")
            && stdout.contains("BDR=-12")
            && stdout.contains("BW=1"),
        "unexpected output:\nSTDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wave4_pkg_native_react_mount_typechecks_cleanly() {
    let dir = temp_dir("native_mount");
    let react_path = repo_root().join("pkg/react");
    let ui_path = repo_root().join("pkg/ui");
    let native_path = repo_root().join("pkg/native");
    fs::write(
        dir.join("arca.toml"),
        format!(
            "[package]\nname = \"w4_mount_demo\"\nversion = \"0.1.0\"\ncaps = [\"Ui\"]\n\n[dependencies]\nreact = {{ path = \"{}\" }}\nui = {{ path = \"{}\" }}\nnative = {{ path = \"{}\" }}\n",
            react_path.display(),
            ui_path.display(),
            native_path.display()
        ),
    )
    .unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("src/App.arcax"),
        r#"
import { Element, useState } from "react"
import { Col, Text, Button, dark_theme } from "ui"
import { mount_app } from "native"

fn App() -> Element {
    let [n, setN] = useState<i64>(0)
    return (
        <Col className="w-full h-full p-6 gap-3 bg-bg">
            <Text className="text-lg font-bold text-primary">Hello {n}</Text>
            <Button onClick={() => setN(n + 1)}>Click me</Button>
        </Col>
    )
}

fn main() needs { Ui } {
    mount_app(App, "ArcaX Demo", 800, 600, theme: dark_theme())
}
"#,
    )
    .unwrap();

    let out = Command::new(arca_bin())
        .current_dir(&dir)
        .env("ARCA_STD_DIR", repo_root().join("library/std"))
        .args(["check", "src/App.arcax"])
        .output()
        .expect("failed to invoke arca check");
    assert!(
        out.status.success(),
        "arca check on native mount_app failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}
