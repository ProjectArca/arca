#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
STUDIO="$(cd "$(dirname "$0")" && pwd)"
ARCA_BIN="${ARCA_BIN:-$ROOT/target/debug/arca-cli}"
if [ ! -x "$ARCA_BIN" ]; then
  ARCA_BIN="arca"
fi
mkdir -p "$STUDIO/web"
"$ARCA_BIN" build "$STUDIO/src/main_wasm.arca" --target=wasm --emit-js -o "$STUDIO/web/arca3d_studio.wasm"
cp "$ROOT/pkg/arca3d/web/arca3d-player-v2.js" "$STUDIO/web/arca3d-player-v2.js"
ls -lh "$STUDIO/web/arca3d_studio.wasm" "$STUDIO/web/arca3d_studio.js" "$STUDIO/web/arca3d-player-v2.js"
