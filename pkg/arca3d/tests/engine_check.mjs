// Automated Node.js smoke test & benchmark for Arca3D WASM output.
// Usage: node pkg/arca3d/tests/engine_check.mjs
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const root = path.resolve(import.meta.dirname, '../../..');
const wasmPath = path.join(root, 'examples/arca3d-demo/web/arca3d_demo.wasm');
const jsPath = path.join(root, 'examples/arca3d-demo/web/arca3d_demo.js');
const playerPath = path.join(root, 'pkg/arca3d/web/arca3d-player.js');
const bridgePath = path.join(root, 'pkg/arca3d/web/arca3d-three-bridge.js');

const wasmBytes = fs.readFileSync(wasmPath);
const playerBytes = fs.readFileSync(playerPath);
const bridgeBytes = fs.readFileSync(bridgePath);

assert.equal(WebAssembly.validate(wasmBytes), true, 'WASM module failed validation');

const { loadArcaWasm } = require(jsPath);
const mod = await loadArcaWasm(wasmBytes);
const ex = mod.exports;

const scene = ex.engine_init(50000, 10000, 1280, 720);
assert.ok(scene > 0n, 'expected valid scene handle');

// Frame 0: uploads 4 meshes + clear + camera + light + 4 draw_instanced = 11 cmds
const cmd0 = Number(ex.engine_frame(scene, 0.016, 0.0)) >>> 0;
let u32 = new Uint32Array(mod.memory.buffer, cmd0);
let f32 = new Float32Array(mod.memory.buffer, cmd0);
assert.equal(u32[0], 0x33444341, 'bad ACD3 magic');
assert.equal(u32[1], 1, 'bad protocol version');
assert.equal(u32[2], 11, 'expected 11 commands on frame 0');
assert.equal(u32[4], 10018, 'expected 10,000 cubes + 16 gems + torus + plane');
assert.ok(u32[5] > 0 && u32[5] < u32[4], 'expected frustum culling to drop some instances');
assert.equal(u32[6] & 3, 3, 'expected redraw + upload dirty flags');

// Check every command & verify matrices are finite
let c = 8;
let meshUploads = 0;
let drawCalls = 0;
for (let i = 0; i < u32[2]; i++) {
  const op = u32[c];
  if (op === 1) c += 5;
  else if (op === 2) {
    for (let k = 1; k <= 21; k++) assert.ok(Number.isFinite(f32[c + k]), 'non-finite camera value');
    c += 22;
  } else if (op === 3) {
    for (let k = 1; k <= 13; k++) assert.ok(Number.isFinite(f32[c + k]), 'non-finite light value');
    c += 14;
  } else if (op === 4) {
    assert.ok(u32[c + 3] > 0 && u32[c + 5] > 0, 'invalid mesh upload');
    meshUploads++;
    c += 6;
  } else if (op === 5) {
    const count = u32[c + 2];
    const mats = new Float32Array(mod.memory.buffer, u32[c + 3], Math.min(64, count * 16));
    for (const v of mats) assert.ok(Number.isFinite(v), 'non-finite instance matrix');
    drawCalls++;
    c += 5;
  } else {
    assert.fail('unknown opcode ' + op);
  }
}
assert.equal(meshUploads, 4);
assert.equal(drawCalls, 4);

// Frame 1: no re-upload, 7 commands
const cmd1 = Number(ex.engine_frame(scene, 0.016, 0.016)) >>> 0;
u32 = new Uint32Array(mod.memory.buffer, cmd1);
assert.equal(u32[2], 7, 'expected 7 commands on steady frame');
assert.equal(u32[6] & 2, 0, 'did not expect mesh re-upload');

// Culling toggle check
ex.engine_set_culling(scene, 0);
const visNoCull = new Uint32Array(mod.memory.buffer, Number(ex.engine_frame(scene, 0.016, 0.5)) >>> 0)[5];
ex.engine_set_culling(scene, 1);
const visCull = new Uint32Array(mod.memory.buffer, Number(ex.engine_frame(scene, 0.016, 0.5)) >>> 0)[5];
assert.equal(visNoCull, 10018);
assert.ok(visCull < visNoCull);

// Demand render check
ex.engine_set_paused(scene, 1);
ex.engine_frame(scene, 0.016, 0.5);
const idleFlags = new Uint32Array(mod.memory.buffer, Number(ex.engine_frame(scene, 0.016, 0.8)) >>> 0)[6];
assert.equal(idleFlags, 0, 'expected idle frame dirtyFlags === 0');
ex.engine_set_paused(scene, 0);

// Mesh re-upload request for Three.js bridge switch
ex.engine_reupload_meshes(scene);
const reupFlags = new Uint32Array(mod.memory.buffer, Number(ex.engine_frame(scene, 0.016, 0.9)) >>> 0)[6];
assert.equal(reupFlags & 2, 2, 'expected mesh re-upload bit set');

// Zero-leak stress test + benchmark (500 frames x 10k instances)
const heapBefore = Number(ex.engine_heap_bytes());
const t0 = performance.now();
for (let f = 0; f < 500; f++) {
  ex.engine_frame(scene, 0.016, 1.0 + f * 0.016);
}
const dtMs = performance.now() - t0;
const heapAfter = Number(ex.engine_heap_bytes());
assert.equal(heapAfter - heapBefore, 0, `expected 0 bytes heap leak, got ${heapAfter - heapBefore}`);

const gzipWasm = zlib.gzipSync(wasmBytes).length;
const gzipPlayer = zlib.gzipSync(playerBytes).length;
const gzipBridge = zlib.gzipSync(bridgeBytes).length;
console.log('Arca3D check PASSED:', {
  wasmBytes: wasmBytes.length,
  wasmGzip: gzipWasm,
  playerBytes: playerBytes.length,
  playerGzip: gzipPlayer,
  totalGzip: gzipWasm + gzipPlayer,
  bridgeBytes: bridgeBytes.length,
  bridgeGzip: gzipBridge,
  visCull,
  visNoCull,
  heapLeakBytes: heapAfter - heapBefore,
  avgFrameMs10k: +(dtMs / 500).toFixed(2),
});
