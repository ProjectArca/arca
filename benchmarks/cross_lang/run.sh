#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_DIR="$(cd "$SUITE_DIR/../.." && pwd)"
EMBLY_DIR="${EMBLY_DIR:-/Users/hy4-mac-002/hasdev/embly}"
ARCA_BIN="${ARCA_BIN:-$REPO_DIR/target/release/arca-cli}"
BLOOD_BIN="${BLOOD_BIN:-$HOME/.blood/bin/blood}"
OUT_DIR="${1:-$SUITE_DIR/results}"
TMP_DIR="$SUITE_DIR/tmp"

export LC_ALL=C BLOOD_CPU=native

rm -rf "$TMP_DIR"
mkdir -p "$TMP_DIR" "$OUT_DIR"

{
  echo "=== Host & Toolchains ==="
  uname -srm
  sysctl -n machdep.cpu.brand_string
  "$ARCA_BIN" --version
  rustc -Vv
  "$BLOOD_BIN" --version
  go version
  clang --version | sed -n '1p'
} | tee "$OUT_DIR/build.txt"

echo "=== Compiling Arca C99 backend (arca_c) ==="
sed 's/^function arca_/function ac_/g; s/arca_place(/ac_place(/g' "$SUITE_DIR/arca/kernels.arca" > "$TMP_DIR/ac_kernels.arca"
(cd "$REPO_DIR" && "$ARCA_BIN" build --emit-c "$TMP_DIR/ac_kernels.arca")
cp "$REPO_DIR/build/output.c" "$TMP_DIR/ac_kernels.c"
clang -O3 -mcpu=native -fno-strict-aliasing -fwrapv -I "$REPO_DIR/library/runtime" -c "$TMP_DIR/ac_kernels.c" -o "$TMP_DIR/ac_kernels.o"

echo "=== Compiling Arca Cranelift backend (arca_cl) ==="
sed 's/^function arca_/function acl_/g; s/arca_place(/acl_place(/g' "$SUITE_DIR/arca/kernels.arca" > "$TMP_DIR/acl_kernels.arca"
(cd "$REPO_DIR" && "$ARCA_BIN" build --backend=cranelift "$TMP_DIR/acl_kernels.arca" >/dev/null 2>&1 || true)
cp "$REPO_DIR/build/output.aarch64-apple-darwin.o" "$TMP_DIR/acl_kernels.o"

echo "=== Compiling Arca runtime object ==="
clang -O3 -mcpu=native -I "$REPO_DIR/library/runtime" -c "$REPO_DIR/library/runtime/arca_runtime.c" -o "$TMP_DIR/arca_runtime.o"

echo "=== Compiling Plain Rust from embly (rust) ==="
rs_flags=(--edition 2021 -C opt-level=3 -C target-cpu=native -C panic=abort -C codegen-units=1)
for name in arrays classics fractal matrix; do
  rustc "${rs_flags[@]}" --crate-type=lib --emit=obj --crate-name "rs_$name" "$EMBLY_DIR/$name/rust.rs" -o "$TMP_DIR/rs_$name.o"
done

echo "=== Compiling Plain Blood from embly (blood) ==="
cp -r "$EMBLY_DIR/page" "$TMP_DIR/page"
(cd "$TMP_DIR/page" && BLOOD_CPU=native "$BLOOD_BIN" build page --release --opt 3 --emit staticlib -o "$TMP_DIR/bl.a")

echo "=== Compiling Plain Go (go) ==="
(cd "$SUITE_DIR/go" && go build -buildmode=c-archive -o "$TMP_DIR/libgo_kernels.a" .)

echo "=== Linking unified C ABI benchmark driver ==="
rustc "${rs_flags[@]}" "$SUITE_DIR/driver.rs" \
  -C link-arg="$TMP_DIR/ac_kernels.o" \
  -C link-arg="$TMP_DIR/acl_kernels.o" \
  -C link-arg="$TMP_DIR/arca_runtime.o" \
  -C link-arg="$TMP_DIR/rs_arrays.o" \
  -C link-arg="$TMP_DIR/rs_classics.o" \
  -C link-arg="$TMP_DIR/rs_fractal.o" \
  -C link-arg="$TMP_DIR/rs_matrix.o" \
  -C link-arg="$TMP_DIR/bl.a" \
  -C link-arg="$TMP_DIR/libgo_kernels.a" \
  -C link-arg=-framework -C link-arg=CoreFoundation \
  -C link-arg=-framework -C link-arg=Security \
  -o "$TMP_DIR/bench"

