#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
OUT="$ROOT/examples/arca3d-warrior/web"
ARCA="${ARCA_BIN:-$ROOT/target/debug/arca-cli}"
if [ ! -x "$ARCA" ]; then
  ARCA="$(command -v arca || command -v arca-cli)"
fi
"$ARCA" build "$ROOT/examples/arca3d-warrior/src/main_wasm.arca" --target=wasm --emit-js -o "$OUT/arca3d_warrior.wasm"
cp "$ROOT/pkg/arca3d/web/arca3d-player-v2.js" "$OUT/arca3d-player-v2.js"
ls -lh "$OUT/arca3d_warrior.wasm" "$OUT/arca3d_warrior.js" "$OUT/arca3d-player-v2.js"
