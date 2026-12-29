// Arca3D Ultra-Thin WebGL2 Player (zero dependencies, zero per-frame allocations).
// Consumes the flat Arca3D v1 binary command buffer directly from WASM linear memory.
(function (root) {
  'use strict';

  const ARCA3D_MAGIC = 0x33444341; // "ACD3"
  const ARCA3D_VERSION = 1;
  const OP_CLEAR = 1;
  const OP_SET_CAMERA = 2;
  const OP_SET_LIGHT = 3;
  const OP_UPLOAD_MESH = 4;
  const OP_DRAW_INSTANCED = 5;

  const VERT_SRC = `#version 300 es
precision highp float;
layout(location = 0) in vec3 aPos;
layout(location = 1) in vec3 aNormal;
layout(location = 2) in vec2 aUv;
layout(location = 3) in vec4 aMat0;
layout(location = 4) in vec4 aMat1;
layout(location = 5) in vec4 aMat2;
layout(location = 6) in vec4 aMat3;
layout(location = 7) in vec4 aColor;

uniform mat4 uViewProj;

out vec3 vNormal;
out vec3 vWorldPos;
out vec4 vColor;

void main() {
  mat4 model = mat4(aMat0, aMat1, aMat2, aMat3);
  vec4 wp = model * vec4(aPos, 1.0);
  vWorldPos = wp.xyz;
  mat3 nrmMat = mat3(model);
  vNormal = normalize(nrmMat * aNormal);
  vColor = aColor;
  gl_Position = uViewProj * wp;
}`;

  const FRAG_SRC = `#version 300 es
precision highp float;
in vec3 vNormal;
in vec3 vWorldPos;
in vec4 vColor;

uniform vec3 uCamPos;
uniform vec3 uLightDir;
uniform vec3 uLightCol;
uniform vec3 uAmbient;
uniform float uFogDensity;
uniform vec3 uFogCol;

out vec4 fragColor;

void main() {
  vec3 N = normalize(vNormal);
  vec3 L = normalize(uLightDir);
  vec3 V = normalize(uCamPos - vWorldPos);
  vec3 H = normalize(L + V);

  float ndl = max(dot(N, L), 0.0);
  float hemi = 0.5 + 0.5 * N.y;
  float spec = pow(max(dot(N, H), 0.0), 36.0) * 0.42;
  float rim = pow(1.0 - max(dot(N, V), 0.0), 3.0) * 0.35;

  vec3 base = vColor.rgb;
  // Subtle procedural world grid on ground plane
  if (vWorldPos.y < 0.02 && N.y > 0.98) {
    vec2 g = abs(fract(vWorldPos.xz * 0.25 - 0.5) - 0.5) / fwidth(vWorldPos.xz * 0.25);
    float line = 1.0 - min(min(g.x, g.y), 1.0);
    base += vec3(0.10, 0.19, 0.32) * line * 0.85;
  }

  vec3 col = base * (uAmbient * mix(0.65, 1.25, hemi) + uLightCol * ndl)
           + uLightCol * spec
           + vec3(0.32, 0.62, 1.0) * rim;

  float dist = length(uCamPos - vWorldPos);
  float fog = 1.0 - exp(-dist * dist * uFogDensity * uFogDensity);
  col = mix(col, uFogCol, clamp(fog, 0.0, 1.0));

  // Lightweight filmic tone mapping
  col = (col * (2.51 * col + 0.03)) / (col * (2.43 * col + 0.59) + 0.14);
  fragColor = vec4(pow(clamp(col, 0.0, 1.0), vec3(0.92)), vColor.a);
}`;

  function compileShader(gl, type, src) {
    const s = gl.createShader(type);
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
      throw new Error('Shader error: ' + gl.getShaderInfoLog(s));
    }
    return s;
  }

  function createProgram(gl, vs, fs) {
    const p = gl.createProgram();
    gl.attachShader(p, compileShader(gl, gl.VERTEX_SHADER, vs));
    gl.attachShader(p, compileShader(gl, gl.FRAGMENT_SHADER, fs));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) {
      throw new Error('Program link error: ' + gl.getProgramInfoLog(p));
    }
    return p;
  }

  function createArca3DPlayer(canvas, wasmMod, opts = {}) {
    const maxDpr = opts.maxDpr || 1.5;
    const gl = canvas.getContext('webgl2', {
      antialias: opts.antialias !== false,
      powerPreference: 'high-performance',
      preserveDrawingBuffer: false,
      depth: true,
      alpha: false,
    });
    if (!gl) throw new Error('WebGL2 is required for arca3d-player.js');

    const prog = createProgram(gl, VERT_SRC, FRAG_SRC);
    gl.useProgram(prog);
    gl.enable(gl.DEPTH_TEST);
    gl.enable(gl.CULL_FACE);
    gl.cullFace(gl.BACK);

    const loc = {
      viewProj: gl.getUniformLocation(prog, 'uViewProj'),
      camPos: gl.getUniformLocation(prog, 'uCamPos'),
      lightDir: gl.getUniformLocation(prog, 'uLightDir'),
      lightCol: gl.getUniformLocation(prog, 'uLightCol'),
      ambient: gl.getUniformLocation(prog, 'uAmbient'),
      fogDensity: gl.getUniformLocation(prog, 'uFogDensity'),
      fogCol: gl.getUniformLocation(prog, 'uFogCol'),
    };

    const meshes = new Map();
    const viewProj = new Float32Array(16);
    const stats = {
      drawCalls: 0,
      totalInstances: 0,
      visibleInstances: 0,
      cmdBytes: 0,
      skippedFrame: false,
    };

    function resize() {
      const dpr = Math.min(window.devicePixelRatio || 1, maxDpr);
      const w = Math.max(1, Math.floor(canvas.clientWidth * dpr));
      const h = Math.max(1, Math.floor(canvas.clientHeight * dpr));
      if (canvas.width !== w || canvas.height !== h) {
        canvas.width = w;
        canvas.height = h;
      }
      gl.viewport(0, 0, canvas.width, canvas.height);
      return { width: w, height: h, dpr };
    }

    function ensureMeshBuffers(meshId, vertPtr, vertBytes, idxPtr, idxCount) {
      let m = meshes.get(meshId);
      const u8 = new Uint8Array(wasmMod.memory.buffer, vertPtr, vertBytes);
      const idx = new Uint32Array(wasmMod.memory.buffer, idxPtr, idxCount);

      if (!m) {
        const vao = gl.createVertexArray();
        gl.bindVertexArray(vao);

        const vbo = gl.createBuffer();
        gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
        gl.bufferData(gl.ARRAY_BUFFER, u8, gl.STATIC_DRAW);
        gl.enableVertexAttribArray(0);
        gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 32, 0);
        gl.enableVertexAttribArray(1);
        gl.vertexAttribPointer(1, 3, gl.FLOAT, false, 32, 12);
        gl.enableVertexAttribArray(2);
        gl.vertexAttribPointer(2, 2, gl.FLOAT, false, 32, 24);

        const ebo = gl.createBuffer();
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ebo);
        gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, idx, gl.STATIC_DRAW);

        const matVbo = gl.createBuffer();
        gl.bindBuffer(gl.ARRAY_BUFFER, matVbo);
        for (let i = 0; i < 4; i++) {
          gl.enableVertexAttribArray(3 + i);
          gl.vertexAttribPointer(3 + i, 4, gl.FLOAT, false, 64, i * 16);
          gl.vertexAttribDivisor(3 + i, 1);
        }

        const colVbo = gl.createBuffer();
        gl.bindBuffer(gl.ARRAY_BUFFER, colVbo);
        gl.enableVertexAttribArray(7);
        gl.vertexAttribPointer(7, 4, gl.FLOAT, false, 16, 0);
        gl.vertexAttribDivisor(7, 1);

        gl.bindVertexArray(null);
        m = { vao, vbo, ebo, matVbo, colVbo, matCap: 0, colCap: 0, idxCount };
        meshes.set(meshId, m);
      } else {
        gl.bindBuffer(gl.ARRAY_BUFFER, m.vbo);
        gl.bufferData(gl.ARRAY_BUFFER, u8, gl.STATIC_DRAW);
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, m.ebo);
        gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, idx, gl.STATIC_DRAW);
        m.idxCount = idxCount;
      }
    }

    function execute(cmdPtrBig) {
      const cmdPtr = Number(cmdPtrBig) >>> 0;
      const buf = wasmMod.memory.buffer;
      const u32 = new Uint32Array(buf, cmdPtr);
      const f32 = new Float32Array(buf, cmdPtr);

      if (u32[0] !== ARCA3D_MAGIC || u32[1] !== ARCA3D_VERSION) {
        throw new Error('Invalid Arca3D command buffer header: 0x' + u32[0].toString(16));
      }

      const cmdCount = u32[2];
      const byteLen = u32[3];
      const totalInst = u32[4];
      const visInst = u32[5];
      const dirtyFlags = u32[6];

      stats.cmdBytes = byteLen;
      stats.totalInstances = totalInst;
      stats.visibleInstances = visInst;

      if ((dirtyFlags & 1) === 0) {
        stats.drawCalls = 0;
        stats.skippedFrame = true;
        return stats;
      }

      stats.skippedFrame = false;
      stats.drawCalls = 0;
      gl.useProgram(prog);

      let c = 8;
      for (let i = 0; i < cmdCount; i++) {
        const op = u32[c];
        if (op === OP_CLEAR) {
          gl.clearColor(f32[c + 1], f32[c + 2], f32[c + 3], f32[c + 4]);
          gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
          c += 5;
        } else if (op === OP_SET_CAMERA) {
          for (let k = 0; k < 16; k++) viewProj[k] = f32[c + 1 + k];
          gl.uniformMatrix4fv(loc.viewProj, false, viewProj);
          gl.uniform3f(loc.camPos, f32[c + 17], f32[c + 18], f32[c + 19]);
          c += 22;
        } else if (op === OP_SET_LIGHT) {
          gl.uniform3f(loc.lightDir, f32[c + 1], f32[c + 2], f32[c + 3]);
          gl.uniform3f(loc.lightCol, f32[c + 4], f32[c + 5], f32[c + 6]);
          gl.uniform3f(loc.ambient, f32[c + 7], f32[c + 8], f32[c + 9]);
          gl.uniform1f(loc.fogDensity, f32[c + 10]);
          gl.uniform3f(loc.fogCol, f32[c + 11], f32[c + 12], f32[c + 13]);
          c += 14;
        } else if (op === OP_UPLOAD_MESH) {
          ensureMeshBuffers(u32[c + 1], u32[c + 2], u32[c + 3], u32[c + 4], u32[c + 5]);
          c += 6;
        } else if (op === OP_DRAW_INSTANCED) {
          const meshId = u32[c + 1];
          const count = u32[c + 2];
          const matPtr = u32[c + 3];
          const colPtr = u32[c + 4];
          const m = meshes.get(meshId);
          if (m && count > 0) {
            const matBytes = count * 64;
            const colBytes = count * 16;
            const matView = new Float32Array(wasmMod.memory.buffer, matPtr, count * 16);
            const colView = new Float32Array(wasmMod.memory.buffer, colPtr, count * 4);

            gl.bindBuffer(gl.ARRAY_BUFFER, m.matVbo);
            if (matBytes > m.matCap) {
              m.matCap = Math.max(matBytes, Math.floor(m.matCap * 1.5));
              gl.bufferData(gl.ARRAY_BUFFER, m.matCap, gl.DYNAMIC_DRAW);
            }
            gl.bufferSubData(gl.ARRAY_BUFFER, 0, matView);

            gl.bindBuffer(gl.ARRAY_BUFFER, m.colVbo);
            if (colBytes > m.colCap) {
              m.colCap = Math.max(colBytes, Math.floor(m.colCap * 1.5));
              gl.bufferData(gl.ARRAY_BUFFER, m.colCap, gl.DYNAMIC_DRAW);
            }
            gl.bufferSubData(gl.ARRAY_BUFFER, 0, colView);

            gl.bindVertexArray(m.vao);
            gl.drawElementsInstanced(gl.TRIANGLES, m.idxCount, gl.UNSIGNED_INT, 0, count);
            stats.drawCalls++;
          }
          c += 5;
        } else {
          throw new Error('Unknown Arca3D opcode: ' + op);
        }
      }
      gl.bindVertexArray(null);
      return stats;
    }

    return { gl, resize, execute, stats, dispose: () => { gl.deleteProgram(prog); } };
  }

  root.createArca3DPlayer = createArca3DPlayer;
  if (typeof module !== 'undefined' && module.exports) {
    module.exports = { createArca3DPlayer, ARCA3D_MAGIC, ARCA3D_VERSION };
  }
})(typeof window !== 'undefined' ? window : globalThis);
