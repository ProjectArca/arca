//! Benchmark runner command (`arca bench`).

use super::check::compile_arca_to_c;
use crate::toolchain::{
    build_dir, out_path, resolve_c_compiler, runtime_include_dir, runtime_objects, ARCA_VERSION,
    OPT_RELEASE, SAFE_C_FLAGS,
};
use std::collections::HashSet;
use std::fs;
use std::process;
use std::time::Instant;

pub fn handle_bench(target: &str) {
    println!("\n=========================================");
    println!("        Arca Bench Suite v{}", ARCA_VERSION);
    println!("=========================================");

    let commit = process::Command::new("git")
        .args(&["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if !commit.is_empty() {
        println!("  Commit   : {}", commit);
    }
    println!("  Backend  : AIR → C\n");

    let rt_dirs = vec![
        format!("{}/runtime/features", target),
        format!("{}/runtime/std-libs", target),
        format!("{}/regression", target),
        format!("{}/../examples/challenges", target),
    ];

    fs::create_dir_all(build_dir()).ok();
    let (rt_cc, rt_args) = resolve_c_compiler(None);
    // Timings are only meaningful for optimized code, so benchmarks always build in release mode.
    let rt_objs = runtime_objects(&rt_cc, &rt_args, OPT_RELEASE);
    let rt_inc = runtime_include_dir();

    let mut object_files: Vec<String> = Vec::new();
    let mut bench_names: Vec<String> = Vec::new();

    for dir in &rt_dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.extension().map_or(false, |e| e == "arca") {
                continue;
            }
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            let safe = name.replace(|c: char| !c.is_alphanumeric(), "_");
            match compile_arca_to_c(&path.to_string_lossy(), &format!("bench_{}_", safe)) {
                Ok(mut c_code) => {
                    if let Some(main_pos) = c_code.find("int main(int argc, char** argv)") {
                        c_code.truncate(main_pos);
                    }
                    let bench_prefix = format!("bench_{}___bench_", safe);
                    let mut bench_seen = HashSet::new();
                    let mut bench_pos = 0;
                    while let Some(pos) = c_code[bench_pos..].find(&bench_prefix) {
                        let start = bench_pos + pos + bench_prefix.len();
                        let end = c_code[start..].find('(').unwrap_or(0);
                        if end > 0 {
                            let fn_name = &c_code[start..start + end];
                            if bench_seen.insert(fn_name.to_string()) {
                                bench_names.push(format!("{}::{}", name, fn_name.replace('_', " ")));
                                let bench_fn = format!("bench_{}___bench_{}", safe, fn_name);
                                c_code.push_str(&format!("void {}() {{ {}(); }}\n", bench_fn, bench_fn));
                            }
                        }
                        bench_pos = start + end;
                    }
                    let c_path = format!("{}/b_{}.c", build_dir(), safe);
                    let o_path = format!("{}/b_{}.o", build_dir(), safe);
                    fs::write(&c_path, &c_code).ok();
                    if process::Command::new(&rt_cc)
                        .args(&rt_args)
                        .arg(OPT_RELEASE)
                        .args(SAFE_C_FLAGS)
                        .args(&["-c", &c_path, "-o", &o_path, "-I", &rt_inc])
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false)
                    {
                        object_files.push(o_path);
                    }
                    fs::remove_file(&c_path).ok();
                }
                Err(e) => {
                    eprintln!("  {:35} FAIL  {}", name, e.lines().next().unwrap_or(&e));
                }
            }
        }
    }

    if object_files.is_empty() {
        println!("  No benchmarks found.");
        return;
    }

    let mut runner = String::from(
        "#include \"arca_runtime.h\"\n#include <string.h>\n#include <unistd.h>\n#include <sys/wait.h>\n#include <time.h>\n\n",
    );
    for fn_name in &bench_names {
        let bench_fn = format!("bench_{}", fn_name.replace("::", "___bench_").replace(' ', "_"));
        runner.push_str(&format!("void {}();\n", bench_fn));
    }
    runner.push_str(&format!("\nconst char* bench_names[{}] = {{\n", bench_names.len()));
    for name in &bench_names {
        runner.push_str(&format!("  \"{}\",\n", name));
    }
    runner.push_str("};\n\n");
    runner.push_str(&format!("void (*bench_fns[{}])() = {{\n", bench_names.len()));
    for name in &bench_names {
        let bench_fn = format!("bench_{}", name.replace("::", "___bench_").replace(' ', "_"));
        runner.push_str(&format!("  {},\n", bench_fn));
    }
    runner.push_str("};\n\n");
    runner.push_str(&format!(
        "int main() {{\n  int n = {};\n  for (int i = 0; i < n; i++) {{\n    struct timespec t0, t1;\n    clock_gettime(CLOCK_MONOTONIC, &t0);\n    bench_fns[i]();\n    clock_gettime(CLOCK_MONOTONIC, &t1);\n    long us = (t1.tv_sec - t0.tv_sec) * 1000000 + (t1.tv_nsec - t0.tv_nsec) / 1000;\n    if (us < 1000) printf(\"  %-35s %ldus\\n\", bench_names[i], us);\n    else printf(\"  %-35s %ld.%ldms\\n\", bench_names[i], us/1000, (us%1000)/100);\n  }}\n  return 0;\n}}\n",
        bench_names.len()
    ));

    let r_path = out_path("bench_runner.c");
    let binary = out_path("bench_bundle");
    fs::write(&r_path, &runner).ok();

    let link_start = Instant::now();
    let mut cc = process::Command::new(&rt_cc);
    cc.args(&rt_args)
        .arg(OPT_RELEASE)
        .args(SAFE_C_FLAGS)
        .args(&["-I", &rt_inc, "-o", &binary, &r_path]);
    for o in &object_files { cc.arg(o); }
    for o in &rt_objs { cc.arg(o); }
    let link_ok = cc.status().map(|s| s.success()).unwrap_or(false);
    let link_ms = link_start.elapsed().as_millis();

    if link_ok {
        if let Ok(out) = process::Command::new(&binary).output() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                if line.starts_with("  ") {
                    println!("{}", line);
                }
            }
            println!("  (link {}ms)", link_ms);
        }
    } else {
        println!("  Link FAILED ({}ms)", link_ms);
    }

    fs::remove_file(r_path).ok();
    for o in &object_files { fs::remove_file(o).ok(); }
    fs::remove_file(binary).ok();
}
