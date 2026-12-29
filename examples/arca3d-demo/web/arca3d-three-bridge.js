// Arca3D -> Three.js InstancedMesh Performance Bridge (~3 KB raw).
// Uses the exact same Arca3D v1 binary command buffer from Arca WASM to drive
// Three.js scenes with ZERO per-instance JS Object3D/Matrix4 allocations and
// ZERO redundant Three.js frustum culling.
(function (root) {
  'use strict';

  const ARCA3D_MAGIC = 0x33444341;
  const ARCA3D_VERSION = 1;
  const OP_CLEAR = 1;
  const OP_SET_CAMERA = 2;
  const OP_SET_LIGHT = 3;
  const OP_UPLOAD_MESH = 4;
  const OP_DRAW_INSTANCED = 5;

  function createArca3DThreeBridge(THREE, canvas, wasmMod, opts = {}) {
    const maxInstances = opts.maxInstances || 50000;
    const renderer = new THREE.WebGLRenderer({
      canvas,
      antialias: opts.antialias !== false,
      powerPreference: 'high-performance',
    });
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, opts.maxDpr || 1.5));

    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x090b12);
    scene.fog = new THREE.FogExp2(0x090b12, 0.011);

    const camera = new THREE.PerspectiveCamera(50.4, 16 / 9, 0.25, 280);
    const hemi = new THREE.HemisphereLight(0x6c8cff, 0x1a1d2b, 1.1);
    const dir = new THREE.DirectionalLight(0xfff5eb, 1.4);
    dir.position.set(11, 16, 8);
    scene.add(hemi, dir);

    const geometries = new Map();
    const batches = new Map();
    const invProj = new THREE.Matrix4();
    const vpMat = new THREE.Matrix4();
    const stats = { drawCalls: 0, totalInstances: 0, visibleInstances: 0, cmdBytes: 0, skippedFrame: false };

    function resize() {
      const w = Math.max(1, canvas.clientWidth);
      const h = Math.max(1, canvas.clientHeight);
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      return { width: canvas.width, height: canvas.height };
    }

    function uploadMesh(meshId, vertPtr, vertBytes, idxPtr, idxCount) {
      const vertCount = vertBytes / 32;
      const interleaved = new Float32Array(wasmMod.memory.buffer, vertPtr, vertCount * 8);
      const pos = new Float32Array(vertCount * 3);
      const nrm = new Float32Array(vertCount * 3);
      const uv = new Float32Array(vertCount * 2);
      for (let i = 0; i < vertCount; i++) {
        const s = i * 8;
        pos[i * 3 + 0] = interleaved[s + 0];
        pos[i * 3 + 1] = interleaved[s + 1];
        pos[i * 3 + 2] = interleaved[s + 2];
        nrm[i * 3 + 0] = interleaved[s + 3];
        nrm[i * 3 + 1] = interleaved[s + 4];
        nrm[i * 3 + 2] = interleaved[s + 5];
        uv[i * 2 + 0] = interleaved[s + 6];
        uv[i * 2 + 1] = interleaved[s + 7];
      }
      const idx = new Uint32Array(wasmMod.memory.buffer, idxPtr, idxCount);
      const geo = new THREE.BufferGeometry();
      geo.setAttribute('position', new THREE.BufferAttribute(pos, 3));
      geo.setAttribute('normal', new THREE.BufferAttribute(nrm, 3));
      geo.setAttribute('uv', new THREE.BufferAttribute(uv, 2));
      geo.setIndex(new THREE.BufferAttribute(new Uint32Array(idx), 1));
      geometries.set(meshId, geo);
    }

    function ensureBatch(meshId, minCap) {
      let b = batches.get(meshId);
      if (!b || b.cap < minCap) {
        if (b) {
          scene.remove(b.mesh);
          b.mesh.dispose();
        }
        const geo = geometries.get(meshId);
        if (!geo) return null;
        const cap = Math.max(minCap, meshId === 1 ? maxInstances : 32);
        const mat = new THREE.MeshStandardMaterial({
          color: 0xffffff,
          roughness: meshId === 4 ? 0.85 : 0.35,
          metalness: meshId === 3 ? 0.55 : 0.15,
        });
        const inst = new THREE.InstancedMesh(geo, mat, cap);
        inst.frustumCulled = false; // Arca WASM already performed frustum culling!
        inst.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
        // Allocate RGB instanceColor buffer once
        const colArr = new Float32Array(cap * 3);
        inst.instanceColor = new THREE.InstancedBufferAttribute(colArr, 3);
        inst.instanceColor.setUsage(THREE.DynamicDrawUsage);
        scene.add(inst);
        b = { mesh: inst, cap };
        batches.set(meshId, b);
      }
      return b;
    }

    function execute(cmdPtrBig) {
      const cmdPtr = Number(cmdPtrBig) >>> 0;
      const buf = wasmMod.memory.buffer;
      const u32 = new Uint32Array(buf, cmdPtr);
      const f32 = new Float32Array(buf, cmdPtr);
      if (u32[0] !== ARCA3D_MAGIC || u32[1] !== ARCA3D_VERSION) {
        throw new Error('Invalid Arca3D command buffer header');
      }
      const cmdCount = u32[2];
      stats.cmdBytes = u32[3];
      stats.totalInstances = u32[4];
      stats.visibleInstances = u32[5];
      if ((u32[6] & 1) === 0) {
        stats.drawCalls = 0;
        stats.skippedFrame = true;
        return stats;
      }
      stats.skippedFrame = false;

      let draws = 0;
      let c = 8;
      for (let i = 0; i < cmdCount; i++) {
        const op = u32[c];
        if (op === OP_CLEAR) {
          scene.background.setRGB(f32[c + 1], f32[c + 2], f32[c + 3]);
          c += 5;
        } else if (op === OP_SET_CAMERA) {
          vpMat.fromArray(f32, c + 1);
          camera.position.set(f32[c + 17], f32[c + 18], f32[c + 19]);
          camera.lookAt(0, 2.5, 0);
          camera.updateMatrixWorld();
          invProj.copy(camera.projectionMatrix);
          c += 22;
        } else if (op === OP_SET_LIGHT) {
          dir.position.set(f32[c + 1] * 30, f32[c + 2] * 30, f32[c + 3] * 30);
          dir.color.setRGB(f32[c + 4], f32[c + 5], f32[c + 6]);
          scene.fog.density = f32[c + 10];
          scene.fog.color.setRGB(f32[c + 11], f32[c + 12], f32[c + 13]);
          c += 14;
        } else if (op === OP_UPLOAD_MESH) {
          uploadMesh(u32[c + 1], u32[c + 2], u32[c + 3], u32[c + 4], u32[c + 5]);
          c += 6;
        } else if (op === OP_DRAW_INSTANCED) {
          const meshId = u32[c + 1];
          const count = u32[c + 2];
          const matPtr = u32[c + 3];
          const colPtr = u32[c + 4];
          const b = ensureBatch(meshId, count);
          if (b && count > 0) {
            const matSrc = new Float32Array(wasmMod.memory.buffer, matPtr, count * 16);
            b.mesh.instanceMatrix.array.set(matSrc, 0);
            b.mesh.instanceMatrix.needsUpdate = true;

            const colSrc = new Float32Array(wasmMod.memory.buffer, colPtr, count * 4);
            const colDst = b.mesh.instanceColor.array;
            for (let k = 0; k < count; k++) {
              colDst[k * 3 + 0] = colSrc[k * 4 + 0];
              colDst[k * 3 + 1] = colSrc[k * 4 + 1];
              colDst[k * 3 + 2] = colSrc[k * 4 + 2];
            }
            b.mesh.instanceColor.needsUpdate = true;
            b.mesh.count = count;
            draws++;
          }
          c += 5;
        }
      }

      renderer.render(scene, camera);
      stats.drawCalls = draws;
      return stats;
    }

    return { renderer, scene, camera, resize, execute, stats, dispose: () => renderer.dispose() };
  }

  root.createArca3DThreeBridge = createArca3DThreeBridge;
  if (typeof module !== 'undefined' && module.exports) {
    module.exports = { createArca3DThreeBridge };
  }
})(typeof window !== 'undefined' ? window : globalThis);
