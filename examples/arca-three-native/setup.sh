#!/usr/bin/env bash
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$DIR"
mkdir -p vendor assets
if [ ! -d node_modules/three ]; then
  npm install --no-audit --no-fund
fi
printf 'import * as THREE from "three"; globalThis.THREE = THREE;\n' > vendor/_entry.js
bun build vendor/_entry.js --format=iife --minify --outfile=vendor/three.iife.js
rm -f vendor/_entry.js
ls -lh vendor/three.iife.js
