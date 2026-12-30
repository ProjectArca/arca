//! End-to-end regression tests for P0 compiler fixes and stdlib memory/buffer/string APIs:
//! 1. Top-level `const` true value semantics (`if x == MAX_HEAD`)
//! 2. Contextual `expr as Type` numeric/bool casts
//! 3. Statement-position `if/else` with mixed `i64` vs `void` branches (no E0210)
//! 4. Struct parameter value semantics parity across Cranelift and C99 (local & forwarded param)
//! 5. `std/alloc` scratch frame, `Arena`, `Pool`; `std/bytes` codecs/find/slice_str/`OwnedBuf`;
//!    `std/string` `eq_ignore_case`, `is_blank`, `strip_prefix`, `strip_suffix`, `pad_left`, `pad_right`, `own`/`release`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn arca_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_arca-cli"))
}

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

#[test]
fn test_p0_const_cast_if_struct_and_stdlib() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_p0_parity_fixes");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let src = r#"
import { scratch_begin, scratch_end, scratch_gen, Arena, Pool } from "std/alloc"
import { ByteBuf, OwnedBuf } from "std/bytes"
import { eq_ignore_case, is_blank, strip_prefix, strip_suffix, pad_left, pad_right, own, retain, release } from "std/string"

const MAX_REQ_HEAD: i64 = 65536
const GREETING = "hello"

struct Counter {
    val: i64
}

function mutate_inner(c: Counter) {
    c.val = 999
}

function mutate_outer(c: Counter) {
    c.val = 777
    mutate_inner(c)
}

function returns_i64(): i64 {
    return 42
}

function returns_void() {}

function test_stmt_if(flag: bool) {
    if flag {
        returns_i64()
    } else {
        returns_void()
    }
}

function check_stdlib(): i64 ! string {
    const g0 = scratch_gen()
    scratch_begin()
    const b = ByteBuf.new()
    b.write_u32_le(0x12345678)
    b.write_i64_le(-9876543210)
    b.write_i64_be(0x0102030405060708)
    b.write_str("GET /ok HTTP/1.1")
    b.seek(0)
    const u = b.read_u32_le()?
    const il = b.read_i64_le()?
    const ib = b.read_i64_be()?
    const pos = b.find(0, "/ok")
    const sl = own(b.slice_str(pos, pos + 3))
    b.clear()
    const empty_after = if b.is_empty() { 1 } else { 0 }
    b.free()
    scratch_end()
    const g1 = scratch_gen()
    const sl_ok = if sl == "/ok" { 1 } else { 0 }
    release(sl)

    const ob = OwnedBuf.with_capacity(64)
    ob.write_str("raii")
    const ob_len = ob.len()

    const arena = Arena.with_capacity(1024)
    const _dup = arena.strdup("arena-ok")
    const zp = arena.alloc_zero(32)
    arena.reset()
    arena.destroy()

    const pool = Pool.new(32)
    const pp = pool.alloc()
    pool.reset()
    pool.destroy()

    const s_own = own("keep")
    const s_ret = retain(s_own)
    release(s_ret)
    release(s_own)

    const ci = if eq_ignore_case("Content-Length", "content-length") { 1 } else { 0 }
    const bl = if is_blank("  \t\n") { 1 } else { 0 }
    const sp = strip_prefix("/api/v1", "/api")
    const ss = strip_suffix("app.arca", ".arca")
    const pl = pad_left("7", 3, "0")
    const pr = pad_right("x", 3, "_")

    if u == 0x12345678 && il == -9876543210 && ib == 0x0102030405060708
        && sl_ok == 1 && empty_after == 1 && g1 > g0
        && ob_len == 4 && zp != 0 && pp != 0
        && ci == 1 && bl == 1 && sp == "/v1" && ss == "app"
        && pl == "007" && pr == "x__" {
        return 1
    }
    return 0
}

