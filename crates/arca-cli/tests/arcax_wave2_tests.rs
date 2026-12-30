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
    let d = std::env::temp_dir().join(format!("arca_w2_e2e_{}_{}", tag, ts));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn wave2_arcax_jsx_aot_tailwind_components_fragments_and_children() {
    let dir = temp_dir("jsx");
    fs::write(
        dir.join("arca.toml"),
        "[package]\nname = \"w2_jsx_demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();

    fs::write(
        dir.join("src/mini_ui.arca"),
        r#"
import { List } from "std/list"

export struct TwStyle {
    display: i64, flex_dir: i64, flex_grow: f64, flex_shrink: f64, flex_wrap: i64,
    justify: i64, align_items: i64, align_self: i64, overflow: i64, position: i64, z_index: i64,
    w: f64, h: f64, min_w: f64, min_h: f64, max_w: f64, max_h: f64,
    pt: f64, pr: f64, pb: f64, pl: f64, mt: f64, mr: f64, mb: f64, ml: f64, gap: f64,
    top: f64, right: f64, bottom: f64, left: f64,
    bg: i64, hover_bg: i64, active_bg: i64, text_color: i64, hover_text_color: i64,
    border_color: i64, hover_border_color: i64, focus_border_color: i64,
    border_w: f64, border_top_w: f64, border_right_w: f64, border_bottom_w: f64, border_left_w: f64,
    radius: f64, shadow: i64, opacity: f64,
    font_size: f64, font_weight: i64, font_family: i64, text_align: i64,
    truncate: bool, underline: bool, hover_underline: bool, cursor: i64, transition_ms: i64, animate: i64
}

export fn tw_empty() -> TwStyle {
    return TwStyle {
        display: 0, flex_dir: 0, flex_grow: -1.0, flex_shrink: -1.0, flex_wrap: 0,
        justify: 0, align_items: 0, align_self: 0, overflow: 0, position: 0, z_index: 0,
        w: -1.0, h: -1.0, min_w: -1.0, min_h: -1.0, max_w: -1.0, max_h: -1.0,
        pt: -1.0, pr: -1.0, pb: -1.0, pl: -1.0, mt: -1.0, mr: -1.0, mb: -1.0, ml: -1.0, gap: -1.0,
        top: -99999.0, right: -99999.0, bottom: -99999.0, left: -99999.0,
        bg: 0, hover_bg: 0, active_bg: 0, text_color: 0, hover_text_color: 0,
        border_color: 0, hover_border_color: 0, focus_border_color: 0,
        border_w: -1.0, border_top_w: -1.0, border_right_w: -1.0, border_bottom_w: -1.0, border_left_w: -1.0,
        radius: -1.0, shadow: 0, opacity: -1.0,
        font_size: -1.0, font_weight: 0, font_family: 0, text_align: 0,
        truncate: false, underline: false, hover_underline: false, cursor: 0, transition_ms: 0, animate: 0
    }
}

export struct Element {
    tag: string,
    summary: string
}

export fn el_empty() -> Element {
    return Element { tag: "empty", summary: "" }
}

export fn el_text(s: string) -> Element {
    return Element { tag: "text", summary: s }
}

export fn el_list_new() -> List<string> {
    return List<string>.new()
}

export fn el_list_push(acc: List<string>, el: Element) {
    if el.summary != "" {
        acc.push(el.summary)
    }
}

export fn el_list_extend(acc: List<string>, other: List<string>) {
    let n = other.len()
    let mut i = 0
    while i < n {
        acc.push(other.get(i))
        i = i + 1
    }
}

fn join_children(ch: List<string>) -> string {
    let n = ch.len()
    let mut out = ""
    let mut i = 0
    while i < n {
        if i > 0 { out = `${out}|` }
        out = `${out}${ch.get(i)}`
        i = i + 1
    }
    return out
}

export fn Fragment(children: List<string> = el_list_new()) -> Element {
    let joined = join_children(children)
    return Element { tag: "frag", summary: `<>:${joined}` }
}

export fn Row(className: string = "", tw: TwStyle = tw_empty(), children: List<string> = el_list_new()) -> Element {
    let pt_i = to_i64(tw.pt)
    let gap_i = to_i64(tw.gap)
    let r_i = to_i64(tw.radius)
    let joined = join_children(children)
    return Element {
        tag: "Row",
        summary: `Row(p=${pt_i},g=${gap_i},r=${r_i},bg=${tw.bg},hbg=${tw.hover_bg},cls=${className})[${joined}]`
    }
}

export fn Text(text: string = "", className: string = "", tw: TwStyle = tw_empty()) -> Element {
    let fs = to_i64(tw.font_size)
    return Element {
        tag: "Text",
        summary: `Text(fs=${fs},fw=${tw.font_weight},c=${tw.text_color}):${text}`
    }
}

export fn Badge(label: string = "") -> Element {
    return Element { tag: "Badge", summary: `Badge(${label})` }
}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("src/App.arcax"),
        r#"
import { Element, Fragment, Row, Text, Badge } from "./mini_ui"

export struct CardProps {
    title: string,
    count: i64,
    active: bool
}

export fn Card({ title, count, active }: CardProps) -> Element {
    return (
        <Row className="flex-row p-4 gap-2 rounded-lg bg-surface hover:bg-hover">
            <Text className="text-sm font-semibold text-primary">Hello {title} #{count}</Text>
            {active && <Badge label="LIVE" />}
            {!active && <Badge label="OFF" />}
        </Row>
    )
}

export fn render_app() -> Element {
    return (
        <>
            <Card key="c1" title="ArcaX" count={42} active />
            <Card key="c2" title="Idle" count={0} active={false} />
        </>
    )
}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("src/main.arca"),
        r#"
import { render_app } from "./App"

fn main() {
    let tree = render_app()
    println(tree.summary)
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
    // Verify AOT Tailwind values: p-4 => 16, gap-2 => 8, rounded-lg => 8, bg-surface => -2, hover:bg-hover => -7,
    // className cleared to "" because it was compiled AOT!
    // Text: text-sm => 13, font-semibold => 600, text-primary => -15
    assert!(
        stdout.contains("Row(p=16,g=8,r=8,bg=-2,hbg=-7,cls=)[Text(fs=13,fw=600,c=-15):Hello ArcaX #42|Badge(LIVE)]"),
        "unexpected output:\nSTDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );
    assert!(
        stdout.contains("Text(fs=13,fw=600,c=-15):Hello Idle #0|Badge(OFF)"),
        "unexpected output:\nSTDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wave2_arcax_mismatched_closing_tag_emits_e0150() {
    let src = "fn f() -> i64 { let x = <Row><Text>hi</Row></Text>; return 0 }";
    let mut parser = arca_parser::Parser::new(arca_lexer::Lexer::new(src)).with_jsx(true);
    let _ = parser.parse_program();
    assert!(
        parser.diagnostics().iter().any(|d| d.code.as_deref() == Some("E0150")),
        "expected E0150 diagnostic, got: {:?}",
        parser.diagnostics()
    );
}
