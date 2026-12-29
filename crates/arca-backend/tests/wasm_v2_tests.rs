use arca_backend::{emit_wasm_module_with_hir, WasmAbi};
use std::process::Command;

fn compile_wasm(src: &str, title: &str) -> Vec<u8> {
    let mut parser = arca_parser::Parser::new(arca_lexer::Lexer::new(src));
    let program = parser.parse_program();
    assert!(
        parser.diagnostics().is_empty(),
        "parse errors: {:?}",
        parser.diagnostics()
    );
    let hir = arca_hir::Lowerer::new().lower_program(&program);
    let mut air = arca_air::AirBuilder::new().build_module(&hir);
    arca_air::AirOptimizer::optimize_module(&mut air);
    let out = emit_wasm_module_with_hir(&air, Some(&hir), WasmAbi::Js, title)
        .expect("wasm emission failed");
    assert!(out.wasm_bytes.starts_with(b"\0asm\x01\0\0\0"));
    out.wasm_bytes
}

fn node_available() -> bool {
    Command::new("node")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn run_in_node(wasm: &[u8], js_body: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!(
        "arca_wasm_v2_{}_{}_{}.wasm",
        std::process::id(),
        seq,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::write(&tmp, wasm).expect("write temp wasm");
    let script = format!(
        r#"
const fs = require('fs');
const path = {};
const bytes = fs.readFileSync(path);
const valid = WebAssembly.validate(bytes);
if (!valid) {{ console.error('INVALID WASM MODULE'); process.exit(2); }}
const {{ loadArcaWasm }} = require({});
(async () => {{
  const mod = await loadArcaWasm(bytes, {{
    env: {{
      host_scale: (x, s) => x * s,
    }},
  }});
  {}
}})().catch(e => {{ console.error(e); process.exit(1); }});
"#,
        format!("{:?}", tmp.to_string_lossy().to_string()),
        format!("{:?}", format!("{}/src/wasm_runtime.js", env!("CARGO_MANIFEST_DIR"))),
        js_body
    );
    let output = Command::new("node")
        .args(["-e", &script])
        .output()
        .expect("run node");
    let _ = std::fs::remove_file(&tmp);
    assert!(
        output.status.success(),
        "node failed!\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[test]
fn test_wasm_v2_float_math_and_trig() {
    let wasm = compile_wasm(
        r#"
fn test_math(x: f64, y: f64) -> f64 {
    let a = x + y * 2.0
    let b = f_sqrt(a)
    let c = f_abs(-3.5)
    let d = f_clamp(10.0, 0.0, 4.0)
    let e = f_floor(2.9) + f_ceil(1.1)
    let s = f_sin(0.0) + f_cos(0.0)
    return b + c + d + e + s
}

fn cmp_f64(a: f64, b: f64) -> i32 {
    if a < b { return 1 }
    return 0
}

fn conv_roundtrip(n: i64) -> i64 {
    let f = to_f64(n) * 1.5
    return to_i64(f)
}
"#,
        "math_test",
    );
    if !node_available() {
        return;
    }
    let out = run_in_node(
        &wasm,
        r#"
const r = mod.exports.test_math(1.0, 4.0);
const c1 = mod.exports.cmp_f64(1.5, 2.5);
const c2 = mod.exports.cmp_f64(3.5, 2.5);
const rt = mod.exports.conv_roundtrip(10n);
console.log(JSON.stringify({ r, c1, c2, rt: Number(rt) }));
"#,
    );
    // sqrt(9)=3 + abs(-3.5)=3.5 + clamp=4 + (2+2)=4 + (0+1)=1 = 15.5
    assert_eq!(out, r#"{"r":15.5,"c1":1,"c2":0,"rt":15}"#);
}

#[test]
fn test_wasm_v2_structs_arena_and_f32_buffers() {
    let wasm = compile_wasm(
        r#"
struct Vec3 {
    x: f64,
    y: f64,
    z: f64
}

fn dot_pair(a: f64, b: f64, c: f64) -> f64 {
    let mut v = Vec3 { x: a, y: b, z: c }
    v.x = v.x * 2.0
    return v.x * v.x + v.y * v.y + v.z * v.z
}

fn write_f32_quad(ptr: i64, x: f64, y: f64, z: f64, w: f64) {
    arca_mem_store_f32(ptr, x)
    arca_mem_store_f32(ptr + 4, y)
    arca_mem_store_f32(ptr + 8, z)
    arca_mem_store_f32(ptr + 12, w)
}

fn write_u32_val(ptr: i64, v: i64) {
    arca_mem_store_u32(ptr, v)
}

fn stress_arena_and_grow(frames: i32, bytes_per_alloc: i32) -> i64 {
    let mut i = 0
    while i < frames {
        let m = arca_arena_mark()
        let p = arca_alloc(to_i64(to_f64(bytes_per_alloc)))
        arca_mem_store_u32(p, 0x33444341)
        arca_arena_reset(m)
        i = i + 1
    }
    return arca_arena_mark()
}

fn grow_past_initial() -> i64 {
    let p = arca_alloc(400000)
    arca_mem_store_f32(p + 399996, 42.5)
    let v = arca_mem_load_f32(p + 399996)
    return to_i64(v * 2.0)
}
"#,
        "mem_test",
    );
    if !node_available() {
        return;
    }
    let out = run_in_node(
        &wasm,
        r#"
const dot = mod.exports.dot_pair(3.0, 4.0, 0.0); // 6^2 + 4^2 = 52
const m0 = mod.exports.arca_arena_mark();
const fptr = mod.exports.arca_alloc(16);
mod.exports.write_f32_quad(BigInt(fptr), 1.5, -2.25, 3.75, 4.0);
const f32 = Array.from(mod.f32View(fptr, 4));
const uptr = mod.exports.arca_alloc(4);
mod.exports.write_u32_val(BigInt(uptr), 0x33444341n);
const magic = mod.u32View(uptr, 1)[0];
const markBefore = mod.exports.arca_arena_mark();
const markAfter = Number(mod.exports.stress_arena_and_grow(1000, 1024));
const grown = Number(mod.exports.grow_past_initial());
console.log(JSON.stringify({ dot, f32, magic, leaked: markAfter - markBefore, grown }));
"#,
    );
    assert_eq!(
        out,
        r#"{"dot":52,"f32":[1.5,-2.25,3.75,4],"magic":860111681,"leaked":0,"grown":85}"#
    );
}

#[test]
fn test_wasm_v2_custom_extern_import() {
    let wasm = compile_wasm(
        r#"
extern fn host_scale(x: f64, s: f64) -> f64

fn run_scaled(v: f64) -> f64 {
    return host_scale(v, 3.0) + 1.0
}
"#,
        "extern_test",
    );
    if !node_available() {
        return;
    }
    let out = run_in_node(&wasm, "console.log(mod.exports.run_scaled(7.0));");
    assert_eq!(out, "22");
}
