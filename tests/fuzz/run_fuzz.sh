#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
SECS="${1:-10}"
TMP="/tmp/arca_fuzz_bin"
rm -rf "$TMP"
mkdir -p "$TMP"
trap 'rm -rf "$TMP"' EXIT

echo "=== Building & running SEC-06 Fuzzers (${SECS}s per target) ==="

# 1. fuzz_json_parser (C ASan+UBSan)
zig cc -O1 -fsanitize=address,undefined -fno-omit-frame-pointer \
  -I"$ROOT/arca/library/runtime" \
  "$ROOT/arca/tests/fuzz/fuzz_json_parser.c" \
  "$ROOT/arca/library/runtime/arca_json.c" \
  -o "$TMP/fuzz_json"
timeout "$((SECS + 15))" "$TMP/fuzz_json" "$SECS"

# 2. fuzz_http_parser (C ASan+UBSan)
zig cc -O1 -fsanitize=address,undefined -fno-omit-frame-pointer \
  -I"$ROOT/libs/arca-web/csrc" \
  "$ROOT/arca/tests/fuzz/fuzz_http_parser.c" \
  "$ROOT/libs/arca-web/csrc/http_server.c" \
  -o "$TMP/fuzz_http"
timeout "$((SECS + 15))" "$TMP/fuzz_http" "$SECS"

# 3. fuzz_lexer_parser (Rust)
(cd "$ROOT/arca" && timeout 120 cargo build --release --quiet -p arca-parser --example fuzz_lexer_parser)
timeout "$((SECS + 15))" "$ROOT/arca/target/release/examples/fuzz_lexer_parser" "$SECS"

echo "PASS: All 3 fuzzers completed ${SECS}s each with 0 crashes!"
