// ArcaNativeRenderer — Drop-in native Apple Metal renderer for vanilla Three.js (`ACD3 v2+`).
// Writes directly into Arca's zero-copy 64 MiB linear arena (__arca.memory) with 0 bytes per-frame leak.
// Supports:
//  - THREE.Scene, PerspectiveCamera, OrthographicCamera
//  - THREE.Mesh, THREE.InstancedMesh (1 draw call!), THREE.SkinnedMesh (GPU bone skinning!)
//  - THREE.Line, THREE.LineSegments
//  - MeshStandardMaterial, MeshPhysicalMaterial, MeshBasicMaterial, MeshPhongMaterial, MeshToonMaterial
//  - DataTexture (RGBA8) & encoded PNG/JPEG textures (decoded natively via Apple ImageIO!) + normalMap
//  - DirectionalLight (2048x2048 PCF soft shadows), HemisphereLight, AmbientLight, PointLight (up to 8), FogExp2
//  - Built-in binary glTF 2.0 (.glb) loader (`ArcaGLBLoader`) + interactive `ArcaOrbitControls`
(function (g) {
  'use strict';

  const MAGIC = 0x33444341;
  const VER = 2;
  const OP_CLEAR = 1;
  const OP_SET_CAMERA = 2;
  const OP_SET_LIGHTS = 3;
  const OP_UPLOAD_MESH = 4;
  const OP_UPLOAD_TEXTURE = 5;
  const OP_UPLOAD_MATERIALS = 6;
  const OP_DRAW_INSTANCED_PBR = 7;
  const OP_DRAW_LINES = 8;
  const OP_UPLOAD_SKIN = 9;
  const OP_SET_BONES = 10;

  // Math helpers (column-major Float32Array[16], zero GC)
  function mulMat4(out, a, b) {
    for (let col = 0; col < 4; col++) {
      const b0 = b[col * 4], b1 = b[col * 4 + 1], b2 = b[col * 4 + 2], b3 = b[col * 4 + 3];
      out[col * 4 + 0] = a[0] * b0 + a[4] * b1 + a[8] * b2 + a[12] * b3;
      out[col * 4 + 1] = a[1] * b0 + a[5] * b1 + a[9] * b2 + a[13] * b3;
      out[col * 4 + 2] = a[2] * b0 + a[6] * b1 + a[10] * b2 + a[14] * b3;
      out[col * 4 + 3] = a[3] * b0 + a[7] * b1 + a[11] * b2 + a[15] * b3;
    }
    return out;
  }

  function buildOrthoLookAtZO(out, ex, ey, ez, tx, ty, tz, halfW, halfH, near, far) {
    let zx = ex - tx, zy = ey - ty, zz = ez - tz;
    let zl = Math.hypot(zx, zy, zz) || 1;
    zx /= zl; zy /= zl; zz /= zl;
    let ux = 0, uy = 1, uz = 0;
    if (Math.abs(zy) > 0.98) { ux = 0; uy = 0; uz = 1; }
    let xx = uy * zz - uz * zy, xy = uz * zx - ux * zz, xz = ux * zy - uy * zx;
    let xl = Math.hypot(xx, xy, xz) || 1;
    xx /= xl; xy /= xl; xz /= xl;
    let yx = zy * xz - zz * xy, yy = zz * xx - zx * xz, yz = zx * xy - zy * xx;
    const V = new Float32Array([
      xx, yx, zx, 0,
      xy, yy, zy, 0,
      xz, yz, zz, 0,
      -(xx * ex + xy * ey + xz * ez),
      -(yx * ex + yy * ey + yz * ez),
      -(zx * ex + zy * ey + zz * ez),
      1
    ]);
    const rl = 1 / (halfW * 2), tb = 1 / (halfH * 2), fn = 1 / (far - near);
    const P = new Float32Array([
      2 * rl, 0, 0, 0,
      0, 2 * tb, 0, 0,
      0, 0, -fn, 0,
      0, 0, -near * fn, 1
    ]);
    return mulMat4(out, P, V);
  }

  function packRGBA(r, g, b, a) {
    const cr = Math.max(0, Math.min(255, Math.round(r * 255)));
    const cg = Math.max(0, Math.min(255, Math.round(g * 255)));
    const cb = Math.max(0, Math.min(255, Math.round(b * 255)));
    const ca = Math.max(0, Math.min(255, Math.round(a * 255)));
    return (((cr << 24) | (cg << 16) | (cb << 8) | ca) >>> 0);
  }

  class ArcaNativeRenderer {
    constructor(params = {}) {
      this.domElement = g.__arca_canvas || {};
      this.shadowMap = { enabled: true, type: 2 };
      this._width = __arca.vpWidth();
      this._height = __arca.vpHeight();
      this._pixelRatio = 2;
      this._clearColor = [0.06, 0.075, 0.11, 1.0];
      this.info = { render: { calls: 0, triangles: 0, instances: 0, meshes: 0, textures: 0 } };

      // Zero-copy views into Arca's 64 MiB native mmap linear arena!
      this._mem = __arca.memory;
      this._u8 = new Uint8Array(this._mem);
      this._u32 = new Uint32Array(this._mem);
      this._f32 = new Float32Array(this._mem);

      // Persistent GPU asset registries (uploaded ONCE, cached across frames)
      this._meshIds = new Map();
      this._meshTris = new Map();
      this._skinUploaded = new Set();
      this._texIds = new Map();
      this._nextMeshId = 1;
      this._nextTexId = 1;
      this._pendingUploads = [];
      this._vpMat = new Float32Array(16);
      this._tmpMat = new Float32Array(16);
      this._shadowVP = new Float32Array(16);
      this._frameMark = 0;
    }

    setSize(w, h) { this._width = w; this._height = h; }
    setPixelRatio(r) { this._pixelRatio = r; }
    setClearColor(color, alpha = 1.0) {
      if (typeof color === 'number') {
        this._clearColor = [((color >> 16) & 255) / 255, ((color >> 8) & 255) / 255, (color & 255) / 255, alpha];
      } else if (color && typeof color.r === 'number') {
        this._clearColor = [color.r, color.g, color.b, alpha];
      }
    }
    getSize(target) {
      if (target) { target.x = this._width; target.y = this._height; return target; }
      return { width: this._width, height: this._height };
    }
    dispose() {}

    _ensureTexture(tex) {
      if (!tex) return 0;
      const key = tex.uuid || tex;
      let id = this._texIds.get(key);
      if (id && !tex.needsUpdate) return id;
      if (!id) {
        if (this._nextTexId >= 255) return 0;
        id = this._nextTexId++;
        this._texIds.set(key, id);
      }
      tex.needsUpdate = false;

      const img = tex.image || {};
      const encBytes = img.encodedBytes || (tex.userData && tex.userData.encodedBytes);
      if (encBytes && encBytes.byteLength > 0) {
        const u8 = encBytes instanceof Uint8Array ? encBytes : new Uint8Array(encBytes);
        const off = __arca.alloc(u8.byteLength);
        this._u8.set(u8, off);
        this._pendingUploads.push({ op: OP_UPLOAD_TEXTURE, id, w: 0, h: 0, fmt: 1, off, len: u8.byteLength });
        return id;
      }
      const data = img.data;
      const w = img.width || 0, h = img.height || 0;
      if (data && w > 0 && h > 0) {
        const bytes = w * h * 4;
        const off = __arca.alloc(bytes);
        if (data.length === bytes) {
          this._u8.set(data, off);
        } else if (data.length === w * h * 3) {
          // Promote RGB -> RGBA8
          for (let i = 0, j = 0; i < data.length; i += 3, j += 4) {
            this._u8[off + j + 0] = data[i + 0];
            this._u8[off + j + 1] = data[i + 1];
            this._u8[off + j + 2] = data[i + 2];
            this._u8[off + j + 3] = 255;
          }
        }
        this._pendingUploads.push({ op: OP_UPLOAD_TEXTURE, id, w, h, fmt: 0, off, len: bytes });
        return id;
      }
      return 0;
    }

    _ensureGeometry(geom) {
      if (!geom || !geom.attributes || !geom.attributes.position) return 0;
      const key = geom.uuid || geom;
      let id = this._meshIds.get(key);
      const posAttr = geom.attributes.position;
      const vcount = posAttr.count;
      if (!id || geom._arcaNeedsUpload) {
        if (!id) {
          id = this._nextMeshId++;
          this._meshIds.set(key, id);
        }
        geom._arcaNeedsUpload = false;
        const nrmAttr = geom.attributes.normal;
        const uvAttr = geom.attributes.uv;
        const idxAttr = geom.index;
        const icount = idxAttr ? idxAttr.count : vcount;

        const vOff = __arca.alloc(vcount * 32);
        const iOff = __arca.alloc(icount * 4);
        const vf = this._f32;
        const vu = this._u32;
        const vb = vOff >>> 2;
        const ib = iOff >>> 2;

        const pa = posAttr.array;
        const na = nrmAttr ? nrmAttr.array : null;
        const ua = uvAttr ? uvAttr.array : null;
        for (let i = 0; i < vcount; i++) {
          const o = vb + i * 8;
          vf[o + 0] = pa[i * 3 + 0];
          vf[o + 1] = pa[i * 3 + 1];
          vf[o + 2] = pa[i * 3 + 2];
          if (na) {
            vf[o + 3] = na[i * 3 + 0];
            vf[o + 4] = na[i * 3 + 1];
            vf[o + 5] = na[i * 3 + 2];
          } else {
            vf[o + 3] = 0; vf[o + 4] = 1; vf[o + 5] = 0;
          }
          if (ua) {
            vf[o + 6] = ua[i * 2 + 0];
            vf[o + 7] = 1.0 - ua[i * 2 + 1]; // OpenGL/Three.js v=1 top -> Metal v=0 top!
          } else {
            vf[o + 6] = 0; vf[o + 7] = 0;
          }
        }
        if (idxAttr) {
          const ia = idxAttr.array;
          for (let i = 0; i < icount; i++) vu[ib + i] = ia[i];
        } else {
          for (let i = 0; i < icount; i++) vu[ib + i] = i;
        }
        // Compute flat/smooth normals if geometry didn't provide them
        if (!na) {
          for (let i = 0; i < vcount; i++) { vf[vb + i * 8 + 3] = 0; vf[vb + i * 8 + 4] = 0; vf[vb + i * 8 + 5] = 0; }
          for (let t = 0; t + 2 < icount; t += 3) {
            const a = vu[ib + t] * 8 + vb, b = vu[ib + t + 1] * 8 + vb, c = vu[ib + t + 2] * 8 + vb;
            const e1x = vf[b] - vf[a], e1y = vf[b + 1] - vf[a + 1], e1z = vf[b + 2] - vf[a + 2];
            const e2x = vf[c] - vf[a], e2y = vf[c + 1] - vf[a + 1], e2z = vf[c + 2] - vf[a + 2];
            const nx = e1y * e2z - e1z * e2y, ny = e1z * e2x - e1x * e2z, nz = e1x * e2y - e1y * e2x;
            vf[a + 3] += nx; vf[a + 4] += ny; vf[a + 5] += nz;
            vf[b + 3] += nx; vf[b + 4] += ny; vf[b + 5] += nz;
            vf[c + 3] += nx; vf[c + 4] += ny; vf[c + 5] += nz;
          }
          for (let i = 0; i < vcount; i++) {
            const o = vb + i * 8;
            const l = Math.hypot(vf[o + 3], vf[o + 4], vf[o + 5]) || 1;
            vf[o + 3] /= l; vf[o + 4] /= l; vf[o + 5] /= l;
          }
        }
        this._meshTris.set(id, Math.floor(icount / 3));
        this._pendingUploads.push({ op: OP_UPLOAD_MESH, id, vOff, vbytes: vcount * 32, iOff, icount });
      }

      // Optional GPU skinning vertex attributes (skinIndex + skinWeight)
      if (!this._skinUploaded.has(id) && geom.attributes.skinIndex && geom.attributes.skinWeight) {
        this._skinUploaded.add(id);
        const si = geom.attributes.skinIndex.array;
        const sw = geom.attributes.skinWeight.array;
        const sOff = __arca.alloc(vcount * 32);
        const sb = sOff >>> 2;
        const vf = this._f32;
        for (let i = 0; i < vcount; i++) {
          const o = sb + i * 8;
          vf[o + 0] = si[i * 4 + 0]; vf[o + 1] = si[i * 4 + 1]; vf[o + 2] = si[i * 4 + 2]; vf[o + 3] = si[i * 4 + 3];
          vf[o + 4] = sw[i * 4 + 0]; vf[o + 5] = sw[i * 4 + 1]; vf[o + 6] = sw[i * 4 + 2]; vf[o + 7] = sw[i * 4 + 3];
        }
        this._pendingUploads.push({ op: OP_UPLOAD_SKIN, id, sOff, sbytes: vcount * 32 });
      }
      return id;
    }

    render(scene, camera) {
      if (!scene || !camera) return;
      if (scene.updateMatrixWorld) scene.updateMatrixWorld(true);
      if (camera.updateMatrixWorld) camera.updateMatrixWorld(true);
      if (camera.matrixWorldInverse && camera.matrixWorld) {
        if (camera.matrixWorldInverse.copy) camera.matrixWorldInverse.copy(camera.matrixWorld).invert();
      }

      // 1. Collect scene lights, meshes, instanced meshes, skinned meshes, and lines
      let sunDir = [0.45, 0.78, 0.58], sunCol = [1, 0.97, 0.94], sunInt = 2.6, sunShadowDist = 9.0;
      let skyCol = [0.35, 0.42, 0.56], gndCol = [0.14, 0.14, 0.18];
      let ambAdd = [0, 0, 0];
      const pointLights = [];
      const staticBatches = new Map();
      const customDraws = [];
      const lineVerts = []; // flat [x,y,z,rgba,...]

      // Pre-ensure persistent GPU geometry & texture uploads BEFORE taking the per-frame scratch mark!
      const matList = [];
      const matMap = new Map();
      const registerMaterial = (m, isSkinned) => {
        const mKey = (m ? (m.uuid || m) : 'default') + (isSkinned ? ':sk' : '');
        let idx = matMap.get(mKey);
        if (idx !== undefined) return idx;
        idx = matList.length;
        matMap.set(mKey, idx);
        const col = (m && m.color) ? m.color : { r: 0.82, g: 0.84, b: 0.88 };
        const em = (m && m.emissive) ? m.emissive : { r: 0, g: 0, b: 0 };
        const aTex = m && m.map ? this._ensureTexture(m.map) : 0;
        const nTex = m && m.normalMap ? this._ensureTexture(m.normalMap) : 0;
        let flags = 0;
        if (m && m.side === 2) flags |= 1; // DoubleSide
        if (m && m.isMeshBasicMaterial) flags |= 2; // Unlit
        else flags |= 8; // Receive shadows
        if (m && m.isMeshToonMaterial) flags |= 32; // Anime Toon!
        const ud = (m && m.userData) || {};
        if (ud.arcaGroundGrid) flags |= 16;
        if (ud.arcaSurface) flags |= ((ud.arcaSurface & 15) << 8);
        if (aTex > 0) flags |= ((aTex & 255) << 12);
        if (nTex > 0) flags |= ((nTex & 255) << 20);
        if (isSkinned) flags |= (1 << 28);
        matList.push({
          albedo: [col.r, col.g, col.b, (m && m.opacity !== undefined) ? m.opacity : 1.0],
          metallic: (m && m.metalness !== undefined) ? m.metalness : (m && m.isMeshPhongMaterial ? 0.15 : 0.05),
          roughness: (m && m.roughness !== undefined) ? m.roughness : 0.55,
          ao: (m && m.aoMapIntensity !== undefined) ? m.aoMapIntensity : 1.0,
          flags: flags >>> 0,
          emissive: [em.r, em.g, em.b, (m && m.emissiveIntensity !== undefined) ? m.emissiveIntensity : (em.r + em.g + em.b > 0 ? 1.0 : 0.0)],
          wireframe: !!(m && m.wireframe)
        });
        return idx;
      };

      const visit = (obj) => {
        if (!obj || obj.visible === false) return;
        if (obj.isDirectionalLight) {
          const e = obj.matrixWorld.elements;
          let dx = e[12], dy = e[13], dz = e[14];
          if (obj.target && obj.target.matrixWorld) {
            const te = obj.target.matrixWorld.elements;
            dx -= te[12]; dy -= te[13]; dz -= te[14];
          }
          const l = Math.hypot(dx, dy, dz) || 1;
          sunDir = [dx / l, dy / l, dz / l];
          sunCol = [obj.color.r, obj.color.g, obj.color.b];
          sunInt = obj.intensity !== undefined ? obj.intensity : 2.5;
          if (obj.shadow && obj.shadow.camera && obj.shadow.camera.right) sunShadowDist = Math.abs(obj.shadow.camera.right);
        } else if (obj.isHemisphereLight) {
          const k = obj.intensity !== undefined ? obj.intensity : 1.0;
          skyCol = [obj.color.r * k, obj.color.g * k, obj.color.b * k];
          const gc = obj.groundColor || { r: 0.15, g: 0.15, b: 0.18 };
          gndCol = [gc.r * k, gc.g * k, gc.b * k];
        } else if (obj.isAmbientLight) {
          const k = obj.intensity !== undefined ? obj.intensity : 1.0;
          ambAdd[0] += obj.color.r * k; ambAdd[1] += obj.color.g * k; ambAdd[2] += obj.color.b * k;
        } else if (obj.isPointLight && pointLights.length < 8) {
          const e = obj.matrixWorld.elements;
          pointLights.push({
            pos: [e[12], e[13], e[14]],
            radius: (obj.distance && obj.distance > 0) ? obj.distance : 12.0,
            col: [obj.color.r, obj.color.g, obj.color.b],
            intensity: obj.intensity !== undefined ? obj.intensity : 2.0
          });
        } else if (obj.isSkinnedMesh && obj.geometry) {
          const gid = this._ensureGeometry(obj.geometry);
          const mat = Array.isArray(obj.material) ? obj.material[0] : obj.material;
          const mid = registerMaterial(mat, true);
          if (gid > 0 && obj.skeleton) {
            if (obj.skeleton.update) obj.skeleton.update();
            customDraws.push({
              kind: 'skinned', gid, mid,
              castShadow: obj.castShadow !== false,
              wireframe: !!(mat && mat.wireframe),
              worldMat: obj.matrixWorld.elements,
              bones: obj.skeleton.boneMatrices,
              boneCount: obj.skeleton.bones ? obj.skeleton.bones.length : 0
            });
          }
        } else if (obj.isInstancedMesh && obj.geometry && obj.count > 0) {
          const gid = this._ensureGeometry(obj.geometry);
          const mat = Array.isArray(obj.material) ? obj.material[0] : obj.material;
          const mid = registerMaterial(mat, false);
          if (gid > 0) {
            customDraws.push({
              kind: 'instanced', gid, mid,
              castShadow: obj.castShadow !== false,
              wireframe: !!(mat && mat.wireframe),
              count: obj.count,
              worldMat: obj.matrixWorld.elements,
              instMats: obj.instanceMatrix.array,
              instCols: obj.instanceColor ? obj.instanceColor.array : null
            });
          }
        } else if (obj.isMesh && obj.geometry) {
          const gid = this._ensureGeometry(obj.geometry);
          const mat = Array.isArray(obj.material) ? obj.material[0] : obj.material;
          const mid = registerMaterial(mat, false);
          if (gid > 0) {
            const dflags = (obj.castShadow !== false ? 1 : 0) | ((mat && mat.wireframe) ? 2 : 0);
            const bKey = `${gid}:${mid}:${dflags}`;
            let batch = staticBatches.get(bKey);
            if (!batch) { batch = { gid, mid, dflags, mats: [] }; staticBatches.set(bKey, batch); }
            batch.mats.push(obj.matrixWorld.elements);
          }
        } else if ((obj.isLine || obj.isLineSegments) && obj.geometry && obj.geometry.attributes && obj.geometry.attributes.position) {
          const pa = obj.geometry.attributes.position.array;
          const cnt = obj.geometry.attributes.position.count;
          const m = obj.matrixWorld.elements;
          const lc = (obj.material && obj.material.color) ? obj.material.color : { r: 1, g: 1, b: 1 };
          const rgba = packRGBA(lc.r, lc.g, lc.b, 1.0);
          const pushPt = (idx) => {
            const x = pa[idx * 3], y = pa[idx * 3 + 1], z = pa[idx * 3 + 2];
            lineVerts.push(
              m[0] * x + m[4] * y + m[8] * z + m[12],
              m[1] * x + m[5] * y + m[9] * z + m[13],
              m[2] * x + m[6] * y + m[10] * z + m[14],
              rgba
            );
          };
          if (obj.isLineSegments) {
            for (let i = 0; i + 1 < cnt; i += 2) { pushPt(i); pushPt(i + 1); }
          } else {
            for (let i = 0; i + 1 < cnt; i++) { pushPt(i); pushPt(i + 1); }
          }
        }
        if (obj.children) {
          for (let i = 0; i < obj.children.length; i++) visit(obj.children[i]);
        }
      };
      visit(scene);
      if (matList.length === 0) registerMaterial(null, false);

      // 2. Take O(1) scratch arena mark for ALL per-frame transient GPU buffers (0-byte leak!)
      const frameMark = __arca.mark();
      const u32 = this._u32;
      const f32 = this._f32;

      // Pack LightRig (100 f32 words = 400 bytes)
      const lightOff = __arca.alloc(400);
      const lb = lightOff >>> 2;
      f32.fill(0, lb, lb + 100);
      f32[lb + 0] = sunDir[0]; f32[lb + 1] = sunDir[1]; f32[lb + 2] = sunDir[2]; f32[lb + 3] = sunInt;
      let fogD = 0.0, fogR = this._clearColor[0], fogG = this._clearColor[1], fogB = this._clearColor[2];
      if (scene.background && typeof scene.background.r === 'number') {
        fogR = scene.background.r; fogG = scene.background.g; fogB = scene.background.b;
      }
      if (scene.fog) {
        fogD = scene.fog.density !== undefined ? scene.fog.density : (scene.fog.far ? 1.5 / scene.fog.far : 0.01);
        if (scene.fog.color) { fogR = scene.fog.color.r; fogG = scene.fog.color.g; fogB = scene.fog.color.b; }
      }
      f32[lb + 4] = sunCol[0]; f32[lb + 5] = sunCol[1]; f32[lb + 6] = sunCol[2]; f32[lb + 7] = fogD;
      f32[lb + 8] = skyCol[0] + ambAdd[0]; f32[lb + 9] = skyCol[1] + ambAdd[1]; f32[lb + 10] = skyCol[2] + ambAdd[2];
      u32[lb + 11] = pointLights.length;
      f32[lb + 12] = gndCol[0] + ambAdd[0]; f32[lb + 13] = gndCol[1] + ambAdd[1]; f32[lb + 14] = gndCol[2] + ambAdd[2];
      f32[lb + 15] = 0.0018; // shadow bias
      f32[lb + 16] = fogR; f32[lb + 17] = fogG; f32[lb + 18] = fogB; f32[lb + 19] = 0;

      buildOrthoLookAtZO(this._shadowVP, sunDir[0] * 14, sunDir[1] * 14, sunDir[2] * 14, 0, 1.0, 0, sunShadowDist, sunShadowDist, 0.5, 36.0);
      f32.set(this._shadowVP, lb + 20);
      for (let i = 0; i < pointLights.length; i++) {
        const pl = pointLights[i];
        const pb = lb + 36 + i * 8;
        f32[pb + 0] = pl.pos[0]; f32[pb + 1] = pl.pos[1]; f32[pb + 2] = pl.pos[2]; f32[pb + 3] = pl.radius;
        f32[pb + 4] = pl.col[0]; f32[pb + 5] = pl.col[1]; f32[pb + 6] = pl.col[2]; f32[pb + 7] = pl.intensity;
      }

      // Pack MaterialTable (48 bytes * matList.length)
      const matOff = __arca.alloc(matList.length * 48);
      const mb = matOff >>> 2;
      for (let i = 0; i < matList.length; i++) {
        const m = matList[i], o = mb + i * 12;
        f32[o + 0] = m.albedo[0]; f32[o + 1] = m.albedo[1]; f32[o + 2] = m.albedo[2]; f32[o + 3] = m.albedo[3];
        f32[o + 4] = m.metallic;  f32[o + 5] = m.roughness; f32[o + 6] = m.ao;        u32[o + 7] = m.flags;
        f32[o + 8] = m.emissive[0]; f32[o + 9] = m.emissive[1]; f32[o + 10] = m.emissive[2]; f32[o + 11] = m.emissive[3];
      }

      // Convert Three.js OpenGL NDC [-1, 1] camera VP -> Metal NDC [0, 1]
      mulMat4(this._vpMat, camera.projectionMatrix.elements, camera.matrixWorldInverse.elements);
      for (let col = 0; col < 4; col++) {
        this._vpMat[col * 4 + 2] = 0.5 * this._vpMat[col * 4 + 2] + 0.5 * this._vpMat[col * 4 + 3];
      }
      const ce = camera.matrixWorld.elements;

      // Allocate ACD3 v2 command buffer (64 KB transient)
      const cmdOff = __arca.alloc(65536);
      let c = (cmdOff >>> 2) + 8;
      let cmdCount = 0;
      let totalDraws = 0, totalInst = 0, totalTris = 0;

      // OP_CLEAR
      let bg = this._clearColor;
      if (scene.background && typeof scene.background.r === 'number') {
        bg = [scene.background.r, scene.background.g, scene.background.b, 1.0];
      }
      u32[c + 0] = OP_CLEAR; f32[c + 1] = bg[0]; f32[c + 2] = bg[1]; f32[c + 3] = bg[2]; f32[c + 4] = bg[3];
      c += 5; cmdCount++;

      // OP_SET_CAMERA
      u32[c + 0] = OP_SET_CAMERA;
      f32.set(this._vpMat, c + 1);
      f32[c + 17] = ce[12]; f32[c + 18] = ce[13]; f32[c + 19] = ce[14];
      f32[c + 20] = camera.near || 0.1; f32[c + 21] = camera.far || 200.0;
      c += 22; cmdCount++;

      // OP_SET_LIGHTS
      u32[c + 0] = OP_SET_LIGHTS;
      __arca.writePtr64((c + 1) * 4, lightOff);
      c += 3; cmdCount++;

      // Pending persistent GPU uploads (meshes, textures, skin buffers)
      for (let i = 0; i < this._pendingUploads.length; i++) {
        const up = this._pendingUploads[i];
        if (up.op === OP_UPLOAD_MESH) {
          u32[c + 0] = OP_UPLOAD_MESH; u32[c + 1] = up.id;
          __arca.writePtr64((c + 2) * 4, up.vOff); u32[c + 4] = up.vbytes;
          __arca.writePtr64((c + 5) * 4, up.iOff); u32[c + 7] = up.icount;
          c += 8; cmdCount++;
        } else if (up.op === OP_UPLOAD_TEXTURE) {
          u32[c + 0] = OP_UPLOAD_TEXTURE; u32[c + 1] = up.id; u32[c + 2] = up.w; u32[c + 3] = up.h; u32[c + 4] = up.fmt;
          __arca.writePtr64((c + 5) * 4, up.off); u32[c + 7] = up.len;
          c += 8; cmdCount++;
        } else if (up.op === OP_UPLOAD_SKIN) {
          u32[c + 0] = OP_UPLOAD_SKIN; u32[c + 1] = up.id;
          __arca.writePtr64((c + 2) * 4, up.sOff); u32[c + 4] = up.sbytes;
          c += 5; cmdCount++;
        }
      }
      this._pendingUploads.length = 0;

      // OP_UPLOAD_MATERIALS
      u32[c + 0] = OP_UPLOAD_MATERIALS; u32[c + 1] = matList.length;
      __arca.writePtr64((c + 2) * 4, matOff);
      c += 4; cmdCount++;

      // Emit auto-batched static THREE.Mesh draws
      for (const batch of staticBatches.values()) {
        const n = batch.mats.length;
        const mOff = __arca.alloc(n * 64);
        const cOff = __arca.alloc(n * 16);
        const mb2 = mOff >>> 2, cb2 = cOff >>> 2;
        for (let i = 0; i < n; i++) {
          f32.set(batch.mats[i], mb2 + i * 16);
          f32[cb2 + i * 4 + 0] = 1; f32[cb2 + i * 4 + 1] = 1; f32[cb2 + i * 4 + 2] = 1; f32[cb2 + i * 4 + 3] = 1;
        }
        u32[c + 0] = OP_DRAW_INSTANCED_PBR; u32[c + 1] = batch.gid; u32[c + 2] = batch.mid; u32[c + 3] = n; u32[c + 4] = batch.dflags;
        __arca.writePtr64((c + 5) * 4, mOff);
        __arca.writePtr64((c + 7) * 4, cOff);
        c += 9; cmdCount++; totalDraws++; totalInst += n; totalTris += (this._meshTris.get(batch.gid) || 0) * n;
      }

      // Emit InstancedMesh & SkinnedMesh draws
      for (let i = 0; i < customDraws.length; i++) {
        const d = customDraws[i];
        const dflags = (d.castShadow ? 1 : 0) | (d.wireframe ? 2 : 0);
        if (d.kind === 'instanced') {
          const n = d.count;
          const mOff = __arca.alloc(n * 64);
          const cOff = __arca.alloc(n * 16);
          const mb2 = mOff >>> 2, cb2 = cOff >>> 2;
          const wm = d.worldMat;
          const isIdent = wm[0] === 1 && wm[5] === 1 && wm[10] === 1 && wm[15] === 1 && wm[12] === 0 && wm[13] === 0 && wm[14] === 0;
          if (isIdent) {
            f32.set(d.instMats.subarray(0, n * 16), mb2);
          } else {
            for (let k = 0; k < n; k++) {
              mulMat4(this._tmpMat, wm, d.instMats.subarray(k * 16, k * 16 + 16));
              f32.set(this._tmpMat, mb2 + k * 16);
            }
          }
          if (d.instCols) {
            for (let k = 0; k < n; k++) {
              f32[cb2 + k * 4 + 0] = d.instCols[k * 3 + 0];
              f32[cb2 + k * 4 + 1] = d.instCols[k * 3 + 1];
              f32[cb2 + k * 4 + 2] = d.instCols[k * 3 + 2];
              f32[cb2 + k * 4 + 3] = 1.0;
            }
          } else {
            for (let k = 0; k < n * 4; k++) f32[cb2 + k] = 1.0;
          }
          u32[c + 0] = OP_DRAW_INSTANCED_PBR; u32[c + 1] = d.gid; u32[c + 2] = d.mid; u32[c + 3] = n; u32[c + 4] = dflags;
          __arca.writePtr64((c + 5) * 4, mOff);
          __arca.writePtr64((c + 7) * 4, cOff);
          c += 9; cmdCount++; totalDraws++; totalInst += n; totalTris += (this._meshTris.get(d.gid) || 0) * n;
        } else if (d.kind === 'skinned' && d.bones && d.boneCount > 0) {
          const bc = Math.min(d.boneCount, 128);
          const bOff = __arca.alloc(bc * 64);
          f32.set(d.bones.subarray(0, bc * 16), bOff >>> 2);
          u32[c + 0] = OP_SET_BONES; u32[c + 1] = bc;
          __arca.writePtr64((c + 2) * 4, bOff);
          c += 4; cmdCount++;

          const mOff = __arca.alloc(64);
          const cOff = __arca.alloc(16);
          f32.set(d.worldMat, mOff >>> 2);
          const cb2 = cOff >>> 2;
          f32[cb2] = 1; f32[cb2 + 1] = 1; f32[cb2 + 2] = 1; f32[cb2 + 3] = 1;
          u32[c + 0] = OP_DRAW_INSTANCED_PBR; u32[c + 1] = d.gid; u32[c + 2] = d.mid; u32[c + 3] = 1; u32[c + 4] = dflags;
          __arca.writePtr64((c + 5) * 4, mOff);
          __arca.writePtr64((c + 7) * 4, cOff);
          c += 9; cmdCount++; totalDraws++; totalInst += 1; totalTris += (this._meshTris.get(d.gid) || 0);
        }
      }

      // Emit 3D Lines
      if (lineVerts.length > 0) {
        const lcnt = lineVerts.length >>> 2;
        const lOff = __arca.alloc(lcnt * 16);
        const lb2 = lOff >>> 2;
        for (let i = 0; i < lcnt; i++) {
          f32[lb2 + i * 4 + 0] = lineVerts[i * 4 + 0];
          f32[lb2 + i * 4 + 1] = lineVerts[i * 4 + 1];
          f32[lb2 + i * 4 + 2] = lineVerts[i * 4 + 2];
          u32[lb2 + i * 4 + 3] = lineVerts[i * 4 + 3];
        }
        u32[c + 0] = OP_DRAW_LINES; u32[c + 1] = lcnt;
        __arca.writePtr64((c + 2) * 4, lOff);
        c += 4; cmdCount++;
      }

      // Finalize ACD3 v2 header
      const hdr = cmdOff >>> 2;
      u32[hdr + 0] = MAGIC;
      u32[hdr + 1] = VER;
      u32[hdr + 2] = cmdCount;
      u32[hdr + 3] = (c - hdr) * 4;
      u32[hdr + 4] = totalInst;
      u32[hdr + 5] = totalInst;
      u32[hdr + 6] = 1 | 4; // redraw + depth_zo
      u32[hdr + 7] = 0;

      // Submit zero-copy to native Apple Metal & immediately reset scratch arena!
      __arca.submit(cmdOff);
      __arca.reset(frameMark);

      this.info.render.calls = totalDraws;
      this.info.render.instances = totalInst;
      this.info.render.triangles = totalTris;
      this.info.render.meshes = this._meshIds.size;
      this.info.render.textures = this._texIds.size;
    }
  }

  // Zero-dependency binary glTF 2.0 (.glb) loader returning a real THREE.Group!
  function loadGLB(path, THREE_REF) {
    const T = THREE_REF || g.THREE;
    const u8 = __arca.readFile(path);
    if (!u8 || u8.byteLength < 20) throw new Error('ArcaGLBLoader: cannot read ' + path);
    const dv = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);
    if (dv.getUint32(0, true) !== 0x46546C67) throw new Error('ArcaGLBLoader: bad GLB magic');
    let off = 12, json = null, bin = null;
    while (off + 8 <= u8.byteLength) {
      const len = dv.getUint32(off, true);
      const type = dv.getUint32(off + 4, true);
      off += 8;
      if (type === 0x4E4F534A) json = JSON.parse(new TextDecoder().decode(u8.subarray(off, off + len)));
      else if (type === 0x004E4942) bin = u8.subarray(off, off + len);
      off += len;
    }
    if (!json || !bin) throw new Error('ArcaGLBLoader: missing JSON/BIN chunk');

    const getAccessor = (idx) => {
      const acc = json.accessors[idx];
      const bv = json.bufferViews[acc.bufferView];
      const start = (bv.byteOffset || 0) + (acc.byteOffset || 0);
      const numComps = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4, MAT4: 16 }[acc.type] || 1;
      const total = acc.count * numComps;
      const bdv = new DataView(bin.buffer, bin.byteOffset + start, bin.byteLength - start);
      const ct = acc.componentType;
      if (ct === 5126) { const a = new Float32Array(total); for (let i = 0; i < total; i++) a[i] = bdv.getFloat32(i * 4, true); return { array: a, itemSize: numComps, count: acc.count }; }
      if (ct === 5125) { const a = new Uint32Array(total); for (let i = 0; i < total; i++) a[i] = bdv.getUint32(i * 4, true); return { array: a, itemSize: numComps, count: acc.count }; }
      if (ct === 5123) { const a = new Uint16Array(total); for (let i = 0; i < total; i++) a[i] = bdv.getUint16(i * 2, true); return { array: a, itemSize: numComps, count: acc.count }; }
      const a = new Uint8Array(total); for (let i = 0; i < total; i++) a[i] = bdv.getUint8(i); return { array: a, itemSize: numComps, count: acc.count };
    };

    const textures = (json.textures || []).map((tx) => {
      const imgDef = json.images && json.images[tx.source];
      if (!imgDef || imgDef.bufferView === undefined) return null;
      const bv = json.bufferViews[imgDef.bufferView];
      const bytes = bin.slice(bv.byteOffset || 0, (bv.byteOffset || 0) + bv.byteLength);
      const t = new T.Texture({ encodedBytes: bytes });
      t.needsUpdate = true;
      return t;
    });

    const materials = (json.materials || []).map((md) => {
      const pbr = md.pbrMetallicRoughness || {};
      const cf = pbr.baseColorFactor || [1, 1, 1, 1];
      const ef = md.emissiveFactor || [0, 0, 0];
      const mat = new T.MeshStandardMaterial({
        color: new T.Color(cf[0], cf[1], cf[2]),
        metalness: pbr.metallicFactor !== undefined ? pbr.metallicFactor : 0.2,
        roughness: pbr.roughnessFactor !== undefined ? pbr.roughnessFactor : 0.55,
        emissive: new T.Color(ef[0], ef[1], ef[2]),
        side: md.doubleSided ? T.DoubleSide : T.FrontSide
      });
      if (pbr.baseColorTexture && textures[pbr.baseColorTexture.index]) mat.map = textures[pbr.baseColorTexture.index];
      if (md.normalTexture && textures[md.normalTexture.index]) mat.normalMap = textures[md.normalTexture.index];
      return mat;
    });

    const group = new T.Group();
    const buildMesh = (mi) => {
      const md = json.meshes[mi];
      const gMesh = new T.Group();
      for (const prim of md.primitives) {
        const geom = new T.BufferGeometry();
        if (prim.attributes.POSITION !== undefined) { const a = getAccessor(prim.attributes.POSITION); geom.setAttribute('position', new T.BufferAttribute(a.array, 3)); }
        if (prim.attributes.NORMAL !== undefined) { const a = getAccessor(prim.attributes.NORMAL); geom.setAttribute('normal', new T.BufferAttribute(a.array, 3)); }
        if (prim.attributes.TEXCOORD_0 !== undefined) { const a = getAccessor(prim.attributes.TEXCOORD_0); geom.setAttribute('uv', new T.BufferAttribute(a.array, 2)); }
        if (prim.indices !== undefined) { const a = getAccessor(prim.indices); geom.setIndex(new T.BufferAttribute(a.array, 1)); }
        const mat = (prim.material !== undefined && materials[prim.material]) ? materials[prim.material] : new T.MeshStandardMaterial({ color: 0xcbd5e1, metalness: 0.4, roughness: 0.4 });
        const mesh = new T.Mesh(geom, mat);
        mesh.castShadow = true; mesh.receiveShadow = true;
        gMesh.add(mesh);
      }
      return gMesh;
    };

    const nodes = json.nodes || [];
    const buildNode = (ni) => {
      const nd = nodes[ni];
      const obj = nd.mesh !== undefined ? buildMesh(nd.mesh) : new T.Group();
      if (nd.translation) obj.position.set(nd.translation[0], nd.translation[1], nd.translation[2]);
      if (nd.rotation) obj.quaternion.set(nd.rotation[0], nd.rotation[1], nd.rotation[2], nd.rotation[3]);
      if (nd.scale) obj.scale.set(nd.scale[0], nd.scale[1], nd.scale[2]);
      if (nd.children) for (const ci of nd.children) obj.add(buildNode(ci));
      return obj;
    };
    const sceneDef = (json.scenes && json.scenes[json.scene || 0]) || { nodes: nodes.map((_, i) => i) };
    for (const ni of (sceneDef.nodes || [])) group.add(buildNode(ni));
    return group;
  }

  // Smooth interactive OrbitControls bound directly to native Cocoa pointer/wheel events
  class ArcaOrbitControls {
    constructor(camera, domElement) {
      this.camera = camera;
      this.target = { x: 0, y: 1.0, z: 0 };
      this.yaw = 0.85; this.pitch = 0.28; this.distance = 6.5;
      this._down = -1; this._lx = 0; this._ly = 0;
      const el = domElement || g.__arca_canvas;
      if (el && el.addEventListener) {
        el.addEventListener('pointerdown', (e) => { this._down = e.button; this._lx = e.clientX; this._ly = e.clientY; });
        g.addEventListener('pointerup', () => { this._down = -1; });
        el.addEventListener('pointermove', (e) => {
          if (this._down < 0) return;
          const dx = e.clientX - this._lx, dy = e.clientY - this._ly;
          this._lx = e.clientX; this._ly = e.clientY;
          if (this._down === 0) {
            this.yaw -= dx * 0.007;
            this.pitch = Math.max(-1.42, Math.min(1.42, this.pitch + dy * 0.007));
          } else {
            const s = this.distance * 0.0018;
            this.target.x -= Math.cos(this.yaw) * dx * s;
            this.target.z += Math.sin(this.yaw) * dx * s;
            this.target.y += dy * s;
          }
        });
        el.addEventListener('wheel', (e) => {
          this.distance = Math.max(0.8, Math.min(40.0, this.distance * (1 + e.deltaY * 0.002)));
        });
      }
    }
    update() {
      const cp = Math.cos(this.pitch), sp = Math.sin(this.pitch);
      const ex = this.target.x + this.distance * cp * Math.cos(this.yaw);
      const ey = this.target.y + this.distance * sp;
      const ez = this.target.z + this.distance * cp * Math.sin(this.yaw);
      this.camera.position.set(ex, ey, ez);
      this.camera.lookAt(this.target.x, this.target.y, this.target.z);
    }
  }

  g.ArcaNativeRenderer = ArcaNativeRenderer;
  g.ArcaGLBLoader = { load: loadGLB };
  g.ArcaOrbitControls = ArcaOrbitControls;

  // Auto-install onto globalThis.THREE (handles frozen ESM namespace objects from bundlers!)
  g.installArcaThreeRuntime = function (THREE_OBJ) {
    const T = THREE_OBJ || g.THREE;
    if (!T) return;
    try {
      T.ArcaNativeRenderer = ArcaNativeRenderer;
      T.WebGLRenderer = ArcaNativeRenderer;
    } catch (_e) {
      g.THREE = Object.assign({}, T, {
        ArcaNativeRenderer: ArcaNativeRenderer,
        WebGLRenderer: ArcaNativeRenderer
      });
    }
  };
  if (g.THREE) g.installArcaThreeRuntime(g.THREE);
})(globalThis);
