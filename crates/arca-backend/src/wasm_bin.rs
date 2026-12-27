//! Pure-Rust Direct Zero-Dependency WebAssembly Binary (`.wasm`) Compiler.
//!
//! Emits valid Wasm 1.0 MVP binary modules directly from SSA `AirModule` —
//! ZERO external `wasm-ld`, `wat2wasm`, or Emscripten required.
//! Supports two ABI modes:
//! - `WasmAbi::Js` (`--target=wasm`): compact Arca JS runtime ABI (inspired by `GroundUpCoder/c-compiler`)
//! - `WasmAbi::Wasi` (`--target=wasi` / `wasm32-wasip1`): WASI Preview 1 (`fd_write`, `_start`)

use arca_air::{AirFunction, AirInstruction, AirModule, AirTerminator, AirValue, RegisterId};
use arca_ast::BinaryOp;
use arca_typechecker::{PrimitiveType, Type};
use std::collections::{BTreeMap, HashMap, HashSet};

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
const VAL_F64: u8 = 0x7C;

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

/// Emit a complete standalone HTML page with base64-inlined `.wasm` + `wasm_runtime.js`.
pub fn build_html_bundle(title: &str, wasm_bytes: &[u8], exported_fns: &[String]) -> String {
    let b64 = encode_base64(wasm_bytes);
    let safe_title = title.replace('<', "&lt;").replace('>', "&gt;");
    let has_main = exported_fns.iter().any(|f| f == "main");
    let auto_run = if has_main { "const ret = mod.exports.main(); log('exit=' + ret);" } else { "log('Loaded exports: ' + Object.keys(mod.exports).join(', '));" };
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

/// Compile an `AirModule` directly to a valid binary `.wasm` module + JS loader + HTML bundle.
pub fn emit_wasm_module(module: &AirModule, abi: WasmAbi, title: &str) -> Result<WasmOutput, String> {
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

    // Host import function indices come first!
    // JS ABI:
    //   0: env.arca_print_int(i64) -> ()
    //   1: env.arca_print_str(i32) -> ()
    //   2: env.arca_time_ms() -> i64
    // WASI ABI:
    //   0: wasi_snapshot_preview1.fd_write(i32, i32, i32, i32) -> i32
    let mut import_sec = Vec::new();
    let num_imports: u32 = match abi {
        WasmAbi::Js => {
            let s_pi = add_sig(FuncSig { params: vec![VAL_I64], results: vec![] });
            let s_ps = add_sig(FuncSig { params: vec![VAL_I32], results: vec![] });
            let s_tm = add_sig(FuncSig { params: vec![], results: vec![VAL_I64] });
            write_uleb128(&mut import_sec, 3);
            for (name, sidx) in [
                ("arca_print_int", s_pi),
                ("arca_print_str", s_ps),
                ("arca_time_ms", s_tm),
            ] {
                write_str(&mut import_sec, "env");
                write_str(&mut import_sec, name);
                import_sec.push(0x00); // func import
                write_uleb128(&mut import_sec, sidx as u64);
            }
            3
        }
        WasmAbi::Wasi => {
            let s_fdw = add_sig(FuncSig {
                params: vec![VAL_I32, VAL_I32, VAL_I32, VAL_I32],
                results: vec![VAL_I32],
            });
            write_uleb128(&mut import_sec, 1);
            write_str(&mut import_sec, "wasi_snapshot_preview1");
            write_str(&mut import_sec, "fd_write");
            import_sec.push(0x00);
            write_uleb128(&mut import_sec, s_fdw as u64);
            1
        }
    };

    // Deterministic function ordering
    let sorted_fns: BTreeMap<String, &AirFunction> =
        module.functions.iter().map(|(k, v)| (k.clone(), v)).collect();

    let mut fn_indices: HashMap<String, u32> = HashMap::new();
    let mut fn_type_indices: Vec<u32> = Vec::new();
    let mut fn_is_void: HashMap<String, bool> = HashMap::new();

    // Built-in runtime export: `arca_alloc(size: i32) -> i32` bump allocator using global 0!
    let alloc_sig_idx = add_sig(FuncSig { params: vec![VAL_I32], results: vec![VAL_I32] });
    let alloc_fn_idx = num_imports;
    fn_type_indices.push(alloc_sig_idx);

    let user_base = num_imports + 1;
    for (i, (name, func)) in sorted_fns.iter().enumerate() {
        let fidx = user_base + i as u32;
        fn_indices.insert(name.clone(), fidx);
        let is_void = matches!(func.return_type, Type::Primitive(PrimitiveType::Void));
        fn_is_void.insert(name.clone(), is_void);
        let params: Vec<u8> = func.params.iter().map(|_| VAL_I64).collect();
        let results: Vec<u8> = if is_void { vec![] } else { vec![VAL_I64] };
        let sidx = add_sig(FuncSig { params, results });
        fn_type_indices.push(sidx);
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

    // Build Code Section
    let mut code_sec = Vec::new();
    let total_bodies = fn_type_indices.len() as u64;
    write_uleb128(&mut code_sec, total_bodies);

    // Body 0: `arca_alloc(size: i32) -> i32`
    {
        let mut body = Vec::new();
        write_uleb128(&mut body, 1); // 1 local decl group
        write_uleb128(&mut body, 1);
        body.push(VAL_I32); // local 1 = ptr
        // ptr = (global.get 0 + 7) & ~7
        body.push(0x23); write_uleb128(&mut body, 0); // global.get 0
        body.push(0x41); write_sleb128(&mut body, 7);
        body.push(0x6A); // i32.add
        body.push(0x41); write_sleb128(&mut body, -8);
        body.push(0x71); // i32.and
        body.push(0x22); write_uleb128(&mut body, 1); // local.tee 1
        body.push(0x20); write_uleb128(&mut body, 0); // local.get 0 (size)
        body.push(0x6A); // i32.add
        body.push(0x24); write_uleb128(&mut body, 0); // global.set 0
        body.push(0x20); write_uleb128(&mut body, 1); // local.get 1
        body.push(0x0B); // end
        write_uleb128(&mut code_sec, body.len() as u64);
        code_sec.extend_from_slice(&body);
    }

    // User function bodies
    for (name, func) in &sorted_fns {
        let is_void = fn_is_void[name];
        let body = compile_air_function(func, is_void, abi, &fn_indices, &fn_is_void, alloc_fn_idx, &mut data);
        write_uleb128(&mut code_sec, body.len() as u64);
        code_sec.extend_from_slice(&body);
    }

    // WASI `_start` wrapper
    if wasi_start_idx.is_some() {
        let mut body = Vec::new();
        write_uleb128(&mut body, 0);
        let main_idx = fn_indices["main"];
        body.push(0x10); write_uleb128(&mut body, main_idx as u64);
        if !fn_is_void["main"] {
            body.push(0x1A); // drop
        }
        body.push(0x0B);
        write_uleb128(&mut code_sec, body.len() as u64);
        code_sec.extend_from_slice(&body);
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

    // Memory Section (initial 4 pages = 256 KB, grows dynamically)
    let mut mem_sec = Vec::new();
    write_uleb128(&mut mem_sec, 1);
    mem_sec.push(0x00);
    write_uleb128(&mut mem_sec, 4);

    // Global Section (global 0: mutable i32 bump heap pointer)
    let mut glob_sec = Vec::new();
    write_uleb128(&mut glob_sec, 1);
    glob_sec.push(VAL_I32);
    glob_sec.push(0x01); // mutable
    glob_sec.push(0x41); write_sleb128(&mut glob_sec, heap_start as i64);
    glob_sec.push(0x0B);

    // Export Section
    let mut exported_fns = Vec::new();
    let mut exports: Vec<(String, u8, u32)> = vec![
        ("memory".to_string(), 0x02, 0),
        ("arca_alloc".to_string(), 0x00, alloc_fn_idx),
    ];
    for name in sorted_fns.keys() {
        let export_name = name.replace('.', "_");
        exports.push((export_name.clone(), 0x00, fn_indices[name]));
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
        data_sec.push(0x00); // active segment, memory 0
        data_sec.push(0x41); write_sleb128(&mut data_sec, data.base_offset as i64);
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

fn intern_val_str(val: &AirValue, data: &mut DataInterner) {
    if let AirValue::ConstString(s) = val {
        data.intern(s);
    }
}

fn intern_instr_strings(instr: &AirInstruction, data: &mut DataInterner) {
    match instr {
        AirInstruction::Store { val, .. } => intern_val_str(val, data),
        AirInstruction::Binary { left, right, .. } => {
            intern_val_str(left, data);
            intern_val_str(right, data);
        }
        AirInstruction::Call { args, .. } => {
            for a in args { intern_val_str(a, data); }
        }
        AirInstruction::StructInit { fields, .. } => {
            for (_, v) in fields { intern_val_str(v, data); }
        }
        _ => {}
    }
}

fn collect_regs(func: &AirFunction) -> (HashMap<RegisterId, u32>, u32, u32) {
    let mut reg_map: HashMap<RegisterId, u32> = HashMap::new();
    let mut next: u32 = 0;
    for (_, _) in &func.params {
        next += 1;
    }
    let mut seen: HashSet<RegisterId> = HashSet::new();
    for (i, preg) in func.param_registers.iter().enumerate() {
        reg_map.insert(*preg, i as u32);
        seen.insert(*preg);
    }
    let mut touch = |r: RegisterId| {
        if seen.insert(r) {
            reg_map.insert(r, next);
            next += 1;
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
                | AirInstruction::Deref { target, .. } => touch(*target),
                AirInstruction::Call { target: Some(t), .. }
                | AirInstruction::IndirectCall { target: Some(t), .. } => touch(*t),
                _ => {}
            }
            for_each_reg_in_instr(instr, &mut touch);
        }
        match &bb.terminator {
            AirTerminator::CondBr { cond: AirValue::Register(r), .. }
            | AirTerminator::Ret(Some(AirValue::Register(r))) => touch(*r),
            _ => {}
        }
    }
    let bb_local = next;
    let tmp_f64 = next + 1;
    (reg_map, bb_local, tmp_f64)
}

fn for_each_reg_in_instr(instr: &AirInstruction, f: &mut impl FnMut(RegisterId)) {
    match instr {
        AirInstruction::Load { ptr, .. } => f(*ptr),
        AirInstruction::Store { ptr, val } => {
            f(*ptr);
            if let AirValue::Register(r) = val { f(*r); }
        }
        AirInstruction::Binary { left, right, .. } => {
            if let AirValue::Register(r) = left { f(*r); }
            if let AirValue::Register(r) = right { f(*r); }
        }
        AirInstruction::FieldLoad { object, .. } => f(*object),
        AirInstruction::FieldStore { object, val, .. } => {
            f(*object);
            if let AirValue::Register(r) = val { f(*r); }
        }
        AirInstruction::Call { args, .. } => {
            for a in args {
                if let AirValue::Register(r) = a { f(*r); }
            }
        }
        AirInstruction::StructInit { fields, .. } => {
            for (_, v) in fields {
                if let AirValue::Register(r) = v { f(*r); }
            }
        }
        _ => {}
    }
}

fn emit_val(
    out: &mut Vec<u8>,
    val: &AirValue,
    reg_map: &HashMap<RegisterId, u32>,
    data: &mut DataInterner,
) {
    match val {
        AirValue::ConstInt(n) => {
            out.push(0x42); write_sleb128(out, *n); // i64.const
        }
        AirValue::ConstBool(b) => {
            out.push(0x42); write_sleb128(out, if *b { 1 } else { 0 });
        }
        AirValue::ConstFloat(f) => {
            out.push(0x42); write_sleb128(out, f.to_bits() as i64);
        }
        AirValue::ConstString(s) => {
            let off = data.intern(s);
            out.push(0x42); write_sleb128(out, off as i64);
        }
        AirValue::Register(r) => {
            let lidx = reg_map.get(r).copied().unwrap_or(0);
            out.push(0x20); write_uleb128(out, lidx as u64); // local.get
        }
        _ => {
            out.push(0x42); write_sleb128(out, 0);
        }
    }
}

fn compile_air_function(
    func: &AirFunction,
    is_void: bool,
    abi: WasmAbi,
    fn_indices: &HashMap<String, u32>,
    fn_is_void: &HashMap<String, bool>,
    alloc_fn_idx: u32,
    data: &mut DataInterner,
) -> Vec<u8> {
    let (reg_map, bb_local, _tmp_f64) = collect_regs(func);
    let num_i64_locals = (bb_local as usize).saturating_sub(func.params.len());

    let mut body = Vec::new();
    // Local declarations: i64 registers + 1 i32 `$bb` + 1 f64 scratch
    write_uleb128(&mut body, 3);
    write_uleb128(&mut body, num_i64_locals as u64); body.push(VAL_I64);
    write_uleb128(&mut body, 1); body.push(VAL_I32); // bb_local
    write_uleb128(&mut body, 1); body.push(VAL_F64); // unused scratch

    // Initialize bb = entry block id (0)
    body.push(0x41); write_sleb128(&mut body, 0);
    body.push(0x21); write_uleb128(&mut body, bb_local as u64);

    // Track `Alloca` slot -> linear memory address via `arca_alloc(8)` or direct i64 local
    let mut alloca_ptrs: HashSet<RegisterId> = HashSet::new();
    for bb in &func.blocks {
        for instr in &bb.instructions {
            if let AirInstruction::Alloca { target, .. } = instr {
                alloca_ptrs.insert(*target);
                body.push(0x41); write_sleb128(&mut body, 8);
                body.push(0x10); write_uleb128(&mut body, alloc_fn_idx as u64);
                body.push(0xAD); // i64.extend_i32_u
                body.push(0x21); write_uleb128(&mut body, reg_map[target] as u64);
            }
        }
    }

    // Track string registers for `println` dispatch
    let mut str_regs: HashSet<RegisterId> = HashSet::new();
    for (i, (_, pty)) in func.params.iter().enumerate() {
        if matches!(pty, Type::Primitive(PrimitiveType::String)) {
            if let Some(preg) = func.param_registers.get(i) {
                str_regs.insert(*preg);
            }
        }
    }
    for bb in &func.blocks {
        for instr in &bb.instructions {
            if let AirInstruction::Store { ptr, val } = instr {
                if matches!(val, AirValue::ConstString(_))
                    || matches!(val, AirValue::Register(r) if str_regs.contains(r))
                {
                    str_regs.insert(*ptr);
                }
            }
            if let AirInstruction::Load { target, ptr, .. } = instr {
                if str_regs.contains(ptr) {
                    str_regs.insert(*target);
                }
            }
        }
    }

    // Build block id -> index mapping
    let mut id_to_idx: HashMap<u32, i64> = HashMap::new();
    for (idx, bb) in func.blocks.iter().enumerate() {
        id_to_idx.insert(bb.id.0, idx as i64);
    }

    // (loop $dispatch ... )
    body.push(0x03); body.push(0x40); // loop (void)

    for (bidx, bb) in func.blocks.iter().enumerate() {
        // if (i32.eq (local.get $bb) (i32.const bidx)) { ... }
        body.push(0x20); write_uleb128(&mut body, bb_local as u64);
        body.push(0x41); write_sleb128(&mut body, bidx as i64);
        body.push(0x46); // i32.eq
        body.push(0x04); body.push(0x40); // if (void)

        for instr in &bb.instructions {
            match instr {
                AirInstruction::Alloca { .. } => {}
                AirInstruction::Load { target, ptr, .. } => {
                    body.push(0x20); write_uleb128(&mut body, reg_map[ptr] as u64);
                    body.push(0xA7); // i32.wrap_i64
                    body.push(0x29); body.push(0x03); body.push(0x00); // i64.load align=8 offset=0
                    body.push(0x21); write_uleb128(&mut body, reg_map[target] as u64);
                }
                AirInstruction::Store { ptr, val } => {
                    body.push(0x20); write_uleb128(&mut body, reg_map[ptr] as u64);
                    body.push(0xA7); // i32.wrap_i64
                    emit_val(&mut body, val, &reg_map, data);
                    body.push(0x37); body.push(0x03); body.push(0x00); // i64.store align=8 offset=0
                }
                AirInstruction::Binary { target, op, left, right } => {
                    emit_val(&mut body, left, &reg_map, data);
                    emit_val(&mut body, right, &reg_map, data);
                    emit_binary_op(&mut body, *op);
                    body.push(0x21); write_uleb128(&mut body, reg_map[target] as u64);
                }
                AirInstruction::StructInit { target, fields, .. } => {
                    let sz = (fields.len().max(1) * 8) as i64;
                    body.push(0x41); write_sleb128(&mut body, sz);
                    body.push(0x10); write_uleb128(&mut body, alloc_fn_idx as u64);
                    body.push(0xAD);
                    body.push(0x21); write_uleb128(&mut body, reg_map[target] as u64);
                    for (fi, (_, fval)) in fields.iter().enumerate() {
                        body.push(0x20); write_uleb128(&mut body, reg_map[target] as u64);
                        body.push(0xA7);
                        emit_val(&mut body, fval, &reg_map, data);
                        body.push(0x37); body.push(0x03); write_uleb128(&mut body, (fi * 8) as u64);
                    }
                }
                AirInstruction::Call { target, fn_name, args } => {
                    if fn_name == "println" || fn_name == "print" || fn_name == "arca_print_int" || fn_name == "arca_print_string" {
                        if abi == WasmAbi::Js {
                            if let Some(a0) = args.first() {
                                let is_str = matches!(a0, AirValue::ConstString(_))
                                    || matches!(a0, AirValue::Register(r) if str_regs.contains(r))
                                    || fn_name == "arca_print_string";
                                if is_str {
                                    emit_val(&mut body, a0, &reg_map, data);
                                    body.push(0xA7); // i32.wrap_i64
                                    body.push(0x10); write_uleb128(&mut body, 1); // env.arca_print_str
                                } else {
                                    emit_val(&mut body, a0, &reg_map, data);
                                    body.push(0x10); write_uleb128(&mut body, 0); // env.arca_print_int
                                }
                            }
                        } else if let Some(a0) = args.first() {
                            // WASI stdout write for string literals via scratch iovec at 0..8
                            if let AirValue::ConstString(s) = a0 {
                                let off = data.intern(s);
                                body.push(0x41); write_sleb128(&mut body, 0);
                                body.push(0x41); write_sleb128(&mut body, off as i64);
                                body.push(0x36); body.push(0x02); body.push(0x00); // i32.store iov.buf
                                body.push(0x41); write_sleb128(&mut body, 4);
                                body.push(0x41); write_sleb128(&mut body, s.len() as i64);
                                body.push(0x36); body.push(0x02); body.push(0x00); // i32.store iov.len
                                body.push(0x41); write_sleb128(&mut body, 1); // fd = stdout
                                body.push(0x41); write_sleb128(&mut body, 0); // iovs = 0
                                body.push(0x41); write_sleb128(&mut body, 1); // iovs_len = 1
                                body.push(0x41); write_sleb128(&mut body, 8); // nwritten = 8
                                body.push(0x10); write_uleb128(&mut body, 0); // fd_write
                                body.push(0x1A); // drop errno
                            }
                        }
                        if let Some(t) = target {
                            body.push(0x42); write_sleb128(&mut body, 0);
                            body.push(0x21); write_uleb128(&mut body, reg_map[t] as u64);
                        }
                    } else if let Some(&callee_idx) = fn_indices.get(fn_name) {
                        for a in args {
                            emit_val(&mut body, a, &reg_map, data);
                        }
                        body.push(0x10); write_uleb128(&mut body, callee_idx as u64);
                        let callee_void = fn_is_void.get(fn_name).copied().unwrap_or(false);
                        if let Some(t) = target {
                            if callee_void {
                                body.push(0x42); write_sleb128(&mut body, 0);
                            }
                            body.push(0x21); write_uleb128(&mut body, reg_map[t] as u64);
                        } else if !callee_void {
                            body.push(0x1A); // drop unused return value
                        }
                    } else if let Some(t) = target {
                        body.push(0x42); write_sleb128(&mut body, 0);
                        body.push(0x21); write_uleb128(&mut body, reg_map[t] as u64);
                    }
                }
                _ => {}
            }
        }

        // Terminator
        match &bb.terminator {
            AirTerminator::Br(dst) => {
                let target_idx = id_to_idx.get(&dst.0).copied().unwrap_or(0);
                body.push(0x41); write_sleb128(&mut body, target_idx);
                body.push(0x21); write_uleb128(&mut body, bb_local as u64);
                body.push(0x0C); write_uleb128(&mut body, 1); // br $dispatch (depth: inside if -> loop)
            }
            AirTerminator::CondBr { cond, then_block, else_block } => {
                let t_idx = id_to_idx.get(&then_block.0).copied().unwrap_or(0);
                let e_idx = id_to_idx.get(&else_block.0).copied().unwrap_or(0);
                body.push(0x41); write_sleb128(&mut body, t_idx);
                body.push(0x41); write_sleb128(&mut body, e_idx);
                emit_val(&mut body, cond, &reg_map, data);
                body.push(0xA7); // i32.wrap_i64
                body.push(0x1B); // select (then if cond != 0 else else)
                body.push(0x21); write_uleb128(&mut body, bb_local as u64);
                body.push(0x0C); write_uleb128(&mut body, 1); // br $dispatch
            }
            AirTerminator::Ret(opt_val) => {
                if !is_void {
                    if let Some(v) = opt_val {
                        emit_val(&mut body, v, &reg_map, data);
                    } else {
                        body.push(0x42); write_sleb128(&mut body, 0);
                    }
                }
                body.push(0x0F); // return
            }
            AirTerminator::Unreachable => {
                body.push(0x00); // unreachable
            }
        }

        body.push(0x0B); // end if
    }

    body.push(0x0B); // end loop
    if !is_void {
        body.push(0x42); write_sleb128(&mut body, 0);
    }
    body.push(0x0B); // end func
    body
}

fn emit_binary_op(out: &mut Vec<u8>, op: BinaryOp) {
    match op {
        BinaryOp::Add => out.push(0x7C), // i64.add
        BinaryOp::Sub => out.push(0x7D), // i64.sub
        BinaryOp::Mul => out.push(0x7E), // i64.mul
        BinaryOp::Div => out.push(0x7F), // i64.div_s
        BinaryOp::Rem => out.push(0x81), // i64.rem_s
        BinaryOp::BitAnd | BinaryOp::And => out.push(0x83), // i64.and
        BinaryOp::BitOr | BinaryOp::Or => out.push(0x84),   // i64.or
        BinaryOp::BitXor => out.push(0x85), // i64.xor
        BinaryOp::Shl => out.push(0x86),    // i64.shl
        BinaryOp::Shr => out.push(0x87),    // i64.shr_s
        BinaryOp::Equal => { out.push(0x51); out.push(0xAD); }        // i64.eq + extend_i32_u
        BinaryOp::NotEqual => { out.push(0x52); out.push(0xAD); }     // i64.ne + extend_i32_u
        BinaryOp::Less => { out.push(0x53); out.push(0xAD); }         // i64.lt_s
        BinaryOp::Greater => { out.push(0x55); out.push(0xAD); }      // i64.gt_s
        BinaryOp::LessEqual => { out.push(0x57); out.push(0xAD); }    // i64.le_s
        BinaryOp::GreaterEqual => { out.push(0x59); out.push(0xAD); } // i64.ge_s
    }
}