echo "=== Verifying 4 oracle seeds against embly/reference.py ==="
python3 "$EMBLY_DIR/reference.py" > "$TMP_DIR/oracle_py.txt"
"$TMP_DIR/bench" --oracle > "$TMP_DIR/oracle_bench.txt"
diff -u "$TMP_DIR/oracle_py.txt" "$TMP_DIR/oracle_bench.txt"
echo "Oracle verification PASSED (all 5 arms x 6 workloads x 4 seeds exact match, including 0 and U64_MAX)!"
cp "$TMP_DIR/oracle_bench.txt" "$OUT_DIR/oracle.txt"

echo "=== Running 50 Latin-balanced rounds (2 warmup + 50 measured) ==="
"$TMP_DIR/bench" "$OUT_DIR/answers.csv" > "$OUT_DIR/timing.csv"

echo "=== Building & verifying standalone Mach-O binaries for size comparison ==="
mkdir -p "$TMP_DIR/bins"
python3 - "$SUITE_DIR" "$TMP_DIR" "$OUT_DIR" "$EMBLY_DIR" <<'PY'
import json, struct, subprocess, sys
from pathlib import Path

suite_dir, tmp_dir, out_dir, embly_dir = map(Path, sys.argv[1:5])
sys.path.insert(0, str(embly_dir))
import reference

TASKS = ["sieve", "heapsort", "queens", "collatz", "matrix", "mandel"]
RUST_MOD = {
    "sieve": "arrays",
    "heapsort": "arrays",
    "queens": "classics",
    "collatz": "classics",
    "matrix": "matrix",
    "mandel": "fractal",
}

rs_flags = ["--edition", "2021", "-C", "opt-level=3", "-C", "target-cpu=native", "-C", "panic=abort", "-C", "codegen-units=1"]
rust_libs = {}
for mod in ["arrays", "classics", "fractal", "matrix"]:
    wrapper = tmp_dir / f"rs_wrap_{mod}.rs"
    src = (embly_dir / mod / "rust.rs").read_text().replace("#![no_std]", "")
    panic_src = (embly_dir / "panic.rs").read_text().replace("#![no_std]", "")
    wrapper.write_text("#![no_std]\n" + panic_src + "\n" + src)
    lib_path = tmp_dir / f"librs_{mod}.a"
    subprocess.run(["rustc", *rs_flags, "--crate-type=staticlib", str(wrapper), "-o", str(lib_path)], check=True)
    rust_libs[mod] = str(lib_path)

ARMS = {
    "arca_c": ("ac", [str(tmp_dir / "ac_kernels.o"), str(tmp_dir / "arca_runtime.o")]),
    "arca_cl": ("acl", [str(tmp_dir / "acl_kernels.o"), str(tmp_dir / "arca_runtime.o")]),
    "rust": ("rust", None),
    "blood": ("bl", [str(tmp_dir / "bl.a")]),
    "go": ("go", [str(tmp_dir / "libgo_kernels.a"), "-framework", "CoreFoundation", "-framework", "Security"]),
}

sizes = {a: {} for a in ARMS}
for arm, (prefix, objs) in ARMS.items():
    for task in TASKS:
        fn = f"{prefix}_{task}"
        bin_path = tmp_dir / "bins" / f"{arm}_{task}"
        link_objs = [rust_libs[RUST_MOD[task]]] if arm == "rust" else objs
        cmd = [
            "clang", "-O3", "-mcpu=native", "-Wl,-dead_strip",
            f"-DTARGET_FN={fn}",
            str(suite_dir / "cli_entry.c"),
            *link_objs,
            "-o", str(bin_path),
        ]
        subprocess.run(cmd, check=True)
        unstripped = bin_path.stat().st_size
        subprocess.run(["strip", str(bin_path)], check=True)
        stripped = bin_path.stat().st_size
        for seed in (0, (1 << 64) - 1):
            p = subprocess.run([str(bin_path)], input=struct.pack("<Q", seed), capture_output=True, check=True)
            assert len(p.stdout) == 8
            got = struct.unpack("<Q", p.stdout)[0]
            exp = getattr(reference, task)(seed)
            assert got == exp, f"CLI mismatch {arm}/{task} seed={seed}: {got} != {exp}"
        sizes[arm][task] = {"unstripped": unstripped, "stripped": stripped}

(out_dir / "sizes.json").write_text(json.dumps(sizes, indent=2) + "\n")
print("All 30 standalone Mach-O binaries built, stripped, and verified against Python oracle!")
PY

echo "=== Summary ==="
python3 "$SUITE_DIR/summarize.py" "$OUT_DIR" | tee "$OUT_DIR/summary.txt"
