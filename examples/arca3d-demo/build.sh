#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DEMO="$(cd "$(dirname "$0")" && pwd)"
ARCA_BIN="${ARCA_BIN:-$ROOT/target/debug/arca-cli}"
if [ ! -x "$ARCA_BIN" ]; then
  ARCA_BIN="arca"
fi
mkdir -p "$DEMO/web"
"$ARCA_BIN" build "$DEMO/src/main.arca" --target=wasm --emit-js -o "$DEMO/web/arca3d_demo.wasm"
cp "$ROOT/pkg/arca3d/web/arca3d-player.js" "$DEMO/web/arca3d-player.js"
cp "$ROOT/pkg/arca3d/web/arca3d-three-bridge.js" "$DEMO/web/arca3d-three-bridge.js"
ls -lh "$DEMO/web/arca3d_demo.wasm" "$DEMO/web/arca3d_demo.js" "$DEMO/web/arca3d-player.js" "$DEMO/web/arca3d-three-bridge.js"
