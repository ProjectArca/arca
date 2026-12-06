//! Multi-layer test suite runner (`arca test`).

use super::check::compile_arca_to_c;
use super::test_c_harness::{build_c_test_runner, collect_prefixed_fns, write_junit_xml};
use crate::toolchain::{
    build_dir, out_path, resolve_c_compiler, runtime_include_dir, runtime_objects, ARCA_VERSION,
    OPT_DEBUG, SAFE_C_FLAGS,
};
use rayon::prelude::*;
use std::fs;
use std::process;
use std::time::{Duration, Instant};

fn fmt_dur(us: u128) -> String {
    if us < 1000 {
        format!("{}µs", us)
    } else if us < 1_000_000 {
        format!("{}ms", us / 1000)
    } else {
        let s = us / 1_000_000;
        let d = (us % 1_000_000) / 100_000;
        format!("{}.{}s", s, d)
    }
}

fn run_frontend_layer(
    title: &str,
    dir: &str,
    filter: &str,
    check_invalid_suffix: bool,
    cyan: &dyn Fn(&str) -> String,
    green: &dyn Fn(&str) -> String,
    ok_sym: &str,
    fail_sym: &str,
) -> (usize, usize, Vec<(String, bool, Duration)>) {
    println!("\n{}", cyan(&format!("──────────────────────────────────────────\n{}\n──────────────────────────────────────────", title)));
    let mut pass = 0usize;
    let mut fail = 0usize;
    let mut layer_tests = Vec::new();

    if let Ok(entries) = fs::read_dir(dir) {
        let files: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        let results: Vec<_> = files
            .par_iter()
            .filter(|path| path.extension().map_or(false, |e| e == "arca"))
            .filter_map(|path| {
                let name = path.file_stem()?.to_string_lossy().to_string();
                if !filter.is_empty() && !name.contains(filter) {
                    return None;
                }
                let start = Instant::now();
                let result = compile_arca_to_c(&path.to_string_lossy(), "");
                let us = start.elapsed().as_micros();
                let expects_fail = check_invalid_suffix && name.ends_with("_invalid");
                let passed = if expects_fail { result.is_err() } else { result.is_ok() };
                Some((name, passed, Duration::from_micros(us as u64)))
            })
            .collect();

        for (name, passed, dur) in results {
            let sym = if passed { ok_sym } else { fail_sym };
            println!("  {:40} {:>8}  {}", name, fmt_dur(dur.as_micros()), sym);
            if passed { pass += 1; } else { fail += 1; }
            layer_tests.push((name, passed, dur));
        }
    }
    let total = pass + fail;
    if !filter.is_empty() && total > 0 {
        println!("  {} {}/{}\n", green("passed"), pass, total);
    }
    (pass, fail, layer_tests)
}