@needs(Stdio)
function main(): i32 ! string {
    const x: i64 = 65536
    const const_ok = if x == MAX_REQ_HEAD && GREETING == "hello" { 1 } else { 0 }

    const f: f64 = 3.9
    const truncated = f as i32
    const promoted = (7 as f64) / 2.0
    const as_ok = if truncated == 3 && promoted > 3.4 && promoted < 3.6 { 1 } else { 0 }

    test_stmt_if(true)
    test_stmt_if(false)

    const c = Counter { val: 5 }
    mutate_outer(c)
    mutate_inner(c)
    const val_ok = if c.val == 5 { 1 } else { 0 }

    const std_ok = check_stdlib()?
    console.log(`const=${const_ok} as=${as_ok} val=${val_ok} std=${std_ok}`)
    return 0
}
"#;

    let file = tmp.join("p0_fixes.arca");
    fs::write(&file, src).unwrap();

    // 1. Typecheck
    let chk = Command::new(arca_bin())
        .args(["check", file.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .expect("arca check");
    assert!(
        chk.status.success(),
        "arca check failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&chk.stdout),
        String::from_utf8_lossy(&chk.stderr)
    );

    let expected = "const=1 as=1 val=1 std=1";

    for backend in ["cranelift", "c"] {
        let out_bin = tmp.join(format!("p0_fixes_{}", backend));
        let bld = Command::new(arca_bin())
            .args([
                "build",
                &format!("--backend={}", backend),
                file.to_str().unwrap(),
                "-o",
                out_bin.to_str().unwrap(),
            ])
            .current_dir(&root)
            .output()
            .expect("arca build");
        assert!(
            bld.status.success(),
            "arca build ({}) failed:\nstdout: {}\nstderr: {}",
            backend,
            String::from_utf8_lossy(&bld.stdout),
            String::from_utf8_lossy(&bld.stderr)
        );

        let run = Command::new(&out_bin).output().expect("run binary");
        assert!(
            run.status.success(),
            "binary ({}) failed:\nstdout: {}\nstderr: {}",
            backend,
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        let stdout = String::from_utf8_lossy(&run.stdout).trim().to_string();
        assert_eq!(stdout, expected, "mismatch on backend {}", backend);
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_p1_sys_io_http_fast_and_reuseport() {
    let root = project_root();
    let tmp = std::env::temp_dir().join("arca_p1_sys_io_http_fast");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(tmp.join("src")).unwrap();

    fs::write(
        tmp.join("arca.toml"),
        r#"[package]
name = "sys_io_fast_test"
version = "0.1.0"
arca = "0.3.0"
edition = "2026"
caps = ["Net", "Fs", "Process", "Clock", "Stdio"]
allow_ffi = true

[dependencies]
sys_io = { source = "arca", caps = ["Net", "Fs", "Process", "Clock", "Stdio"], allow_ffi = true }
"#,
    )
    .unwrap();

    let src = r#"
import {
    buf_new, buf_free, buf_append_str, buf_slice_str, buf_len,
    tcp_listen_reuseport, sock_local_port, fd_close,
    http_fast_validate_path, http_fast_parse_req,
    http_fast_req_method, http_fast_req_path, http_fast_req_query,
    http_fast_req_accept_gzip, http_fast_req_keep_alive,
    http_fast_build_upstream, http_fast_parse_reply,
    http_fast_rep_http_status, http_fast_rep_content_length
} from "sys_io"
import { contains } from "std/string"

@needs(Net, Fs, Process, Clock, Stdio)
function main(): i32 {
    const p_ok = http_fast_validate_path("/records/blue-hour/")
    const p_bad1 = http_fast_validate_path("/../etc/passwd")
    const p_bad2 = http_fast_validate_path("/%2e%2e/secret")
    const p_bad3 = http_fast_validate_path("/a//b")
    const path_ok = if p_ok == "/records/blue-hour" && p_bad1 == "" && p_bad2 == "" && p_bad3 == "" { 1 } else { 0 }

    const inbuf = buf_new(1024)
    buf_append_str(inbuf, "GET /records/blue-hour?foo=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept-Encoding: gzip\r\nX-Spoof-Role: admin\r\n\r\n")
    const rc = http_fast_parse_req(0, inbuf, "x-spoof-")
    const req_ok = if rc == 1
        && http_fast_req_method(0) == "GET"
        && http_fast_req_path(0) == "/records/blue-hour"
        && http_fast_req_query(0) == "foo=1"
        && http_fast_req_accept_gzip(0)
        && http_fast_req_keep_alive(0) { 1 } else { 0 }

    const to_up = buf_new(1024)
    const bodybuf = buf_new(16)
    http_fast_build_upstream(0, to_up, "X-Trusted: 1\r\n", bodybuf)
    const up_str = buf_slice_str(to_up, 0, buf_len(to_up))
    const up_ok = if contains(up_str, "X-Trusted: 1") && !contains(up_str, "X-Spoof-Role") { 1 } else { 0 }

    const repbuf = buf_new(1024)
    buf_append_str(repbuf, "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello")
    const rrc = http_fast_parse_reply(0, repbuf)
    const rep_ok = if rrc == 1 && http_fast_rep_http_status(0) == 200 && http_fast_rep_content_length(0) == 5 { 1 } else { 0 }

    buf_free(inbuf)
    buf_free(to_up)
    buf_free(bodybuf)
    buf_free(repbuf)

    const fd1 = tcp_listen_reuseport("127.0.0.1", 0, 64)
    const port = sock_local_port(fd1)
    const fd2 = tcp_listen_reuseport("127.0.0.1", port, 64)
    const rp_ok = if fd1 >= 0 && port > 0 && fd2 >= 0 { 1 } else { 0 }
    if fd1 >= 0 { fd_close(fd1) }
    if fd2 >= 0 { fd_close(fd2) }

    console.log(`path=${path_ok} req=${req_ok} up=${up_ok} rep=${rep_ok} rp=${rp_ok}`)
    return 0
}
"#;
    let main_path = tmp.join("src/main.arca");
    fs::write(&main_path, src).unwrap();

    // Verify capability audit passes
    let audit = Command::new(arca_bin())
        .args(["pkg", "audit"])
        .current_dir(&tmp)
        .output()
        .expect("arca pkg audit");
    assert!(
        audit.status.success(),
        "arca pkg audit failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&audit.stdout),
        String::from_utf8_lossy(&audit.stderr)
    );

    let out_bin = tmp.join("sys_io_fast_bin");
    let bld = Command::new(arca_bin())
        .args(["build", "--backend=cranelift", "src/main.arca", "-o", out_bin.to_str().unwrap()])
        .current_dir(&tmp)
        .output()
        .expect("arca build sys_io");
    assert!(
        bld.status.success(),
        "arca build sys_io failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&bld.stdout),
        String::from_utf8_lossy(&bld.stderr)
    );

    let run = Command::new(&out_bin).current_dir(&root).output().expect("run sys_io test");
    assert!(run.status.success(), "stderr: {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "path=1 req=1 up=1 rep=1 rp=1");

    let _ = fs::remove_dir_all(&tmp);
}

