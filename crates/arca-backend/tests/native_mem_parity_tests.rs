use arca_backend::{emit_wasm_module_with_hir, BackendKind, CodeGenerator, TargetArch, WasmAbi};

fn lower_air(src: &str) -> (arca_hir::HirProgram, arca_air::AirModule) {
    let mut parser = arca_parser::Parser::new(arca_lexer::Lexer::new(src));
    let program = parser.parse_program();
    assert!(parser.diagnostics().is_empty(), "parse errors: {:?}", parser.diagnostics());
    let hir = arca_hir::Lowerer::new().lower_program(&program);
    let air = arca_air::AirBuilder::new().build_module(&hir);
    (hir, air)
}

const PARITY_SRC: &str = r#"
fn test_mem_and_trig() -> i64 {
    let m0 = arca_arena_mark()
    let p = arca_alloc(64)
    arca_mem_zero(p, 64)
    arca_mem_store_f32(p, 3.25)
    arca_mem_store_f64(p + 8, 6.5)
    arca_mem_store_i32(p + 16, -42)
    arca_mem_store_u32(p + 20, 0x33444341)
    arca_mem_store_u8(p + 24, 250)

    let q = arca_alloc(64)
    arca_mem_copy(q, p, 32)

    let f1 = arca_mem_load_f32(q)
    let f2 = arca_mem_load_f64(q + 8)
    let i1 = arca_mem_load_i32(q + 16)
    let u1 = arca_mem_load_u32(q + 20)
    let b1 = arca_mem_load_u8(q + 24)
    let bits = arca_f32_bits(1.0)
    let a = f_acos(0.0) + f_asin(1.0)

    arca_arena_reset(m0)
    let leak = arca_mem_heap_ptr() - m0

    if leak != 0 { return 1 }
    if to_i64(f1 * 4.0) != 13 { return 2 }
    if to_i64(f2 * 2.0) != 13 { return 3 }
    if i1 != -42 { return 4 }
    if u1 != 0x33444341 { return 5 }
    if b1 != 250 { return 6 }
    if bits != 0x3F800000 { return 7 }
    if to_i64(a * 100.0) != 314 { return 8 }
    return 0
}

fn main() -> i32 {
    return test_mem_and_trig()
}
"#;

#[test]
fn test_c99_linear_memory_and_trig_codegen() {
    let (hir, air) = lower_air(PARITY_SRC);
    let mut cg = CodeGenerator::new(BackendKind::C, TargetArch::C).with_hir(&hir);
    let c_code = cg.generate_c_from_air(&air);
    assert!(c_code.contains("arca_lin_alloc("), "missing arca_lin_alloc");
    assert!(c_code.contains("arca_lin_mark("), "missing arca_lin_mark");
    assert!(c_code.contains("arca_lin_reset("), "missing arca_lin_reset");
    assert!(c_code.contains("memcpy("), "missing inline memcpy for arca_mem_store/load");
    assert!(c_code.contains("memset("), "missing inline memset for arca_mem_zero");
    assert!(c_code.contains("arca_f32_bits("), "missing arca_f32_bits");
    assert!(c_code.contains("acos("), "missing acos");
    assert!(c_code.contains("asin("), "missing asin");
}

#[test]
fn test_cranelift_linear_memory_and_trig_object_emit() {
    let (hir, air) = lower_air(PARITY_SRC);
    let mut cg = CodeGenerator::new(BackendKind::Cranelift, TargetArch::Arm64).with_hir(&hir);
    let obj = cg.generate_cranelift_object(&air).expect("cranelift object emit failed");
    assert!(!obj.is_empty(), "empty cranelift object");
}

#[test]
fn test_wasm_asin_acos_emit() {
    let (hir, air) = lower_air(PARITY_SRC);
    let out = emit_wasm_module_with_hir(&air, Some(&hir), WasmAbi::Js, "parity")
        .expect("wasm emission failed");
    assert!(out.wasm_bytes.starts_with(b"\0asm\x01\0\0\0"), "bad wasm magic");
}
