//! 2-Way Differential Oracle Test Runner (R1-02 + R1-03):
//! Verifies that every program in `tests/corpus/` produces identical
//! stdout and exit code between `arca-air-eval` (AIR interpreter) and
//! the compiled C binary (`arca-backend` + ASan + UBSan).

use arca_air::{AirBuilder, AirVerifier};
use arca_air_eval::eval_module;
use arca_backend::{BackendKind, CodeGenerator, TargetArch};
use arca_hir::Lowerer;
use arca_lexer::Lexer;
use arca_parser::Parser;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../")
}

fn collect_c_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    if !dir.exists() {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().map_or(false, |e| e == "c") {
                out.push(p);
            }
        }
    }
}

fn sanitizer_flag() -> &'static str {
    if cfg!(target_os = "macos") {
        "-fsanitize=undefined"
    } else {
        "-fsanitize=address,undefined"
    }
}

/// FNV-1a hash over runtime C sources so the sanitizer archive is rebuilt
/// whenever the runtime changes (avoids stale libarca_runtime_san.a links).
fn runtime_sources_hash(root: &Path) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    let feed = |bytes: &[u8], hash: &mut u64| {
        for b in bytes {
            *hash ^= *b as u64;
            *hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    let mut c_files = Vec::new();
    for sub in &["library/runtime", "library/core", "library/alloc", "library/concurrency", "library/net"] {
        collect_c_sources(&root.join(sub), &mut c_files);
    }
    c_files.sort();
    for f in &c_files {
        feed(f.to_string_lossy().as_bytes(), &mut hash);
        if let Ok(data) = fs::read(f) {
            feed(&data, &mut hash);
        }
    }
    hash
}

fn build_sanitizer_runtime_archive(root: &Path, work_dir: &Path) -> Result<PathBuf, String> {
    let archive_path = work_dir.join(format!("libarca_runtime_san_{:016x}.a", runtime_sources_hash(root)));
    if archive_path.exists() {
        return Ok(archive_path);
    }

    let mut c_files = Vec::new();
    for sub in &["library/runtime", "library/core", "library/alloc", "library/concurrency", "library/net"] {
        collect_c_sources(&root.join(sub), &mut c_files);
    }
    c_files.sort();

    let mut objs = Vec::new();
    for (idx, c_file) in c_files.iter().enumerate() {
        let obj = work_dir.join(format!("rt_{}.o", idx));
        let out = Command::new("cc")
            .args([
                "-O1",
                "-g",
                "-fno-strict-aliasing",
                "-fwrapv",
                sanitizer_flag(),
                "-fno-omit-frame-pointer",
                "-c",
            ])
            .arg(c_file)
            .arg("-I")
            .arg(root.join("library/runtime"))
            .arg("-o")
            .arg(&obj)
            .output()
            .map_err(|e| format!("failed to invoke cc on {:?}: {}", c_file, e))?;
        if !out.status.success() {
            return Err(format!(
                "cc failed on {:?}:\n{}",
                c_file,
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        objs.push(obj);
    }

    let mut ar_cmd = Command::new("ar");
    ar_cmd.arg("rcs").arg(&archive_path);
    for obj in &objs {
        ar_cmd.arg(obj);
    }
    let ar_out = ar_cmd
        .output()
        .map_err(|e| format!("failed to invoke ar: {}", e))?;
    if !ar_out.status.success() {
        return Err(format!(
            "ar failed:\n{}",
            String::from_utf8_lossy(&ar_out.stderr)
        ));
    }
    Ok(archive_path)
}

/// Expected output declared in a corpus file.
///
/// * `// expect: <line>` — one line of stdout, in order
/// * `// expect_exit: <n>` — process exit code (default: only AIR and C must agree)
struct Expected {
    stdout_lines: Vec<String>,
    exit_code: Option<i32>,
}

fn read_expected(src: &str) -> Expected {
    let mut stdout_lines = Vec::new();
    let mut exit_code = None;
    for line in src.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("// expect:") {
            stdout_lines.push(rest[1..].to_string());
        } else if let Some(rest) = line.strip_prefix("// expect_exit:") {
            exit_code = rest.trim().parse::<i32>().ok();
        }
    }
    Expected { stdout_lines, exit_code }
}

fn declared_output_failures(name: &str, expected: &Expected, stdout: &str, exit_code: i32) -> Vec<String> {
    let mut failures = Vec::new();
    if !expected.stdout_lines.is_empty() {
        let actual: Vec<&str> = stdout.split('\n').filter(|l| !l.is_empty()).collect();
        if actual != expected.stdout_lines.iter().map(String::as_str).collect::<Vec<_>>() {
            failures.push(format!(
                "{}: output differs from the declared `// expect:` lines:\n  expected: {:?}\n  actual:   {:?}",
                name, expected.stdout_lines, actual
            ));
        }
    }
    if let Some(want) = expected.exit_code {
        if want != exit_code {
            failures.push(format!("{}: exit code {}: declared {}, got {}", name, exit_code, want, exit_code));
        }
    }
    failures
}

#[test]
fn run_corpus_differential_oracle() {
    let root = project_root();
    let corpus_dir = root.join("tests/corpus");
    if !corpus_dir.exists() {
        panic!("tests/corpus directory does not exist at {:?}", corpus_dir);
    }

    let mut files: Vec<PathBuf> = fs::read_dir(&corpus_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map_or(false, |e| e == "arca"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "No .arca files found in tests/corpus/");

    let work_dir = std::env::temp_dir().join("arca_oracle_asan");
    let _ = fs::create_dir_all(&work_dir);

    let rt_archive = build_sanitizer_runtime_archive(&root, &work_dir)
        .expect("Failed to build ASan+UBSan runtime archive");

    let mut failures = Vec::new();

    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        eprintln!("[oracle] testing {}", name);
        let src = fs::read_to_string(path).unwrap();
        let expected = read_expected(&src);

        let mut parser = Parser::new(Lexer::new(&src));
        let prog = parser.parse_program();
        if !parser.diagnostics().is_empty() {
            failures.push(format!("{}: parse errors: {:?}", name, parser.diagnostics()));
            continue;
        }

        let hir = Lowerer::new().lower_program(&prog);
        let air = AirBuilder::new().build_module(&hir);
        if let Err(diags) = AirVerifier::verify_module(&air) {
            failures.push(format!("{}: AIR verify failed: {:?}", name, diags));
            continue;
        }

        // 1. Evaluate via AIR reference interpreter
        let air_out = match eval_module(&air) {
            Ok(out) => out,
            Err(e) => {
                failures.push(format!("{}: AIR eval failed: {}", name, e));
                continue;
            }
        };

        // 2. Emit C, compile with ASan+UBSan, and run
        let mut codegen = CodeGenerator::new(BackendKind::C, TargetArch::C)
            .with_source_file(&format!("tests/corpus/{}", name))
            .with_hir(&hir);
        let c_code = codegen.generate_c_from_air(&air);
        let c_path = work_dir.join(format!("{}.c", name.trim_end_matches(".arca")));
        let bin_path = work_dir.join(format!("{}_bin", name.trim_end_matches(".arca")));
        fs::write(&c_path, &c_code).unwrap();

        let cc_out = Command::new("cc")
            .args([
                "-O1",
                "-g",
                "-fno-strict-aliasing",
                "-fwrapv",
                sanitizer_flag(),
                "-fno-omit-frame-pointer",
                "-o",
            ])
            .arg(&bin_path)
            .arg(&c_path)
            .arg("-I")
            .arg(root.join("library/runtime"))
            .arg(&rt_archive)
            .arg("-lpthread")
            .arg("-lm")
            .output()
            .expect("failed to run cc");

        if !cc_out.status.success() {
            failures.push(format!(
                "{}: C compile failed:\n{}",
                name,
                String::from_utf8_lossy(&cc_out.stderr)
            ));
            continue;
        }

        let run_out = Command::new(&bin_path)
            .env("ASAN_OPTIONS", "detect_leaks=0")
            .output()
            .expect("failed to execute compiled binary");

        let c_stdout = String::from_utf8_lossy(&run_out.stdout).to_string();
        let c_stderr = String::from_utf8_lossy(&run_out.stderr).to_string();
        let c_exit = run_out.status.code().unwrap_or(-1);

        if !c_stderr.is_empty() && (c_stderr.contains("Sanitizer") || c_stderr.contains("runtime error:")) {
            failures.push(format!("{}: ASan/UBSan error:\n{}", name, c_stderr));
            continue;
        }

        if c_exit != air_out.exit_code {
            failures.push(format!(
                "{}: exit code mismatch: AIR={} vs C={}",
                name, air_out.exit_code, c_exit
            ));
            continue;
        }

        if c_stdout != air_out.stdout {
            failures.push(format!(
                "{}: stdout mismatch:\n  AIR: {:?}\n  C:   {:?}",
                name, air_out.stdout, c_stdout
            ));
            continue;
        }

        // 3. Both agree: they must also say what the file declares.
        failures.extend(declared_output_failures(&name, &expected, &c_stdout, c_exit));
    }

    if !failures.is_empty() {
        panic!(
            "Differential oracle failures ({}/{}):\n{}",
            failures.len(),
            files.len(),
            failures.join("\n---\n")
        );
    }
}
