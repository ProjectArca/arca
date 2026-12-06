//! Generated C test harness and JUnit XML reporting for `arca test`.

use std::collections::HashSet;
use std::fs;
use std::time::Duration;

pub fn collect_prefixed_fns(
    c_code: &str,
    prefix: &str,
    display_base: &str,
    out: &mut Vec<(String, String)>,
) {
    let mut seen = HashSet::new();
    let mut pos = 0;
    while let Some(found) = c_code[pos..].find(prefix) {
        let start = pos + found + prefix.len();
        let end = c_code[start..].find('(').unwrap_or(0);
        if end > 0 {
            let fn_name = &c_code[start..start + end];
            if seen.insert(fn_name.to_string()) {
                out.push((
                    format!("{}{}", prefix, fn_name),
                    format!("{}::{}", display_base, fn_name.replace('_', " ")),
                ));
            }
        }
        pos = start + end;
    }
}

pub fn build_c_test_runner(
    test_names: &[String],
    discovered_tests: &[(String, String)],
    discovered_benches: &[(String, String)],
) -> String {
    let mut runner = String::from(
        "#include \"arca_runtime.h\"\n#include <string.h>\n#include <unistd.h>\n#include <sys/wait.h>\n#include <time.h>\n#include <stdio.h>\n\n",
    );

    let mut all_names: Vec<String> = test_names.to_vec();
    let mut all_fns: Vec<String> = test_names
        .iter()
        .map(|name| {
            let safe = name.replace(|c: char| !c.is_alphanumeric(), "_");
            format!("test_{}_arca_main", safe)
        })
        .collect();

    for (fn_name, display) in discovered_tests {
        all_names.push(display.clone());
        all_fns.push(fn_name.clone());
    }
    let layer_bench_start = all_names.len();
    for (fn_name, display) in discovered_benches {
        all_names.push(format!("{} [bench]", display));
        all_fns.push(fn_name.clone());
    }

    for safe_fn in &all_fns {
        runner.push_str(&format!("void {}();\n", safe_fn));
    }
    runner.push_str(&format!("\nconst char* test_names[{}] = {{\n", all_names.len()));
    for name in &all_names {
        runner.push_str(&format!("  \"{}\",\n", name));
    }
    runner.push_str("};\n\n");
    runner.push_str(&format!("void (*test_fns[{}])() = {{\n", all_fns.len()));
    for fn_name in &all_fns {
        runner.push_str(&format!("  {},\n", fn_name));
    }
    runner.push_str("};\n\n");

    runner.push_str(&format!(
        r##"static int run_one(int i) {{
  struct timespec t0, t1;
  clock_gettime(CLOCK_MONOTONIC, &t0);
  int p[2];
  if (pipe(p) != 0) {{
    printf("  %-35s  could not create a pipe for the test\n", test_names[i]);
    return 0;
  }}
  fflush(stdout);
  pid_t pid = fork();
  if (pid == 0) {{
    close(p[0]);
    dup2(p[1], 1);
    close(p[1]);
    test_fns[i]();
    _exit(0);
  }}
  close(p[1]);
  char buf[65536];
  size_t used = 0;
  ssize_t nr;
  while (used < sizeof(buf) - 1 && (nr = read(p[0], buf + used, sizeof(buf) - 1 - used)) > 0) {{
    used += (size_t)nr;
  }}
  buf[used] = 0;
  while ((nr = read(p[0], buf, sizeof(buf))) > 0) {{ (void)nr; }}
  int st = 0;
  waitpid(pid, &st, 0);
  close(p[0]);
  clock_gettime(CLOCK_MONOTONIC, &t1);
  long ms = (t1.tv_sec - t0.tv_sec) * 1000 + (t1.tv_nsec - t0.tv_nsec) / 1000000;
  char why[96] = {{0}};
  if (WIFSIGNALED(st)) {{
    snprintf(why, sizeof(why), "killed by signal %d", WTERMSIG(st));
  }} else if (WIFEXITED(st) && WEXITSTATUS(st) != 0) {{
    snprintf(why, sizeof(why), "exit status %d", WEXITSTATUS(st));
  }} else if (strstr(buf, "error:") != NULL || strstr(buf, "FAIL") != NULL) {{
    snprintf(why, sizeof(why), "reported an error");
  }}
  int ok = why[0] == 0;
  if (ms < 1000)
    printf("  %-35s %ldms  %s\n", test_names[i], ms, ok ? "✓" : "✗");
  else
    printf("  %-35s %ld.%lds  %s\n", test_names[i], ms / 1000, (ms % 1000) / 100, ok ? "✓" : "✗");
  if (!ok) {{
    printf("      %s\n", why);
    for (char *line = buf, *nl; line != NULL && *line; line = nl) {{
      nl = strchr(line, '\n');
      if (nl != NULL) *nl++ = 0;
      printf("      | %s\n", line);
    }}
  }}
  return ok;
}}

int main() {{
  int n = {total};
  int pass = 0, fail = 0;
  for (int i = 0; i < {tests}; i++) {{
    if (run_one(i)) pass++; else fail++;
  }}
  if ({total} > {benches}) {{
    printf("\n--- Benchmarks ---\n");
    for (int i = {benches}; i < n; i++) {{
      struct timespec t0, t1;
      clock_gettime(CLOCK_MONOTONIC, &t0);
      test_fns[i]();
      clock_gettime(CLOCK_MONOTONIC, &t1);
      long us = (t1.tv_sec - t0.tv_sec) * 1000000 + (t1.tv_nsec - t0.tv_nsec) / 1000;
      if (us < 1000) printf("  %-35s %ldus\n", test_names[i], us);
      else printf("  %-35s %ld.%ldms\n", test_names[i], us / 1000, (us % 1000) / 100);
    }}
  }}
  printf("\n");
  return fail == 0 ? 0 : 1;
}}
"##,
        total = all_names.len(),
        tests = layer_bench_start,
        benches = layer_bench_start,
    ));
    runner
}

pub fn write_junit_xml(path: &str, tests: &[(String, bool, Duration)], suites: &[(String, usize, usize)]) {
    let mut xml = String::from(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    xml.push_str("\n<testsuites>\n");
    for (suite, pass, fail) in suites {
        let total = pass + fail;
        let time = tests
            .iter()
            .filter(|(n, _, _)| n.contains(suite))
            .map(|(_, _, d)| d.as_secs_f64())
            .sum::<f64>();
        xml.push_str(&format!(
            "  <testsuite name=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"0\" time=\"{:.3}\">\n",
            suite, total, fail, time
        ));
        for (name, passed, dur) in tests.iter().filter(|(n, _, _)| n.contains(suite)) {
            xml.push_str(&format!(
                "    <testcase classname=\"{}\" name=\"{}\" time=\"{:.6}\">\n",
                suite, name, dur.as_secs_f64()
            ));
            if !passed {
                xml.push_str("      <failure>Test failed</failure>\n");
            }
            xml.push_str("    </testcase>\n");
        }
        xml.push_str("  </testsuite>\n");
    }
    xml.push_str("</testsuites>\n");
    fs::write(path, xml).ok();
}
