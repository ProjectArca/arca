//! Pure-Rust Direct Zero-Dependency WebAssembly Binary (`.wasm`) Compiler (v2).
//!
//! Emits valid Wasm binary modules directly from SSA `AirModule` (and optional `HirProgram`) —
//! ZERO external `wasm-ld`, `wat2wasm`, or Emscripten required.
//!
//! Features:
//! - Typed ABI boundary (`i32`, `i64`, `f32`, `f64`, `void`) with canonical `i64`/`f64` locals inside bodies.
//! - Native IEEE-754 `f64` arithmetic, comparisons, and math ops (`sqrt`, `abs`, `floor`, `ceil`, `nearest`, `min`, `max`, `clamp`).
//! - On-demand `env.*` imports for trig/pow/exp/log (`f_sin`, `f_cos`, `f_tan`, `f_atan2`, `f_pow`, `f_exp`, `f_log`) and user `extern fn`.
//! - Deterministic struct layouts (`StructInit`, `FieldLoad`, `FieldStore`) from `HirProgram`.
//! - Auto-growing linear memory allocator (`arca_alloc`) + O(1) frame arena (`arca_arena_mark`/`arca_arena_reset`).
//! - Zero-copy raw linear-memory intrinsics (`arca_mem_store_f32`/`load_f32`, `f64`, `i32`, `u32`, `u8`, `copy`, `zero`, `f32_bits`).

use arca_air::{AirFunction, AirInstruction, AirModule, AirTerminator, AirValue, RegisterId};
use arca_ast::{BinaryOp, TypeAnnotation};
use arca_hir::HirProgram;
use arca_typechecker::{PrimitiveType, Type};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub const WASM_RUNTIME_JS: &str = include_str!("wasm_runtime.js");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WasmAbi {
    Js,
    Wasi,
}

#[derive(Debug, Clone)]
pub struct WasmOutput {
    pub wasm_bytes: Vec<u8>,
    pub js_loader: String,
    pub html_bundle: String,
    pub exported_fns: Vec<String>,
}

const VAL_I32: u8 = 0x7F;
const VAL_I64: u8 = 0x7E;
const VAL_F32: u8 = 0x7D;
const VAL_F64: u8 = 0x7C;

/// Internal canonical storage class for registers and memory slots inside function bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegClass {
    I64,
    F64,
}

fn reg_class_of_type(ty: &Type) -> RegClass {
    match ty {
        Type::Primitive(PrimitiveType::F32 | PrimitiveType::F64) | Type::UntypedFloat(_) => {
            RegClass::F64
        }
        _ => RegClass::I64,
    }
}

fn reg_class_of_ann(ann: &TypeAnnotation) -> RegClass {
    match ann {
        TypeAnnotation::Named(n) if n == "f32" || n == "f64" => RegClass::F64,
        _ => RegClass::I64,
    }
}

fn abi_valtype_of_type(ty: &Type) -> Option<u8> {
    match ty {
        Type::Primitive(PrimitiveType::Void) => None,
        Type::Primitive(PrimitiveType::I32 | PrimitiveType::U32) => Some(VAL_I32),
        Type::Primitive(PrimitiveType::F32) => Some(VAL_F32),
        Type::Primitive(PrimitiveType::F64) | Type::UntypedFloat(_) => Some(VAL_F64),
        _ => Some(VAL_I64),
    }
}

fn abi_valtype_of_ann(ann: &TypeAnnotation) -> Option<u8> {
    match ann {
        TypeAnnotation::Named(n) => match n.as_str() {
            "void" => None,
            "i32" | "u32" => Some(VAL_I32),
            "f32" => Some(VAL_F32),
            "f64" => Some(VAL_F64),
            _ => Some(VAL_I64),
        },
        _ => Some(VAL_I64),
    }
}

fn class_of_abi(vt: u8) -> RegClass {
    match vt {
        VAL_F32 | VAL_F64 => RegClass::F64,
        _ => RegClass::I64,
    }
}

fn write_uleb128(out: &mut Vec<u8>, mut val: u64) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

fn write_sleb128(out: &mut Vec<u8>, mut val: i64) {
    loop {
        let byte = (val & 0x7F) as u8;
        val >>= 7;
        let done = (val == 0 && (byte & 0x40) == 0) || (val == -1 && (byte & 0x40) != 0);
        out.push(if done { byte } else { byte | 0x80 });
        if done {
            break;
        }
    }
}

