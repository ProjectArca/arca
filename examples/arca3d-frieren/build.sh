#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DEMO="$(cd "$(dirname "$0")" && pwd)"
ARCA_BIN="${ARCA_BIN:-$ROOT/target/debug/arca-cli}"
if [ ! -x "$ARCA_BIN" ]; then
  ARCA_BIN="arca"
fi
mkdir -p "$DEMO/web"
"$ARCA_BIN" build "$DEMO/src/main_wasm.arca" --target=wasm --emit-js -o "$DEMO/web/arca3d_frieren.wasm"
cp "$ROOT/pkg/arca3d/web/arca3d-player-v2.js" "$DEMO/web/arca3d-player-v2.js"
ls -lh "$DEMO/web/arca3d_frieren.wasm" "$DEMO/web/arca3d_frieren.js" "$DEMO/web/arca3d-player-v2.js"