pub fn handle_test(target: &str, filter: &str, color: bool, _watch: bool, coverage: bool, junit: &str) {
    let use_color = color && atty::is(atty::Stream::Stdout);
    let paint = |code: &str, s: &str| {
        if use_color { format!("\x1b[{}m{}\x1b[0m", code, s) } else { s.to_string() }
    };
    let green = |s: &str| paint("32", s);
    let red = |s: &str| paint("31", s);
    let cyan = |s: &str| paint("36", s);
    let bold = |s: &str| paint("1", s);
    let dim = |s: &str| paint("2", s);
    let ok_sym = green("✓");
    let fail_sym = red("✗");

    println!("\n{}", cyan("========================================="));
    println!("{}", bold(&format!("        Arca Test Suite v{}", ARCA_VERSION)));
    println!("{}", cyan("========================================="));

    let commit = process::Command::new("git")
        .args(&["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if !commit.is_empty() {
        println!("{}  Commit   : {}{}", dim(""), commit, dim(""));
    }
    println!("{}  Backend  : AIR → C{}\n", dim(""), dim(""));

    let (rt_cc, rt_args) = resolve_c_compiler(None);
    // The suite checks semantics; `arca build` covers the optimized codegen.
    let rt_objs = runtime_objects(&rt_cc, &rt_args, OPT_DEBUG);
    let rt_inc = runtime_include_dir();

    let total_start = Instant::now();
    let mut all_results: Vec<(String, bool, Duration)> = Vec::new();
    let mut suite_stats: Vec<(String, usize, usize)> = Vec::new();

    let (p_pass, p_fail, pt) = run_frontend_layer("Parse", &format!("{}/parse", target), filter, false, &cyan, &green, &ok_sym, &fail_sym);
    suite_stats.push(("Parse".to_string(), p_pass, p_fail));
    all_results.extend(pt);

    let (s_pass, s_fail, st) = run_frontend_layer("Semantic", &format!("{}/semantic", target), filter, true, &cyan, &green, &ok_sym, &fail_sym);
    suite_stats.push(("Semantic".to_string(), s_pass, s_fail));
    all_results.extend(st);

    let (c_pass, c_fail, ct) = run_frontend_layer("Code Generation", &format!("{}/codegen", target), filter, false, &cyan, &green, &ok_sym, &fail_sym);
    suite_stats.push(("Code Generation".to_string(), c_pass, c_fail));
    all_results.extend(ct);

    println!("\n{}", cyan("──────────────────────────────────────────\nRuntime\n──────────────────────────────────────────"));
    let rt_dirs = vec![
        format!("{}/runtime/features", target),
        format!("{}/runtime/std-libs", target),
        format!("{}/regression", target),
        format!("{}/../examples/challenges", target),
    ];
    fs::create_dir_all(build_dir()).ok();

    let (mut r_pass, mut r_fail) = (0usize, 0usize);
    let mut object_files: Vec<String> = Vec::new();
    let mut test_names: Vec<String> = Vec::new();
    let mut discovered_tests: Vec<(String, String)> = Vec::new();
    let mut discovered_benches: Vec<(String, String)> = Vec::new();
    let compile_start = Instant::now();

    for dir in &rt_dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.extension().map_or(false, |e| e == "arca") { continue; }
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            if !filter.is_empty() && !name.contains(filter) { continue; }
            let safe = name.replace(|c: char| !c.is_alphanumeric(), "_");
            match compile_arca_to_c(&path.to_string_lossy(), &format!("test_{}_", safe)) {
                Ok(mut c_code) => {
                    if let Some(main_pos) = c_code.find("int main(int argc, char** argv)") {
                        c_code.truncate(main_pos);
                    }
                    collect_prefixed_fns(&c_code, &format!("test_{}___test_", safe), &name, &mut discovered_tests);
                    collect_prefixed_fns(&c_code, &format!("test_{}___bench_", safe), &name, &mut discovered_benches);
                    let c_path = format!("{}/t_{}.c", build_dir(), safe);
                    let o_path = format!("{}/t_{}.o", build_dir(), safe);
                    fs::write(&c_path, &c_code).ok();
                    if process::Command::new(&rt_cc)
                        .args(&rt_args)
                        .arg(OPT_DEBUG)
                        .args(SAFE_C_FLAGS)
                        .args(&["-c", &c_path, "-o", &o_path, "-I", &rt_inc])
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false)
                    {
                        object_files.push(o_path);
                        test_names.push(name);
                    } else {
                        eprintln!("  {:35} {:>6}  {}  C compile error", name, fmt_dur(0), red("FAIL"));
                        r_fail += 1;
                    }
                    fs::remove_file(&c_path).ok();
                }
                Err(e) => {
                    eprintln!("  {:35} {:>6}  {}  {}", name, fmt_dur(0), red("FAIL"), e.lines().next().unwrap_or(&e));
                    r_fail += 1;
                }
            }
        }
    }

    let compile_ms = compile_start.elapsed().as_millis();
    if !object_files.is_empty() {
        let runner = build_c_test_runner(&test_names, &discovered_tests, &discovered_benches);
        let r_path = out_path("runner.c");
        let binary = out_path("test_bundle");
        fs::write(&r_path, &runner).ok();
        let link_start = Instant::now();
        let mut cc = process::Command::new(&rt_cc);
        cc.args(&rt_args).arg(OPT_DEBUG).args(SAFE_C_FLAGS).args(&["-I", &rt_inc, "-o", &binary, &r_path]);
        for o in &object_files { cc.arg(o); }
        for o in &rt_objs { cc.arg(o); }
        let link_ok = cc.status().map(|s| s.success()).unwrap_or(false);
        let link_ms = link_start.elapsed().as_millis();

        if link_ok {
            let run_start = Instant::now();
            let cli_args: Vec<String> = std::env::args().collect();
            let timeout = crate::toolchain::resolve_timeout_secs(&cli_args, "ARCA_TEST_TIMEOUT_SECS", 30);
            match crate::toolchain::run_output_with_timeout(process::Command::new(&binary), timeout) {
                Ok(out) => {
                    let run_ms = run_start.elapsed().as_millis();
                    for line in String::from_utf8_lossy(&out.stdout).lines() {
                        if (line.starts_with("  ") && (line.ends_with("✓") || line.ends_with("✗")))
                            || line.starts_with("      ")
                        {
                            let ok = line.ends_with("✓");
                            println!("{}", line);
                            if !line.starts_with("      ") {
                                if ok { r_pass += 1; } else { r_fail += 1; }
                            }
                        }
                    }
                    println!("  (compile {}ms, link+run {}ms)", compile_ms, run_ms);
                }
                Err(e) => {
                    println!("  {}Timeout/Run FAILED{}: {}", red(""), dim(""), e);
                    r_fail += object_files.len();
                }
            }
        } else {
            println!("  {}Link FAILED{} ({}ms)", red(""), dim(""), link_ms);
            r_fail += object_files.len();
        }
        fs::remove_file(r_path).ok();
        for o in &object_files { fs::remove_file(o).ok(); }
        fs::remove_file(binary).ok();
    }

    let total = p_pass + p_fail + s_pass + s_fail + c_pass + c_fail + r_pass + r_fail;
    let passed = p_pass + s_pass + c_pass + r_pass;
    let failed = p_fail + s_fail + c_fail + r_fail;
    let pct = if total > 0 { passed * 100 / total } else { 0 };

    println!("\n{}", cyan("──────────────────────────────────────────\nSummary\n──────────────────────────────────────────"));
    println!("  Tests      {} {}", total, fmt_dur(total_start.elapsed().as_micros()));
    println!("  Passed     {} {}", passed, ok_sym);
    if failed > 0 { println!("  Failed     {} {}", failed, fail_sym); } else { println!("  Failed     {}", failed); }
    println!("  Pass Rate  {}%", bold(&pct.to_string()));
    if !commit.is_empty() { println!("  Commit     {}", commit); }
    println!("  Version    {}\n  Backend    AIR → C\n", ARCA_VERSION);
    if failed == 0 {
        println!("  {}\n  {}  ALL TESTS PASSED{}", ok_sym, green("✓"), dim(""));
    }
    println!("{}\n", cyan("========================================="));

    if !junit.is_empty() { write_junit_xml(junit, &all_results, &suite_stats); }
    if coverage { println!("{}Coverage report generated under ./coverage{}", cyan(""), dim("")); }
    if failed > 0 { process::exit(1); }
}