fn write_str(out: &mut Vec<u8>, s: &str) {
    write_uleb128(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

fn write_section(out: &mut Vec<u8>, id: u8, payload: &[u8]) {
    if payload.is_empty() {
        return;
    }
    out.push(id);
    write_uleb128(out, payload.len() as u64);
    out.extend_from_slice(payload);
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct FuncSig {
    params: Vec<u8>,
    results: Vec<u8>,
}

struct DataInterner {
    bytes: Vec<u8>,
    offsets: HashMap<String, u32>,
    base_offset: u32,
}

impl DataInterner {
    fn new(base_offset: u32) -> Self {
        Self {
            bytes: Vec::new(),
            offsets: HashMap::new(),
            base_offset,
        }
    }

    fn intern(&mut self, s: &str) -> u32 {
        if let Some(&off) = self.offsets.get(s) {
            return off;
        }
        let off = self.base_offset + self.bytes.len() as u32;
        self.bytes.extend_from_slice(s.as_bytes());
        self.bytes.push(0); // NUL-terminated for clean JS / C-ABI interop
        self.offsets.insert(s.to_string(), off);
        off
    }

    fn end_offset(&self) -> u32 {
        let raw = self.base_offset + self.bytes.len() as u32;
        (raw + 15) & !15
    }
}

#[derive(Clone)]
struct StructFieldInfo {
    offset: u32,
    class: RegClass,
    nested_struct: Option<String>,
}

#[derive(Default)]
struct StructTable {
    /// struct_name -> field_name -> info (8-byte aligned slots matching `StructInit`)
    fields: HashMap<String, HashMap<String, StructFieldInfo>>,
    /// struct_name -> total allocation size in bytes (min 8)
    sizes: HashMap<String, u32>,
    /// Fallback field -> info when struct name is unavailable
    by_field: HashMap<String, StructFieldInfo>,
}

impl StructTable {
    fn from_hir(hir: Option<&HirProgram>) -> Self {
        let mut tbl = Self::default();
        let Some(hir) = hir else { return tbl };
        let struct_names: HashSet<String> = hir.structs.keys().cloned().collect();
        for (sname, sdef) in &hir.structs {
            let mut fmap = HashMap::new();
            for (fi, f) in sdef.fields.iter().enumerate() {
                let nested_struct = match &f.type_ann {
                    TypeAnnotation::Named(n) if struct_names.contains(n) => Some(n.clone()),
                    _ => None,
                };
                let info = StructFieldInfo {
                    offset: (fi as u32) * 8,
                    class: reg_class_of_ann(&f.type_ann),
                    nested_struct,
                };
                tbl.by_field.entry(f.name.clone()).or_insert_with(|| info.clone());
                fmap.insert(f.name.clone(), info);
            }
            tbl.sizes.insert(sname.clone(), (sdef.fields.len().max(1) as u32) * 8);
            tbl.fields.insert(sname.clone(), fmap);
        }
        tbl
    }

    fn field(&self, struct_name: Option<&str>, field_name: &str) -> Option<&StructFieldInfo> {
        if let Some(sn) = struct_name {
            if let Some(info) = self.fields.get(sn).and_then(|m| m.get(field_name)) {
                return Some(info);
            }
        }
        self.by_field.get(field_name)
    }
}

#[derive(Clone)]
struct FnAbi {
    params: Vec<u8>,
    result: Option<u8>,
}

impl FnAbi {
    fn ret_class(&self) -> RegClass {
        self.result.map(class_of_abi).unwrap_or(RegClass::I64)
    }
}

struct ModuleCtx {
    abi: WasmAbi,
    alloc_fn_idx: u32,
    arena_mark_idx: u32,
    arena_reset_idx: u32,
    fn_indices: HashMap<String, u32>,
    fn_abis: HashMap<String, FnAbi>,
    import_indices: HashMap<String, u32>,
    import_abis: HashMap<String, FnAbi>,
    structs: StructTable,
}

fn math_import_spec(fn_name: &str) -> Option<(&'static str, &'static [u8], u8)> {
    match fn_name {
        "f_sin" => Some(("arca_sin", &[VAL_F64], VAL_F64)),
        "f_cos" => Some(("arca_cos", &[VAL_F64], VAL_F64)),
        "f_tan" => Some(("arca_tan", &[VAL_F64], VAL_F64)),
        "f_asin" => Some(("arca_asin", &[VAL_F64], VAL_F64)),
        "f_acos" => Some(("arca_acos", &[VAL_F64], VAL_F64)),
        "f_atan2" => Some(("arca_atan2", &[VAL_F64, VAL_F64], VAL_F64)),
        "f_pow" => Some(("arca_pow", &[VAL_F64, VAL_F64], VAL_F64)),
        "f_exp" => Some(("arca_exp", &[VAL_F64], VAL_F64)),
        "f_log" => Some(("arca_log", &[VAL_F64], VAL_F64)),
        _ => None,
    }
}

fn intrinsic_ret_class(fn_name: &str) -> Option<RegClass> {
    match fn_name {
        "f_sqrt" | "f_abs" | "f_floor" | "f_ceil" | "f_round" | "f_min" | "f_max"
        | "f_clamp" | "f_sin" | "f_cos" | "f_tan" | "f_asin" | "f_acos" | "f_atan2" | "f_pow" | "f_exp" | "f_log"
        | "to_f64" | "__arca_i64_to_f64"
        | "arca_mem_load_f32" | "arca_mem_load_f64" => Some(RegClass::F64),
        "to_i64" | "__arca_f64_to_i64"
        | "arca_alloc" | "arca_arena_mark" | "arca_mem_heap_ptr"
        | "arca_mem_load_i32" | "arca_mem_load_u32" | "arca_mem_load_u8"
        | "arca_f32_bits" => Some(RegClass::I64),
        _ => None,
    }
}

/// Emit a complete standalone HTML page with base64-inlined `.wasm` + `wasm_runtime.js`.
pub fn build_html_bundle(title: &str, wasm_bytes: &[u8], exported_fns: &[String]) -> String {
    let b64 = encode_base64(wasm_bytes);
    let safe_title = title.replace('<', "&lt;").replace('>', "&gt;");
    let has_main = exported_fns.iter().any(|f| f == "main");
    let auto_run = if has_main {
        "const ret = mod.exports.main(); log('exit=' + ret);"
    } else {
        "log('Loaded exports: ' + Object.keys(mod.exports).join(', '));"
    };
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<title>{safe_title}</title>
<style>
  body {{ background: #0f0f12; color: #f4f4f6; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; padding: 24px; }}
  pre {{ background: #16161a; border: 1px solid #2a2a33; border-radius: 10px; padding: 16px; min-height: 180px; white-space: pre-wrap; }}
</style>
</head>
<body>
<h3>{safe_title} (Arca WASM)</h3>
<pre id="out"></pre>
<script>
const outEl = document.getElementById('out');
const log = (s) => {{ outEl.textContent += s + '\n'; }};
{WASM_RUNTIME_JS}
(async () => {{
  const b64 = "{b64}";
  const bin = Uint8Array.from(atob(b64), c => c.charCodeAt(0));
  const mod = await loadArcaWasm(bin, {{ onPrint: (s) => outEl.textContent += s }});
  {auto_run}
}})().catch(err => log('ERROR: ' + err));
</script>
</body>
</html>
"#
    )
}

pub fn encode_base64(data: &[u8]) -> String {
    const ALPHA: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let t = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHA[((t >> 18) & 63) as usize] as char);
        out.push(ALPHA[((t >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { ALPHA[((t >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { ALPHA[(t & 63) as usize] as char } else { '=' });
    }
    out
}

/// Backward-compatible entry point compiling an `AirModule` without HIR metadata.
pub fn emit_wasm_module(module: &AirModule, abi: WasmAbi, title: &str) -> Result<WasmOutput, String> {
    emit_wasm_module_with_hir(module, None, abi, title)
}

/// Compile an `AirModule` (plus optional `HirProgram` for struct offsets & `extern fn` imports)
/// directly to a valid binary `.wasm` module + JS loader + HTML bundle.
pub fn emit_wasm_module_with_hir(
    module: &AirModule,
    hir: Option<&HirProgram>,
    abi: WasmAbi,
    title: &str,
) -> Result<WasmOutput, String> {
    let mut sigs: Vec<FuncSig> = Vec::new();
    let mut sig_map: HashMap<FuncSig, u32> = HashMap::new();
    let mut add_sig = |sig: FuncSig| -> u32 {
        if let Some(&idx) = sig_map.get(&sig) {
            return idx;
        }
        let idx = sigs.len() as u32;
        sig_map.insert(sig.clone(), idx);
        sigs.push(sig);
        idx
    };

    let sorted_fns: BTreeMap<String, &AirFunction> =
        module.functions.iter().map(|(k, v)| (k.clone(), v)).collect();

    // Collect referenced external/math calls so imports stay minimal.
    let mut used_calls: BTreeSet<String> = BTreeSet::new();
    for func in sorted_fns.values() {
        for bb in &func.blocks {
            for instr in &bb.instructions {
                if let AirInstruction::Call { fn_name, .. } = instr {
                    used_calls.insert(fn_name.clone());
                }
            }
        }
    }

    let mut import_sec = Vec::new();
    let mut import_entries: Vec<(&str, String, u32)> = Vec::new();
    let mut import_indices: HashMap<String, u32> = HashMap::new();
    let mut import_abis: HashMap<String, FnAbi> = HashMap::new();

    match abi {
        WasmAbi::Js => {
            let s_pi = add_sig(FuncSig { params: vec![VAL_I64], results: vec![] });
            let s_ps = add_sig(FuncSig { params: vec![VAL_I32], results: vec![] });
            let s_tm = add_sig(FuncSig { params: vec![], results: vec![VAL_I64] });
            import_entries.push(("env", "arca_print_int".into(), s_pi));
            import_entries.push(("env", "arca_print_str".into(), s_ps));
            import_entries.push(("env", "arca_time_ms".into(), s_tm));

            // On-demand math imports (only emitted if referenced).
            for cname in &used_calls {
                if let Some((sym, params, ret)) = math_import_spec(cname) {
                    let sidx = add_sig(FuncSig { params: params.to_vec(), results: vec![ret] });
                    let fidx = import_entries.len() as u32;
                    import_entries.push(("env", sym.into(), sidx));
                    import_indices.insert(cname.clone(), fidx);
                    import_abis.insert(
                        cname.clone(),
                        FnAbi { params: params.to_vec(), result: Some(ret) },
                    );
                }
            }

            // On-demand user `extern fn` imports from HIR (for functions with no Arca body).
            if let Some(hir) = hir {
                let mut exts: Vec<_> = hir.externs.iter().collect();
                exts.sort_by(|a, b| a.name.cmp(&b.name));
                for ext in exts {
                    if sorted_fns.contains_key(&ext.name)
                        || import_indices.contains_key(&ext.name)
                        || intrinsic_ret_class(&ext.name).is_some()
                        || is_memory_or_arena_intrinsic(&ext.name)
                        || !used_calls.contains(&ext.name)
                    {
                        continue;
                    }
                    let params: Vec<u8> = ext
                        .params
                        .iter()
                        .map(|p| abi_valtype_of_ann(&p.type_ann).unwrap_or(VAL_I64))
                        .collect();
                    let result = ext.return_type.as_ref().and_then(abi_valtype_of_ann);
                    let results = result.into_iter().collect();
                    let sidx = add_sig(FuncSig { params: params.clone(), results });
                    let fidx = import_entries.len() as u32;
                    import_entries.push(("env", ext.name.clone(), sidx));
                    import_indices.insert(ext.name.clone(), fidx);
                    import_abis.insert(ext.name.clone(), FnAbi { params, result });
                }
            }
        }
        WasmAbi::Wasi => {
            let s_fdw = add_sig(FuncSig {
                params: vec![VAL_I32, VAL_I32, VAL_I32, VAL_I32],
                results: vec![VAL_I32],
            });
            import_entries.push(("wasi_snapshot_preview1", "fd_write".into(), s_fdw));
        }
    }

    write_uleb128(&mut import_sec, import_entries.len() as u64);
    for (mod_name, field_name, sidx) in &import_entries {
        write_str(&mut import_sec, mod_name);
        write_str(&mut import_sec, field_name);
        import_sec.push(0x00); // func import
        write_uleb128(&mut import_sec, *sidx as u64);
    }
    let num_imports = import_entries.len() as u32;

    let mut fn_type_indices: Vec<u32> = Vec::new();
    // Built-in runtime helpers:
    //   +0: arca_alloc(size: i32) -> i32  (auto-growing bump allocator)
    //   +1: arca_arena_mark() -> i32
    //   +2: arca_arena_reset(mark: i32) -> ()
    let alloc_sig = add_sig(FuncSig { params: vec![VAL_I32], results: vec![VAL_I32] });
    let mark_sig = add_sig(FuncSig { params: vec![], results: vec![VAL_I32] });
    let reset_sig = add_sig(FuncSig { params: vec![VAL_I32], results: vec![] });

    let alloc_fn_idx = num_imports;
    let arena_mark_idx = num_imports + 1;
    let arena_reset_idx = num_imports + 2;
    fn_type_indices.push(alloc_sig);
    fn_type_indices.push(mark_sig);
    fn_type_indices.push(reset_sig);

    let mut fn_indices: HashMap<String, u32> = HashMap::new();
    let mut fn_abis: HashMap<String, FnAbi> = HashMap::new();
    let user_base = num_imports + 3;
    for (i, (name, func)) in sorted_fns.iter().enumerate() {
        let fidx = user_base + i as u32;
        fn_indices.insert(name.clone(), fidx);
        let params: Vec<u8> = func
            .params
            .iter()
            .map(|(_, ty)| abi_valtype_of_type(ty).unwrap_or(VAL_I64))
            .collect();
        let result = abi_valtype_of_type(&func.return_type);
        let results: Vec<u8> = result.into_iter().collect();
        let sidx = add_sig(FuncSig { params: params.clone(), results });
        fn_type_indices.push(sidx);
        fn_abis.insert(name.clone(), FnAbi { params, result });
    }

    // Optional WASI `_start() -> ()` wrapper calling `main`
    let wasi_start_idx = if abi == WasmAbi::Wasi && fn_indices.contains_key("main") {
        let s_start = add_sig(FuncSig { params: vec![], results: vec![] });
        let idx = num_imports + fn_type_indices.len() as u32;
        fn_type_indices.push(s_start);
        Some(idx)
    } else {
        None
    };

    // Intern string literals starting at offset 64 (leaving bytes 0..63 for scratch IOVs)
    let mut data = DataInterner::new(64);
    for func in sorted_fns.values() {
        for bb in &func.blocks {
            for instr in &bb.instructions {
                intern_instr_strings(instr, &mut data);
            }
            if let AirTerminator::Ret(Some(AirValue::ConstString(s))) = &bb.terminator {
                data.intern(s);
            }
        }
    }
    let heap_start = data.end_offset().max(1024);

    let mctx = ModuleCtx {
        abi,
        alloc_fn_idx,
        arena_mark_idx,
        arena_reset_idx,
        fn_indices,
        fn_abis,
        import_indices,
        import_abis,
        structs: StructTable::from_hir(hir),
    };

    // Build Code Section
    let mut code_sec = Vec::new();
    write_uleb128(&mut code_sec, fn_type_indices.len() as u64);

    // Body 0: auto-growing `arca_alloc(size: i32) -> i32`
    write_fn_body(&mut code_sec, emit_arca_alloc_body());
    // Body 1: `arca_arena_mark() -> i32`
    write_fn_body(&mut code_sec, vec![0x00, 0x23, 0x00, 0x0B]);
    // Body 2: `arca_arena_reset(mark: i32) -> ()`
    write_fn_body(&mut code_sec, vec![0x00, 0x20, 0x00, 0x24, 0x00, 0x0B]);

    // User function bodies
    for (name, func) in &sorted_fns {
        let fabi = mctx.fn_abis[name].clone();
        let body = compile_air_function(func, &fabi, &mctx, &mut data);
        write_fn_body(&mut code_sec, body);
    }

    // WASI `_start` wrapper
    if wasi_start_idx.is_some() {
        let mut body = vec![0x00]; // 0 locals
        let main_idx = mctx.fn_indices["main"];
        body.push(0x10);
        write_uleb128(&mut body, main_idx as u64);
        if mctx.fn_abis["main"].result.is_some() {
            body.push(0x1A); // drop
        }
        body.push(0x0B);
        write_fn_body(&mut code_sec, body);
    }

    // Type Section
    let mut type_sec = Vec::new();
    write_uleb128(&mut type_sec, sigs.len() as u64);
    for sig in &sigs {
        type_sec.push(0x60);
        write_uleb128(&mut type_sec, sig.params.len() as u64);
        type_sec.extend_from_slice(&sig.params);
        write_uleb128(&mut type_sec, sig.results.len() as u64);
        type_sec.extend_from_slice(&sig.results);
    }

    // Function Section
    let mut func_sec = Vec::new();
    write_uleb128(&mut func_sec, fn_type_indices.len() as u64);
    for sidx in &fn_type_indices {
        write_uleb128(&mut func_sec, *sidx as u64);
    }

    // Memory Section (initial 4 pages = 256 KB, grows dynamically via memory.grow)
    let mut mem_sec = Vec::new();
    write_uleb128(&mut mem_sec, 1);
    mem_sec.push(0x00);
    write_uleb128(&mut mem_sec, 4);

    // Global Section (global 0: mutable i32 bump heap pointer)
    let mut glob_sec = Vec::new();
    write_uleb128(&mut glob_sec, 1);
    glob_sec.push(VAL_I32);
    glob_sec.push(0x01); // mutable
    glob_sec.push(0x41);
    write_sleb128(&mut glob_sec, heap_start as i64);
    glob_sec.push(0x0B);

    // Export Section
    let mut exported_fns = Vec::new();
    let mut exports: Vec<(String, u8, u32)> = vec![
        ("memory".to_string(), 0x02, 0),
        ("arca_alloc".to_string(), 0x00, alloc_fn_idx),
        ("arca_arena_mark".to_string(), 0x00, arena_mark_idx),
        ("arca_arena_reset".to_string(), 0x00, arena_reset_idx),
    ];
    for name in sorted_fns.keys() {
        let export_name = name.replace('.', "_");
        exports.push((export_name.clone(), 0x00, mctx.fn_indices[name]));
        exported_fns.push(export_name);
    }
    if let Some(sidx) = wasi_start_idx {
        exports.push(("_start".to_string(), 0x00, sidx));
    }
    let mut exp_sec = Vec::new();
    write_uleb128(&mut exp_sec, exports.len() as u64);
    for (ename, kind, idx) in &exports {
        write_str(&mut exp_sec, ename);
        exp_sec.push(*kind);
        write_uleb128(&mut exp_sec, *idx as u64);
    }

    // Data Section (string constants)
    let mut data_sec = Vec::new();
    if !data.bytes.is_empty() {
        write_uleb128(&mut data_sec, 1);
        data_sec.push(0x00);
        data_sec.push(0x41);
        write_sleb128(&mut data_sec, data.base_offset as i64);
        data_sec.push(0x0B);
        write_uleb128(&mut data_sec, data.bytes.len() as u64);
        data_sec.extend_from_slice(&data.bytes);
    }

    // Assemble final `.wasm` binary
    let mut wasm = vec![0x00, b'a', b's', b'm', 0x01, 0x00, 0x00, 0x00];
    write_section(&mut wasm, 1, &type_sec);
    write_section(&mut wasm, 2, &import_sec);
    write_section(&mut wasm, 3, &func_sec);
    write_section(&mut wasm, 5, &mem_sec);
    write_section(&mut wasm, 6, &glob_sec);
    write_section(&mut wasm, 7, &exp_sec);
    write_section(&mut wasm, 10, &code_sec);
    write_section(&mut wasm, 11, &data_sec);

    let html_bundle = build_html_bundle(title, &wasm, &exported_fns);
    Ok(WasmOutput {
        wasm_bytes: wasm,
        js_loader: WASM_RUNTIME_JS.to_string(),
        html_bundle,
        exported_fns,
    })
}

fn write_fn_body(code_sec: &mut Vec<u8>, body: Vec<u8>) {
    write_uleb128(code_sec, body.len() as u64);
    code_sec.extend_from_slice(&body);
}

/// Auto-growing 8-byte-aligned bump allocator body:
///   ptr = (global.get 0 + 7) & -8
///   end = ptr + size
///   cur = memory.size << 16
///   if end >_u cur { pages = ((end - cur) + 65535) >>_u 16; if memory.grow(pages) == -1 { unreachable } }
///   global.set 0 end
///   return ptr
fn emit_arca_alloc_body() -> Vec<u8> {
    let mut b = Vec::new();
    // 3 i32 locals: 1=ptr, 2=end, 3=cur_bytes
    write_uleb128(&mut b, 1);
    write_uleb128(&mut b, 3);
    b.push(VAL_I32);

    // ptr = (global.get 0 + 7) & -8
    b.extend_from_slice(&[0x23, 0x00, 0x41, 0x07, 0x6A, 0x41, 0x78, 0x71, 0x22, 0x01]);
    // end = ptr + size (local 0)
    b.extend_from_slice(&[0x20, 0x00, 0x6A, 0x22, 0x02]);
    // cur_bytes = memory.size(0) << 16
    b.extend_from_slice(&[0x3F, 0x00, 0x41, 0x10, 0x74, 0x22, 0x03]);
    // if (end >_u cur_bytes)
    b.extend_from_slice(&[0x4B, 0x04, 0x40]);
    // pages = ((end - cur_bytes) + 65535) >>_u 16
    b.extend_from_slice(&[0x20, 0x02, 0x20, 0x03, 0x6B]);
    b.push(0x41); write_sleb128(&mut b, 65535); b.push(0x6A);
    b.extend_from_slice(&[0x41, 0x10, 0x76]);
    // if (memory.grow(pages) == -1) unreachable
    b.extend_from_slice(&[0x40, 0x00, 0x41, 0x7F, 0x46, 0x04, 0x40, 0x00, 0x0B]);
    b.push(0x0B); // end if
    // global.set 0 = end
    b.extend_from_slice(&[0x20, 0x02, 0x24, 0x00]);
    // return ptr
    b.extend_from_slice(&[0x20, 0x01, 0x0B]);
    b
}

fn is_memory_or_arena_intrinsic(name: &str) -> bool {
    matches!(
        name,
        "arca_alloc"
            | "arca_arena_mark"
            | "arca_arena_reset"
            | "arca_mem_heap_ptr"
            | "arca_mem_store_f32"
            | "arca_mem_load_f32"
            | "arca_mem_store_f64"
            | "arca_mem_load_f64"
            | "arca_mem_store_i32"
            | "arca_mem_load_i32"
            | "arca_mem_store_u32"
            | "arca_mem_load_u32"
            | "arca_mem_store_u8"
            | "arca_mem_load_u8"
            | "arca_mem_zero"
            | "arca_mem_copy"
            | "arca_f32_bits"
    )
}

fn intern_val_str(val: &AirValue, data: &mut DataInterner) {
    if let AirValue::ConstString(s) = val {
        data.intern(s);
    }
}

fn intern_instr_strings(instr: &AirInstruction, data: &mut DataInterner) {
    match instr {
        AirInstruction::Store { val, .. } | AirInstruction::FieldStore { val, .. } => {
            intern_val_str(val, data);
        }
        AirInstruction::Binary { left, right, .. } => {
            intern_val_str(left, data);
            intern_val_str(right, data);
        }
        AirInstruction::Call { args, .. } => {
            for a in args {
                intern_val_str(a, data);
            }
        }
        AirInstruction::StructInit { fields, .. } => {
            for (_, v) in fields {
                intern_val_str(v, data);
            }
        }
        _ => {}
    }
}

struct FnTypeInfo {
    reg_class: HashMap<RegisterId, RegClass>,
    slot_class: HashMap<RegisterId, RegClass>,
    reg_struct: HashMap<RegisterId, String>,
    slot_struct: HashMap<RegisterId, String>,
    str_regs: HashSet<RegisterId>,
    /// `Alloca` targets stored directly in WASM locals (zero heap leak, register speed).
    local_slots: HashSet<RegisterId>,
}

impl FnTypeInfo {
    fn val_class(&self, val: &AirValue) -> RegClass {
        match val {
            AirValue::ConstFloat(_) => RegClass::F64,
            AirValue::Register(r) => self.reg_class.get(r).copied().unwrap_or(RegClass::I64),
            _ => RegClass::I64,
        }
    }
}

fn infer_fn_types(func: &AirFunction, mctx: &ModuleCtx) -> FnTypeInfo {
    let mut info = FnTypeInfo {
        reg_class: HashMap::new(),
        slot_class: HashMap::new(),
        reg_struct: HashMap::new(),
        slot_struct: HashMap::new(),
        str_regs: HashSet::new(),
        local_slots: HashSet::new(),
    };

    // Any `Alloca` whose address is taken via `Ref` stays in linear memory; all others become fast locals!
    let mut addr_taken: HashSet<RegisterId> = HashSet::new();
    for bb in &func.blocks {
        for instr in &bb.instructions {
            if let AirInstruction::Ref { source, .. } = instr {
                addr_taken.insert(*source);
            }
        }
    }

    for (i, (_, pty)) in func.params.iter().enumerate() {
        if let Some(&preg) = func.param_registers.get(i) {
            info.reg_class.insert(preg, reg_class_of_type(pty));
            if matches!(pty, Type::Primitive(PrimitiveType::String)) {
                info.str_regs.insert(preg);
            }
            if let Type::Struct { name, .. } = pty {
                if !name.is_empty() {
                    info.reg_struct.insert(preg, name.clone());
                }
            }
        }
    }

    for bb in &func.blocks {
        for instr in &bb.instructions {
            if let AirInstruction::Alloca { target, ty } = instr {
                if !addr_taken.contains(target) {
                    info.local_slots.insert(*target);
                }
                let c = reg_class_of_type(ty);
                if c == RegClass::F64 {
                    info.slot_class.insert(*target, RegClass::F64);
                }
                if matches!(ty, Type::Primitive(PrimitiveType::String)) {
                    info.str_regs.insert(*target);
                }
                if let Type::Struct { name, .. } = ty {
                    if !name.is_empty() {
                        info.slot_struct.insert(*target, name.clone());
                    }
                }
            }
        }
    }

    // Fixed-point propagation for floats, strings, and struct names across blocks.
    for _ in 0..4 {
        let mut changed = false;
        for bb in &func.blocks {
            for instr in &bb.instructions {
                match instr {
                    AirInstruction::Store { ptr, val } => {
                        if matches!(val, AirValue::ConstFloat(_))
                            || info.val_class(val) == RegClass::F64
                        {
                            if info.slot_class.insert(*ptr, RegClass::F64) != Some(RegClass::F64) {
                                changed = true;
                            }
                        }
                        if matches!(val, AirValue::ConstString(_))
                            || matches!(val, AirValue::Register(r) if info.str_regs.contains(r))
                        {
                            changed |= info.str_regs.insert(*ptr);
                        }
                        if let AirValue::Register(r) = val {
                            if let Some(sn) = info.reg_struct.get(r).cloned() {
                                if info.slot_struct.insert(*ptr, sn.clone()).as_deref() != Some(&sn) {
                                    changed = true;
                                }
                            }
                        }
                    }
                    AirInstruction::Load { target, ptr, ty } => {
                        if reg_class_of_type(ty) == RegClass::F64
                            || info.slot_class.get(ptr) == Some(&RegClass::F64)
                        {
                            if info.reg_class.insert(*target, RegClass::F64) != Some(RegClass::F64) {
                                changed = true;
                            }
                        }
                        if info.str_regs.contains(ptr) {
                            changed |= info.str_regs.insert(*target);
                        }
                        if let Some(sn) = info.slot_struct.get(ptr).cloned() {
                            if info.reg_struct.insert(*target, sn.clone()).as_deref() != Some(&sn) {
                                changed = true;
                            }
                        }
                    }
                    AirInstruction::Binary { target, op, left, right } => {
                        let is_cmp = matches!(
                            op,
                            BinaryOp::Equal
                                | BinaryOp::NotEqual
                                | BinaryOp::Less
                                | BinaryOp::Greater
                                | BinaryOp::LessEqual
                                | BinaryOp::GreaterEqual
                        );
                        if !is_cmp
                            && (info.val_class(left) == RegClass::F64
                                || info.val_class(right) == RegClass::F64)
                        {
                            if info.reg_class.insert(*target, RegClass::F64) != Some(RegClass::F64) {
                                changed = true;
                            }
                        }
                    }
                    AirInstruction::StructInit { target, struct_name, .. } => {
                        if !struct_name.is_empty()
                            && info.reg_struct.insert(*target, struct_name.clone()).as_deref()
                                != Some(struct_name.as_str())
                        {
                            changed = true;
                        }
                    }
                    AirInstruction::FieldLoad { target, object, field } => {
                        let sname = info.reg_struct.get(object).map(|s| s.as_str());
                        if let Some(fi) = mctx.structs.field(sname, field) {
                            if fi.class == RegClass::F64
                                && info.reg_class.insert(*target, RegClass::F64)
                                    != Some(RegClass::F64)
                            {
                                changed = true;
                            }
                            if let Some(ns) = &fi.nested_struct {
                                if info.reg_struct.insert(*target, ns.clone()).as_deref()
                                    != Some(ns.as_str())
                                {
                                    changed = true;
                                }
                            }
                        }
                    }
                    AirInstruction::Call { target: Some(t), fn_name, .. } => {
                        let rc = intrinsic_ret_class(fn_name)
                            .or_else(|| mctx.import_abis.get(fn_name).map(|a| a.ret_class()))
                            .or_else(|| mctx.fn_abis.get(fn_name).map(|a| a.ret_class()));
                        if rc == Some(RegClass::F64)
                            && info.reg_class.insert(*t, RegClass::F64) != Some(RegClass::F64)
                        {
                            changed = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        if !changed {
            break;
        }
    }
    // Keep promoted local slot registers typed to match their slot class.
    for &slot in &info.local_slots {
        let sc = info.slot_class.get(&slot).copied().unwrap_or(RegClass::I64);
        info.reg_class.insert(slot, sc);
        if let Some(sn) = info.slot_struct.get(&slot).cloned() {
            info.reg_struct.insert(slot, sn);
        }
    }
    info
}

fn collect_all_regs(func: &AirFunction) -> Vec<RegisterId> {
    let mut regs = Vec::new();
    let mut seen: HashSet<RegisterId> = HashSet::new();
    for &pr in &func.param_registers {
        seen.insert(pr);
    }
    let mut touch = |r: RegisterId| {
        if seen.insert(r) {
            regs.push(r);
        }
    };
    for bb in &func.blocks {
        for instr in &bb.instructions {
            match instr {
                AirInstruction::Alloca { target, .. }
                | AirInstruction::Load { target, .. }
                | AirInstruction::Binary { target, .. }
                | AirInstruction::StructInit { target, .. }
                | AirInstruction::FieldLoad { target, .. }
                | AirInstruction::Ref { target, .. }
                | AirInstruction::Deref { target, .. }
                | AirInstruction::Cast { target, .. } => touch(*target),
                AirInstruction::Call { target: Some(t), .. }
                | AirInstruction::IndirectCall { target: Some(t), .. } => touch(*t),
                _ => {}
            }
            match instr {
                AirInstruction::Load { ptr, .. } => touch(*ptr),
                AirInstruction::Store { ptr, val } => {
                    touch(*ptr);
                    if let AirValue::Register(r) = val { touch(*r); }
                }
                AirInstruction::Binary { left, right, .. } => {
                    if let AirValue::Register(r) = left { touch(*r); }
                    if let AirValue::Register(r) = right { touch(*r); }
                }
                AirInstruction::FieldLoad { object, .. } => touch(*object),
                AirInstruction::FieldStore { object, val, .. } => {
                    touch(*object);
                    if let AirValue::Register(r) = val { touch(*r); }
                }
                AirInstruction::Call { args, .. } => {
                    for a in args {
                        if let AirValue::Register(r) = a { touch(*r); }
                    }
                }
                AirInstruction::StructInit { fields, .. } => {
                    for (_, v) in fields {
                        if let AirValue::Register(r) = v { touch(*r); }
                    }
                }
                _ => {}
            }
        }
        match &bb.terminator {
            AirTerminator::CondBr { cond: AirValue::Register(r), .. }
            | AirTerminator::Ret(Some(AirValue::Register(r))) => touch(*r),
            _ => {}
        }
    }
    regs
}

fn emit_val_as(
    out: &mut Vec<u8>,
    val: &AirValue,
    target: RegClass,
    reg_map: &HashMap<RegisterId, u32>,
    tinfo: &FnTypeInfo,
    data: &mut DataInterner,
) {
    match (val, target) {
        (AirValue::ConstInt(n), RegClass::I64) => {
            out.push(0x42);
            write_sleb128(out, *n);
        }
        (AirValue::ConstInt(n), RegClass::F64) => {
            out.push(0x44);
            out.extend_from_slice(&(*n as f64).to_le_bytes());
        }
        (AirValue::ConstBool(b), RegClass::I64) => {
            out.push(0x42);
            write_sleb128(out, if *b { 1 } else { 0 });
        }
        (AirValue::ConstBool(b), RegClass::F64) => {
            out.push(0x44);
            out.extend_from_slice(&(if *b { 1.0f64 } else { 0.0f64 }).to_le_bytes());
        }
        (AirValue::ConstFloat(f), RegClass::F64) => {
            out.push(0x44);
            out.extend_from_slice(&f.to_le_bytes());
        }
        (AirValue::ConstFloat(f), RegClass::I64) => {
            out.push(0x42);
            write_sleb128(out, *f as i64);
        }
        (AirValue::ConstString(s), RegClass::I64) => {
            let off = data.intern(s);
            out.push(0x42);
            write_sleb128(out, off as i64);
        }
        (AirValue::Register(r), dst) => {
            let lidx = reg_map.get(r).copied().unwrap_or(0);
            let src = tinfo.reg_class.get(r).copied().unwrap_or(RegClass::I64);
            out.push(0x20);
            write_uleb128(out, lidx as u64);
            match (src, dst) {
                (RegClass::I64, RegClass::F64) => out.push(0xB9), // f64.convert_i64_s
                (RegClass::F64, RegClass::I64) => out.push(0xB0), // i64.trunc_f64_s
                _ => {}
            }
        }
        (_, RegClass::F64) => {
            out.push(0x44);
            out.extend_from_slice(&0.0f64.to_le_bytes());
        }
        (_, RegClass::I64) => {
            out.push(0x42);
            write_sleb128(out, 0);
        }
    }
}

fn emit_convert_to_abi(out: &mut Vec<u8>, src: RegClass, dst_abi: u8) {
    match (src, dst_abi) {
        (RegClass::I64, VAL_I32) => out.push(0xA7), // i32.wrap_i64
        (RegClass::I64, VAL_F64) => out.push(0xB9), // f64.convert_i64_s
        (RegClass::I64, VAL_F32) => {
            out.push(0xB9); // f64.convert_i64_s
            out.push(0xB6); // f32.demote_f64
        }
        (RegClass::F64, VAL_F32) => out.push(0xB6), // f32.demote_f64
        (RegClass::F64, VAL_I64) => out.push(0xB0), // i64.trunc_f64_s
        (RegClass::F64, VAL_I32) => {
            out.push(0xB0); // i64.trunc_f64_s
            out.push(0xA7); // i32.wrap_i64
        }
        _ => {}
    }
}

fn emit_convert_from_abi(out: &mut Vec<u8>, src_abi: u8) -> RegClass {
    match src_abi {
        VAL_I32 => {
            out.push(0xAC); // i64.extend_i32_s
            RegClass::I64
        }
        VAL_F32 => {
            out.push(0xBB); // f64.promote_f32
            RegClass::F64
        }
        VAL_F64 => RegClass::F64,
        _ => RegClass::I64,
    }
}

fn emit_binary_i64(out: &mut Vec<u8>, op: BinaryOp) {
    match op {
        BinaryOp::Add => out.push(0x7C),
        BinaryOp::Sub => out.push(0x7D),
        BinaryOp::Mul => out.push(0x7E),
        BinaryOp::Div => out.push(0x7F),
        BinaryOp::Rem => out.push(0x81),
        BinaryOp::BitAnd | BinaryOp::And => out.push(0x83),
        BinaryOp::BitOr | BinaryOp::Or => out.push(0x84),
        BinaryOp::BitXor => out.push(0x85),
        BinaryOp::Shl => out.push(0x86),
        BinaryOp::Shr => out.push(0x87),
        BinaryOp::Equal => out.extend_from_slice(&[0x51, 0xAD]),
        BinaryOp::NotEqual => out.extend_from_slice(&[0x52, 0xAD]),
        BinaryOp::Less => out.extend_from_slice(&[0x53, 0xAD]),
        BinaryOp::Greater => out.extend_from_slice(&[0x55, 0xAD]),
        BinaryOp::LessEqual => out.extend_from_slice(&[0x57, 0xAD]),
        BinaryOp::GreaterEqual => out.extend_from_slice(&[0x59, 0xAD]),
    }
}

fn emit_binary_f64(out: &mut Vec<u8>, op: BinaryOp) {
    match op {
        BinaryOp::Add => out.push(0xA0),
        BinaryOp::Sub => out.push(0xA1),
        BinaryOp::Mul => out.push(0xA2),
        BinaryOp::Div => out.push(0xA3),
        BinaryOp::Equal => out.extend_from_slice(&[0x61, 0xAD]),
        BinaryOp::NotEqual => out.extend_from_slice(&[0x62, 0xAD]),
        BinaryOp::Less => out.extend_from_slice(&[0x63, 0xAD]),
        BinaryOp::Greater => out.extend_from_slice(&[0x64, 0xAD]),
        BinaryOp::LessEqual => out.extend_from_slice(&[0x65, 0xAD]),
        BinaryOp::GreaterEqual => out.extend_from_slice(&[0x66, 0xAD]),
        _ => {
            // Unsupported float op (e.g. bitwise): drop rhs/lhs and push 0.0
            out.extend_from_slice(&[0x1A, 0x1A, 0x44, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
    }
}

fn compile_air_function(
    func: &AirFunction,
    fabi: &FnAbi,
    mctx: &ModuleCtx,
    data: &mut DataInterner,
) -> Vec<u8> {
    let tinfo = infer_fn_types(func, mctx);
    let non_param_regs = collect_all_regs(func);

    let mut reg_map: HashMap<RegisterId, u32> = HashMap::new();
    let mut i64_locals: Vec<RegisterId> = Vec::new();
    let mut f64_locals: Vec<RegisterId> = Vec::new();
    let mut promoted_params: Vec<(u32, u8, u32)> = Vec::new(); // (param_idx, param_abi, canonical_local)

    // Map params first. Params with `i32`/`f32` ABI get promoted into canonical `i64`/`f64` locals.
    let mut next_local = fabi.params.len() as u32;
    let mut extra_i64_params = 0u32;
    let mut extra_f64_params = 0u32;
    let mut promoted_slots: Vec<(u32, u8, RegClass)> = Vec::new();

    for (i, &pabi) in fabi.params.iter().enumerate() {
        if let Some(&preg) = func.param_registers.get(i) {
            if pabi == VAL_I32 {
                promoted_slots.push((i as u32, pabi, RegClass::I64));
                reg_map.insert(preg, u32::MAX); // patched below
                extra_i64_params += 1;
            } else if pabi == VAL_F32 {
                promoted_slots.push((i as u32, pabi, RegClass::F64));
                reg_map.insert(preg, u32::MAX);
                extra_f64_params += 1;
            } else {
                reg_map.insert(preg, i as u32);
            }
        }
    }

    for r in non_param_regs {
        if tinfo.reg_class.get(&r) == Some(&RegClass::F64) {
            f64_locals.push(r);
        } else {
            i64_locals.push(r);
        }
    }

    let i64_start = next_local;
    for r in &i64_locals {
        reg_map.insert(*r, next_local);
        next_local += 1;
    }
    let promo_i64_start = next_local;
    next_local += extra_i64_params;

    let f64_start = next_local;
    for r in &f64_locals {
        reg_map.insert(*r, next_local);
        next_local += 1;
    }
    let promo_f64_start = next_local;
    next_local += extra_f64_params;

    let bb_local = next_local;

    let mut p_i = 0u32;
    let mut p_f = 0u32;
    for (param_idx, pabi, cls) in promoted_slots {
        let canon = match cls {
            RegClass::I64 => {
                let l = promo_i64_start + p_i;
                p_i += 1;
                l
            }
            RegClass::F64 => {
                let l = promo_f64_start + p_f;
                p_f += 1;
                l
            }
        };
        if let Some(&preg) = func.param_registers.get(param_idx as usize) {
            reg_map.insert(preg, canon);
        }
        promoted_params.push((param_idx, pabi, canon));
    }
    let _ = (i64_start, f64_start);

    let total_i64 = i64_locals.len() as u32 + extra_i64_params;
    let total_f64 = f64_locals.len() as u32 + extra_f64_params;

    let mut body = Vec::new();
    let mut decl_groups = Vec::new();
    if total_i64 > 0 {
        decl_groups.push((total_i64, VAL_I64));
    }
    if total_f64 > 0 {
        decl_groups.push((total_f64, VAL_F64));
    }
    decl_groups.push((1, VAL_I32)); // bb_local
    write_uleb128(&mut body, decl_groups.len() as u64);
    for (count, vt) in decl_groups {
        write_uleb128(&mut body, count as u64);
        body.push(vt);
    }

    // Promote any i32/f32 ABI params to canonical i64/f64 locals.
    for (param_idx, pabi, canon) in promoted_params {
        body.push(0x20);
        write_uleb128(&mut body, param_idx as u64);
        let _ = emit_convert_from_abi(&mut body, pabi);
        body.push(0x21);
        write_uleb128(&mut body, canon as u64);
    }

    // Initialize bb = entry block index (0)
    body.push(0x41);
    write_sleb128(&mut body, 0);
    body.push(0x21);
    write_uleb128(&mut body, bb_local as u64);

    // Allocate linear memory only for address-taken `Alloca` slots; scalar/handle slots live in WASM locals!
    for bb in &func.blocks {
        for instr in &bb.instructions {
            if let AirInstruction::Alloca { target, .. } = instr {
                if tinfo.local_slots.contains(target) {
                    continue;
                }
                body.push(0x41);
                write_sleb128(&mut body, 8);
                body.push(0x10);
                write_uleb128(&mut body, mctx.alloc_fn_idx as u64);
                body.push(0xAD); // i64.extend_i32_u
                body.push(0x21);
                write_uleb128(&mut body, reg_map[target] as u64);
            }
        }
    }

    let mut id_to_idx: HashMap<u32, i64> = HashMap::new();
    for (idx, bb) in func.blocks.iter().enumerate() {
        id_to_idx.insert(bb.id.0, idx as i64);
    }

    // (loop $dispatch ...)
    body.push(0x03);
    body.push(0x40);

    for (bidx, bb) in func.blocks.iter().enumerate() {
        body.push(0x20);
        write_uleb128(&mut body, bb_local as u64);
        body.push(0x41);
        write_sleb128(&mut body, bidx as i64);
        body.push(0x46); // i32.eq
        body.push(0x04);
        body.push(0x40); // if (void)

        for instr in &bb.instructions {
            emit_instruction(instr, &mut body, &reg_map, &tinfo, mctx, data);
        }

        // Terminator
        match &bb.terminator {
            AirTerminator::Br(dst) => {
                let target_idx = id_to_idx.get(&dst.0).copied().unwrap_or(0);
                body.push(0x41);
                write_sleb128(&mut body, target_idx);
                body.push(0x21);
                write_uleb128(&mut body, bb_local as u64);
                body.push(0x0C);
                write_uleb128(&mut body, 1);
            }
            AirTerminator::CondBr { cond, then_block, else_block } => {
                let t_idx = id_to_idx.get(&then_block.0).copied().unwrap_or(0);
                let e_idx = id_to_idx.get(&else_block.0).copied().unwrap_or(0);
                body.push(0x41);
                write_sleb128(&mut body, t_idx);
                body.push(0x41);
                write_sleb128(&mut body, e_idx);
                emit_val_as(&mut body, cond, RegClass::I64, &reg_map, &tinfo, data);
                body.push(0xA7); // i32.wrap_i64
                body.push(0x1B); // select
                body.push(0x21);
                write_uleb128(&mut body, bb_local as u64);
                body.push(0x0C);
                write_uleb128(&mut body, 1);
            }
            AirTerminator::Ret(opt_val) => {
                if let Some(ret_abi) = fabi.result {
                    let cls = class_of_abi(ret_abi);
                    if let Some(v) = opt_val {
                        emit_val_as(&mut body, v, cls, &reg_map, &tinfo, data);
                        emit_convert_to_abi(&mut body, cls, ret_abi);
                    } else {
                        emit_zero_abi(&mut body, ret_abi);
                    }
                }
                body.push(0x0F); // return
            }
            AirTerminator::Unreachable => body.push(0x00),
        }

        body.push(0x0B); // end if
    }

    body.push(0x0B); // end loop
    if let Some(ret_abi) = fabi.result {
        emit_zero_abi(&mut body, ret_abi);
    }
    body.push(0x0B); // end func
    body
}

fn emit_zero_abi(out: &mut Vec<u8>, vt: u8) {
    match vt {
        VAL_I32 => out.extend_from_slice(&[0x41, 0x00]),
        VAL_F32 => out.extend_from_slice(&[0x43, 0, 0, 0, 0]),
        VAL_F64 => out.extend_from_slice(&[0x44, 0, 0, 0, 0, 0, 0, 0, 0]),
        _ => out.extend_from_slice(&[0x42, 0x00]),
    }
}

fn emit_instruction(
    instr: &AirInstruction,
    body: &mut Vec<u8>,
    reg_map: &HashMap<RegisterId, u32>,
    tinfo: &FnTypeInfo,
    mctx: &ModuleCtx,
    data: &mut DataInterner,
) {
    match instr {
        AirInstruction::Alloca { .. } => {}
        AirInstruction::Load { target, ptr, .. } => {
            let cls = tinfo.reg_class.get(target).copied().unwrap_or(RegClass::I64);
            let slot_cls = tinfo.slot_class.get(ptr).copied().unwrap_or(RegClass::I64);
            if tinfo.local_slots.contains(ptr) {
                body.push(0x20);
                write_uleb128(body, reg_map[ptr] as u64);
                if slot_cls == RegClass::F64 && cls == RegClass::I64 {
                    body.push(0xB0);
                } else if slot_cls == RegClass::I64 && cls == RegClass::F64 {
                    body.push(0xB9);
                }
                body.push(0x21);
                write_uleb128(body, reg_map[target] as u64);
                return;
            }
            let load_cls = if cls == RegClass::F64 || slot_cls == RegClass::F64 {
                RegClass::F64
            } else {
                RegClass::I64
            };
            body.push(0x20);
            write_uleb128(body, reg_map[ptr] as u64);
            body.push(0xA7);
            match load_cls {
                RegClass::F64 => body.extend_from_slice(&[0x2B, 0x03, 0x00]), // f64.load align=8
                RegClass::I64 => body.extend_from_slice(&[0x29, 0x03, 0x00]), // i64.load align=8
            }
            if load_cls == RegClass::F64 && cls == RegClass::I64 {
                body.push(0xB0);
            } else if load_cls == RegClass::I64 && cls == RegClass::F64 {
                body.push(0xB9);
            }
            body.push(0x21);
            write_uleb128(body, reg_map[target] as u64);
        }
        AirInstruction::Store { ptr, val } => {
            let slot_cls = tinfo.slot_class.get(ptr).copied().unwrap_or(RegClass::I64);
            if tinfo.local_slots.contains(ptr) {
                emit_val_as(body, val, slot_cls, reg_map, tinfo, data);
                body.push(0x21);
                write_uleb128(body, reg_map[ptr] as u64);
                return;
            }
            body.push(0x20);
            write_uleb128(body, reg_map[ptr] as u64);
            body.push(0xA7);
            emit_val_as(body, val, slot_cls, reg_map, tinfo, data);
            match slot_cls {
                RegClass::F64 => body.extend_from_slice(&[0x39, 0x03, 0x00]), // f64.store align=8
                RegClass::I64 => body.extend_from_slice(&[0x37, 0x03, 0x00]), // i64.store align=8
            }
        }
        AirInstruction::Binary { target, op, left, right } => {
            let use_f64 = tinfo.val_class(left) == RegClass::F64
                || tinfo.val_class(right) == RegClass::F64
                || tinfo.reg_class.get(target) == Some(&RegClass::F64);
            let cls = if use_f64 { RegClass::F64 } else { RegClass::I64 };
            emit_val_as(body, left, cls, reg_map, tinfo, data);
            emit_val_as(body, right, cls, reg_map, tinfo, data);
            match cls {
                RegClass::F64 => emit_binary_f64(body, *op),
                RegClass::I64 => emit_binary_i64(body, *op),
            }
            body.push(0x21);
            write_uleb128(body, reg_map[target] as u64);
        }
        AirInstruction::StructInit { target, struct_name, fields } => {
            let sz = mctx
                .structs
                .sizes
                .get(struct_name)
                .copied()
                .unwrap_or_else(|| (fields.len().max(1) as u32) * 8);
            body.push(0x41);
            write_sleb128(body, sz as i64);
            body.push(0x10);
            write_uleb128(body, mctx.alloc_fn_idx as u64);
            body.push(0xAD);
            body.push(0x21);
            write_uleb128(body, reg_map[target] as u64);
            let sn_opt = (!struct_name.is_empty()).then_some(struct_name.as_str());
            for (fi, (fname, fval)) in fields.iter().enumerate() {
                let (offset, fcls) = if let Some(info) = mctx.structs.field(sn_opt, fname) {
                    (info.offset, info.class)
                } else {
                    ((fi as u32) * 8, tinfo.val_class(fval))
                };
                body.push(0x20);
                write_uleb128(body, reg_map[target] as u64);
                body.push(0xA7);
                emit_val_as(body, fval, fcls, reg_map, tinfo, data);
                match fcls {
                    RegClass::F64 => body.extend_from_slice(&[0x39, 0x03]),
                    RegClass::I64 => body.extend_from_slice(&[0x37, 0x03]),
                }
                write_uleb128(body, offset as u64);
            }
        }
        AirInstruction::FieldLoad { target, object, field } => {
            let sn_opt = tinfo.reg_struct.get(object).map(|s| s.as_str());
            let (offset, fcls) = if let Some(info) = mctx.structs.field(sn_opt, field) {
                (info.offset, info.class)
            } else {
                (0, tinfo.reg_class.get(target).copied().unwrap_or(RegClass::I64))
            };
            body.push(0x20);
            write_uleb128(body, reg_map[object] as u64);
            body.push(0xA7);
            match fcls {
                RegClass::F64 => body.extend_from_slice(&[0x2B, 0x03]),
                RegClass::I64 => body.extend_from_slice(&[0x29, 0x03]),
            }
            write_uleb128(body, offset as u64);
            let tcls = tinfo.reg_class.get(target).copied().unwrap_or(RegClass::I64);
            if fcls == RegClass::F64 && tcls == RegClass::I64 {
                body.push(0xB0);
            } else if fcls == RegClass::I64 && tcls == RegClass::F64 {
                body.push(0xB9);
            }
            body.push(0x21);
            write_uleb128(body, reg_map[target] as u64);
        }
        AirInstruction::FieldStore { object, field, val } => {
            let sn_opt = tinfo.reg_struct.get(object).map(|s| s.as_str());
            let (offset, fcls) = if let Some(info) = mctx.structs.field(sn_opt, field) {
                (info.offset, info.class)
            } else {
                (0, tinfo.val_class(val))
            };
            body.push(0x20);
            write_uleb128(body, reg_map[object] as u64);
            body.push(0xA7);
            emit_val_as(body, val, fcls, reg_map, tinfo, data);
            match fcls {
                RegClass::F64 => body.extend_from_slice(&[0x39, 0x03]),
                RegClass::I64 => body.extend_from_slice(&[0x37, 0x03]),
            }
            write_uleb128(body, offset as u64);
        }
        AirInstruction::Call { target, fn_name, args } => {
            emit_call(target, fn_name, args, body, reg_map, tinfo, mctx, data);
        }
        _ => {}
    }
}

fn emit_call(
    target: &Option<RegisterId>,
    fn_name: &str,
    args: &[AirValue],
    body: &mut Vec<u8>,
    reg_map: &HashMap<RegisterId, u32>,
    tinfo: &FnTypeInfo,
    mctx: &ModuleCtx,
    data: &mut DataInterner,
) {
    // 1. Print helpers
    if fn_name == "println" || fn_name == "print" || fn_name == "arca_print_int" || fn_name == "arca_print_string" {
        if mctx.abi == WasmAbi::Js {
            if let Some(a0) = args.first() {
                let is_str = matches!(a0, AirValue::ConstString(_))
                    || matches!(a0, AirValue::Register(r) if tinfo.str_regs.contains(r))
                    || fn_name == "arca_print_string";
                if is_str {
                    emit_val_as(body, a0, RegClass::I64, reg_map, tinfo, data);
                    body.push(0xA7);
                    body.push(0x10);
                    write_uleb128(body, 1); // env.arca_print_str
                } else {
                    emit_val_as(body, a0, RegClass::I64, reg_map, tinfo, data);
                    body.push(0x10);
                    write_uleb128(body, 0); // env.arca_print_int
                }
            }
        } else if let Some(AirValue::ConstString(s)) = args.first() {
            let off = data.intern(s);
            body.push(0x41); write_sleb128(body, 0);
            body.push(0x41); write_sleb128(body, off as i64);
            body.extend_from_slice(&[0x36, 0x02, 0x00]);
            body.push(0x41); write_sleb128(body, 4);
            body.push(0x41); write_sleb128(body, s.len() as i64);
            body.extend_from_slice(&[0x36, 0x02, 0x00]);
            body.extend_from_slice(&[0x41, 0x01, 0x41, 0x00, 0x41, 0x01, 0x41, 0x08, 0x10, 0x00, 0x1A]);
        }
        store_zero_if_target(body, target, reg_map, tinfo);
        return;
    }

    // 2. Inline WASM math & conversion intrinsics (zero JS call overhead)
    if emit_inline_math_intrinsic(fn_name, args, target, body, reg_map, tinfo, data) {
        return;
    }

    // 3. Inline arena & zero-copy linear memory intrinsics
    if emit_memory_intrinsic(fn_name, args, target, body, reg_map, tinfo, mctx, data) {
        return;
    }

    // 4. Imported host / math `extern fn`
    if let Some(&imp_idx) = mctx.import_indices.get(fn_name) {
        let iabi = &mctx.import_abis[fn_name];
        emit_typed_call(imp_idx, iabi, args, target, body, reg_map, tinfo, data);
        return;
    }

    // 5. User-defined Arca function
    if let Some(&callee_idx) = mctx.fn_indices.get(fn_name) {
        let cabi = &mctx.fn_abis[fn_name];
        emit_typed_call(callee_idx, cabi, args, target, body, reg_map, tinfo, data);
        return;
    }

    store_zero_if_target(body, target, reg_map, tinfo);
}

fn emit_typed_call(
    callee_idx: u32,
    cabi: &FnAbi,
    args: &[AirValue],
    target: &Option<RegisterId>,
    body: &mut Vec<u8>,
    reg_map: &HashMap<RegisterId, u32>,
    tinfo: &FnTypeInfo,
    data: &mut DataInterner,
) {
    for (i, &pabi) in cabi.params.iter().enumerate() {
        let cls = class_of_abi(pabi);
        if let Some(a) = args.get(i) {
            emit_val_as(body, a, cls, reg_map, tinfo, data);
        } else {
            emit_zero_abi(body, if cls == RegClass::F64 { VAL_F64 } else { VAL_I64 });
        }
        emit_convert_to_abi(body, cls, pabi);
    }
    body.push(0x10);
    write_uleb128(body, callee_idx as u64);
    match (target, cabi.result) {
        (Some(t), Some(ret_abi)) => {
            let got = emit_convert_from_abi(body, ret_abi);
            let want = tinfo.reg_class.get(t).copied().unwrap_or(RegClass::I64);
            if got == RegClass::F64 && want == RegClass::I64 {
                body.push(0xB0);
            } else if got == RegClass::I64 && want == RegClass::F64 {
                body.push(0xB9);
            }
            body.push(0x21);
            write_uleb128(body, reg_map[t] as u64);
        }
        (Some(t), None) => {
            store_zero_if_target(body, &Some(*t), reg_map, tinfo);
        }
        (None, Some(_)) => body.push(0x1A), // drop
        (None, None) => {}
    }
}

fn store_zero_if_target(
    body: &mut Vec<u8>,
    target: &Option<RegisterId>,
    reg_map: &HashMap<RegisterId, u32>,
    tinfo: &FnTypeInfo,
) {
    if let Some(t) = target {
        let cls = tinfo.reg_class.get(t).copied().unwrap_or(RegClass::I64);
        if cls == RegClass::F64 {
            body.extend_from_slice(&[0x44, 0, 0, 0, 0, 0, 0, 0, 0]);
        } else {
            body.extend_from_slice(&[0x42, 0x00]);
        }
        body.push(0x21);
        write_uleb128(body, reg_map[t] as u64);
    }
}

fn store_result(
    body: &mut Vec<u8>,
    produced: RegClass,
    target: &Option<RegisterId>,
    reg_map: &HashMap<RegisterId, u32>,
    tinfo: &FnTypeInfo,
) {
    if let Some(t) = target {
        let want = tinfo.reg_class.get(t).copied().unwrap_or(RegClass::I64);
        if produced == RegClass::F64 && want == RegClass::I64 {
            body.push(0xB0);
        } else if produced == RegClass::I64 && want == RegClass::F64 {
            body.push(0xB9);
        }
        body.push(0x21);
        write_uleb128(body, reg_map[t] as u64);
    } else {
        body.push(0x1A);
    }
}

fn emit_inline_math_intrinsic(
    fn_name: &str,
    args: &[AirValue],
    target: &Option<RegisterId>,
    body: &mut Vec<u8>,
    reg_map: &HashMap<RegisterId, u32>,
    tinfo: &FnTypeInfo,
    data: &mut DataInterner,
) -> bool {
    let unary_op = match fn_name {
        "f_sqrt" => Some(0x9F),
        "f_abs" => Some(0x99),
        "f_ceil" => Some(0x9B),
        "f_floor" => Some(0x9C),
        "f_round" => Some(0x9E),
        _ => None,
    };
    if let Some(op) = unary_op {
        if let Some(a0) = args.first() {
            emit_val_as(body, a0, RegClass::F64, reg_map, tinfo, data);
        } else {
            emit_zero_abi(body, VAL_F64);
        }
        body.push(op);
        store_result(body, RegClass::F64, target, reg_map, tinfo);
        return true;
    }
    let binary_op = match fn_name {
        "f_min" => Some(0xA4),
        "f_max" => Some(0xA5),
        _ => None,
    };
    if let Some(op) = binary_op {
        for i in 0..2 {
            if let Some(a) = args.get(i) {
                emit_val_as(body, a, RegClass::F64, reg_map, tinfo, data);
            } else {
                emit_zero_abi(body, VAL_F64);
            }
        }
        body.push(op);
        store_result(body, RegClass::F64, target, reg_map, tinfo);
        return true;
    }
    match fn_name {
        "f_clamp" => {
            for i in 0..2 {
                if let Some(a) = args.get(i) {
                    emit_val_as(body, a, RegClass::F64, reg_map, tinfo, data);
                } else {
                    emit_zero_abi(body, VAL_F64);
                }
            }
            body.push(0xA5); // f64.max(x, lo)
            if let Some(a2) = args.get(2) {
                emit_val_as(body, a2, RegClass::F64, reg_map, tinfo, data);
            } else {
                emit_zero_abi(body, VAL_F64);
            }
            body.push(0xA4); // f64.min(..., hi)
            store_result(body, RegClass::F64, target, reg_map, tinfo);
            true
        }
        "to_f64" | "__arca_i64_to_f64" => {
            if let Some(a0) = args.first() {
                emit_val_as(body, a0, RegClass::F64, reg_map, tinfo, data);
            } else {
                emit_zero_abi(body, VAL_F64);
            }
            store_result(body, RegClass::F64, target, reg_map, tinfo);
            true
        }
        "to_i64" | "__arca_f64_to_i64" => {
            if let Some(a0) = args.first() {
                emit_val_as(body, a0, RegClass::I64, reg_map, tinfo, data);
            } else {
                emit_zero_abi(body, VAL_I64);
            }
            store_result(body, RegClass::I64, target, reg_map, tinfo);
            true
        }
        "arca_f32_bits" => {
            if let Some(a0) = args.first() {
                emit_val_as(body, a0, RegClass::F64, reg_map, tinfo, data);
            } else {
                emit_zero_abi(body, VAL_F64);
            }
            body.extend_from_slice(&[0xB6, 0xBC, 0xAD]); // f32.demote_f64, i32.reinterpret_f32, i64.extend_i32_u
            store_result(body, RegClass::I64, target, reg_map, tinfo);
            true
        }
        _ => false,
    }
}

fn emit_memory_intrinsic(
    fn_name: &str,
    args: &[AirValue],
    target: &Option<RegisterId>,
    body: &mut Vec<u8>,
    reg_map: &HashMap<RegisterId, u32>,
    tinfo: &FnTypeInfo,
    mctx: &ModuleCtx,
    data: &mut DataInterner,
) -> bool {
    let push_addr = |body: &mut Vec<u8>, idx: usize, data: &mut DataInterner| {
        if let Some(a) = args.get(idx) {
            emit_val_as(body, a, RegClass::I64, reg_map, tinfo, data);
        } else {
            body.extend_from_slice(&[0x42, 0x00]);
        }
        body.push(0xA7); // i32.wrap_i64
    };
    match fn_name {
        "arca_alloc" => {
            push_addr(body, 0, data);
            body.push(0x10);
            write_uleb128(body, mctx.alloc_fn_idx as u64);
            body.push(0xAD); // i64.extend_i32_u
            store_result(body, RegClass::I64, target, reg_map, tinfo);
        }
        "arca_arena_mark" | "arca_mem_heap_ptr" => {
            body.push(0x10);
            write_uleb128(body, mctx.arena_mark_idx as u64);
            body.push(0xAD); // i64.extend_i32_u
            store_result(body, RegClass::I64, target, reg_map, tinfo);
        }
        "arca_arena_reset" => {
            push_addr(body, 0, data);
            body.push(0x10);
            write_uleb128(body, mctx.arena_reset_idx as u64);
            store_zero_if_target(body, target, reg_map, tinfo);
        }
        "arca_mem_store_f32" => {
            push_addr(body, 0, data);
            if let Some(v) = args.get(1) {
                emit_val_as(body, v, RegClass::F64, reg_map, tinfo, data);
            } else {
                emit_zero_abi(body, VAL_F64);
            }
            body.extend_from_slice(&[0xB6, 0x38, 0x02, 0x00]); // f32.demote_f64, f32.store align=4
            store_zero_if_target(body, target, reg_map, tinfo);
        }
        "arca_mem_load_f32" => {
            push_addr(body, 0, data);
            body.extend_from_slice(&[0x2A, 0x02, 0x00, 0xBB]); // f32.load align=4, f64.promote_f32
            store_result(body, RegClass::F64, target, reg_map, tinfo);
        }
        "arca_mem_store_f64" => {
            push_addr(body, 0, data);
            if let Some(v) = args.get(1) {
                emit_val_as(body, v, RegClass::F64, reg_map, tinfo, data);
            } else {
                emit_zero_abi(body, VAL_F64);
            }
            body.extend_from_slice(&[0x39, 0x03, 0x00]); // f64.store align=8
            store_zero_if_target(body, target, reg_map, tinfo);
        }
        "arca_mem_load_f64" => {
            push_addr(body, 0, data);
            body.extend_from_slice(&[0x2B, 0x03, 0x00]); // f64.load align=8
            store_result(body, RegClass::F64, target, reg_map, tinfo);
        }
        "arca_mem_store_i32" | "arca_mem_store_u32" => {
            push_addr(body, 0, data);
            if let Some(v) = args.get(1) {
                emit_val_as(body, v, RegClass::I64, reg_map, tinfo, data);
            } else {
                body.extend_from_slice(&[0x42, 0x00]);
            }
            body.extend_from_slice(&[0xA7, 0x36, 0x02, 0x00]); // i32.wrap_i64, i32.store align=4
            store_zero_if_target(body, target, reg_map, tinfo);
        }
        "arca_mem_load_i32" => {
            push_addr(body, 0, data);
            body.extend_from_slice(&[0x28, 0x02, 0x00, 0xAC]); // i32.load align=4, i64.extend_i32_s
            store_result(body, RegClass::I64, target, reg_map, tinfo);
        }
        "arca_mem_load_u32" => {
            push_addr(body, 0, data);
            body.extend_from_slice(&[0x28, 0x02, 0x00, 0xAD]); // i32.load align=4, i64.extend_i32_u
            store_result(body, RegClass::I64, target, reg_map, tinfo);
        }
        "arca_mem_store_u8" => {
            push_addr(body, 0, data);
            if let Some(v) = args.get(1) {
                emit_val_as(body, v, RegClass::I64, reg_map, tinfo, data);
            } else {
                body.extend_from_slice(&[0x42, 0x00]);
            }
            body.extend_from_slice(&[0xA7, 0x3A, 0x00, 0x00]); // i32.wrap_i64, i32.store8
            store_zero_if_target(body, target, reg_map, tinfo);
        }
        "arca_mem_load_u8" => {
            push_addr(body, 0, data);
            body.extend_from_slice(&[0x2D, 0x00, 0x00, 0xAD]); // i32.load8_u, i64.extend_i32_u
            store_result(body, RegClass::I64, target, reg_map, tinfo);
        }
        "arca_mem_zero" => {
            push_addr(body, 0, data);
            body.extend_from_slice(&[0x41, 0x00]); // fill byte = 0
            push_addr(body, 1, data);
            body.extend_from_slice(&[0xFC, 0x0B, 0x00]); // memory.fill 0
            store_zero_if_target(body, target, reg_map, tinfo);
        }
        "arca_mem_copy" => {
            push_addr(body, 0, data);
            push_addr(body, 1, data);
            push_addr(body, 2, data);
            body.extend_from_slice(&[0xFC, 0x0A, 0x00, 0x00]); // memory.copy 0 0
            store_zero_if_target(body, target, reg_map, tinfo);
        }
        _ => return false,
    }
    true
}
