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
    let d = std::env::temp_dir().join(format!("arca_w3_e2e_{}_{}", tag, ts));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn wave3_pkg_react_hooks_context_provider_and_zustand_store() {
    let dir = temp_dir("react");
    let react_path = repo_root().join("pkg/react");
    fs::write(
        dir.join("arca.toml"),
        format!(
            "[package]\nname = \"w3_react_demo\"\nversion = \"0.1.0\"\ncaps = []\n\n[dependencies]\nreact = {{ path = \"{}\" }}\n",
            react_path.display()
        ),
    )
    .unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();

    fs::write(
        dir.join("src/App.arcax"),
        r#"
import {
    Element, Fragment, TwStyle, tw_empty,
    el_create, el_get, el_children_len, el_children_get,
    react_reset, react_render, react_keyed, react_is_dirty, react_dispatch_click,
    useState, useReducer, useRef, useEffect, useMemo, useId,
    Context, createContext, useContext,
    Store, createStore, useStore, useSelector
} from "react"

export struct AppState {
    mode: string,
    clicks: i64
}

fn Box(className: string = "", tw: TwStyle = tw_empty(), text: string = "", onClick: () -> void = () => {}, children: i64 = 0) -> Element {
    return el_create("Box", text: text, className: className, tw: tw, children: children, onClick: onClick)
}

fn Label(text: string = "") -> Element {
    return el_create("Label", text: text)
}

fn ThemeReader(ctx: Context<string>) -> Element {
    let t = useContext<string>(ctx)
    return <Label>{t}</Label>
}

fn ChildWithEffect(log_ref: Store<string>) -> Element {
    useEffect(() => {
        log_ref.update((s: string) => `${s}M`)
        return () => {
            log_ref.update((s: string) => `${s}U`)
        }
    }, "once")
    return <Label>child</Label>
}

export fn run_react_suite() {
    react_reset()
    let theme_ctx = createContext<string>("default-theme")
    let app_store = createStore<AppState>(AppState { mode: "agent", clicks: 0 })
    let effect_log = createStore<string>("")
    let memo_runs = createStore<i64>(0)

    let render_root = () => {
        let [count, setCount] = useState<i64>(0)
        let [total, dispatch] = useReducer<i64, string>((acc: i64, act: string) => {
            if act == "add5" { return acc + 5 }
            return acc
        }, 10)
        let render_ref = useRef<i64>(0)
        render_ref.set(render_ref.get() + 1)

        let id = useId()
        let doubled = useMemo<i64>(() => {
            memo_runs.update((n: i64) => n + 1)
            return count * 2
        }, `${count}`)

        let mode = useSelector<AppState, string>(app_store, (s: AppState) => s.mode)
        let show_child = count < 2

        return (
            <Box
                className="flex-col p-4 bg-surface"
                text={`c=${count};t=${total};d=${doubled};r=${render_ref.get()};m=${mode};id=${id}`}
                onClick={() => {
                    setCount(count + 1)
                    dispatch("add5")
                }}
            >
                <theme_ctx.Provider value="light">
                    <ThemeReader ctx={theme_ctx} />
                    <theme_ctx.Provider value="dark">
                        <ThemeReader ctx={theme_ctx} />
                    </theme_ctx.Provider>
                </theme_ctx.Provider>
                <ThemeReader ctx={theme_ctx} />
                {show_child && react_keyed("effect-child", () => <ChildWithEffect log_ref={effect_log} />)}
            </Box>
        )
    }

    // Render 1 (initial)
    let r1 = react_render(render_root)
    let n1 = el_get(r1.id)
    let ch1 = n1.children_handle
    let prov1 = el_get(el_children_get(ch1, 0))
    let t_light = el_get(el_children_get(prov1.children_handle, 0)).text
    let prov2 = el_get(el_children_get(prov1.children_handle, 1))
    let t_dark = el_get(el_children_get(prov2.children_handle, 0)).text
    let t_def = el_get(el_children_get(ch1, 1)).text
    println(`R1:${n1.text}|CTX:${t_light},${t_dark},${t_def}|EFF:${effect_log.get()}|MEMO:${memo_runs.get()}`)

    // Re-render without state change: useMemo MUST NOT recompute!
    let r1b = react_render(render_root)
    println(`R1B:${el_get(r1b.id).text}|MEMO:${memo_runs.get()}`)

    // Click root Box -> count=1, total=15, memo recomputes once!
    react_dispatch_click(r1b.id)
    let dirty_after_click = react_is_dirty()
    let r2 = react_render(render_root)
    println(`R2:${el_get(r2.id).text}|DIRTY:${dirty_after_click}|EFF:${effect_log.get()}|MEMO:${memo_runs.get()}`)

    // Update Zustand store -> mode="bot", triggers dirty!
    app_store.update((s: AppState) => AppState { mode: "bot", clicks: s.clicks + 1 })
    let dirty_after_store = react_is_dirty()
    // Click again -> count=2 -> unmounts ChildWithEffect -> cleanup "U" runs!
    react_dispatch_click(r2.id)
    let r3 = react_render(render_root)
    println(`R3:${el_get(r3.id).text}|SD:${dirty_after_store}|EFF:${effect_log.get()}|MEMO:${memo_runs.get()}`)
}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("src/main.arca"),
        "import { run_react_suite } from \"./App\"\nfn main() { run_react_suite() }\n",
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
        stdout.contains("R1:c=0;t=10;d=0;r=1;m=agent;id=arca-id-0-3|CTX:light,dark,default-theme|EFF:M|MEMO:1"),
        "R1 mismatch:\nSTDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );
    assert!(
        stdout.contains("R1B:c=0;t=10;d=0;r=2;m=agent;id=arca-id-0-3|MEMO:1"),
        "R1B mismatch (useMemo should cache):\nSTDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );
    assert!(
        stdout.contains("R2:c=1;t=15;d=2;r=3;m=agent;id=arca-id-0-3|DIRTY:true|EFF:M|MEMO:2"),
        "R2 mismatch:\nSTDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );
    assert!(
        stdout.contains("R3:c=2;t=20;d=4;r=4;m=bot;id=arca-id-0-3|SD:true|EFF:MU|MEMO:3"),
        "R3 mismatch (unmount cleanup & zustand store):\nSTDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );

    // Also verify `arca pkg audit` passes with caps = []!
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
