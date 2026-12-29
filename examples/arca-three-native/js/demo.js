// Vanilla Three.js r188 Showcase running NATIVELY on Apple Metal via Arca + JavaScriptCore!
// Notice: ZERO browser, ZERO Electron — uses unmodified THREE.Scene, PerspectiveCamera,
// MeshStandardMaterial, MeshToonMaterial, DataTexture, normalMap, SkinnedMesh, Skeleton,
// InstancedMesh, DirectionalLight, PointLight, and THREE.WebGLRenderer (aliased to ArcaNativeRenderer)!

(function () {
  'use strict';
  const THREE = globalThis.THREE;
  if (!THREE) throw new Error('THREE global not loaded! Run examples/arca-three-native/setup.sh first.');

  console.log('[three-app] Booting vanilla Three.js r' + THREE.REVISION + ' on Arca Native Metal Runtime!');

  // Standard Three.js boilerplate — literally identical to browser Three.js!
  const renderer = new THREE.WebGLRenderer({ antialias: true });
  renderer.setSize(window.innerWidth, window.innerHeight);
  renderer.setPixelRatio(window.devicePixelRatio);
  renderer.shadowMap.enabled = true;

  const scene = new THREE.Scene();
  scene.background = new THREE.Color(0x0b0f1a);
  scene.fog = new THREE.FogExp2(0x0b0f1a, 0.014);

  const camera = new THREE.PerspectiveCamera(48, window.innerWidth / window.innerHeight, 0.1, 180);
  const controls = new ArcaOrbitControls(camera, renderer.domElement);
  controls.target = { x: 0, y: 1.15, z: 0 };
  controls.yaw = 0.92;
  controls.pitch = 0.30;
  controls.distance = 6.8;

  window.addEventListener('resize', () => {
    camera.aspect = window.innerWidth / window.innerHeight;
    camera.updateProjectionMatrix();
    renderer.setSize(window.innerWidth, window.innerHeight);
  });

  // --- Shared Studio Lighting (2048x2048 PCF Soft Shadows + Hemisphere + Dynamic Point Lights) ---
  const sun = new THREE.DirectionalLight(0xfff6e8, 3.0);
  sun.position.set(7.5, 11.5, 8.0);
  sun.castShadow = true;
  sun.shadow.camera.right = 9.5;
  scene.add(sun);

  const hemi = new THREE.HemisphereLight(0x7ca2ff, 0x242032, 0.65);
  scene.add(hemi);

  const ptA = new THREE.PointLight(0x38bdf8, 4.5, 14);
  ptA.position.set(-3.2, 2.6, 2.2);
  scene.add(ptA);

  const ptB = new THREE.PointLight(0xf97316, 4.2, 14);
  ptB.position.set(3.2, 2.2, -1.8);
  scene.add(ptB);

  // Infinite Anti-Aliased Studio Ground Plane
  const groundMat = new THREE.MeshStandardMaterial({ color: 0x101624, metalness: 0.06, roughness: 0.82 });
  groundMat.userData.arcaGroundGrid = true;
  const ground = new THREE.Mesh(new THREE.PlaneGeometry(80, 80), groundMat);
  ground.rotation.x = -Math.PI * 0.5;
  ground.receiveShadow = true;
  ground.castShadow = false;
  scene.add(ground);

  // --- Procedural RGBA8 Albedo + Tangent-Space Normal Map Generators (THREE.DataTexture!) ---
  function makeCheckerAlbedoTex(size) {
    const data = new Uint8Array(size * size * 4);
    for (let y = 0; y < size; y++) {
      for (let x = 0; x < size; x++) {
        const u = x / size, v = y / size;
        const cx = Math.floor(u * 8), cy = Math.floor(v * 8);
        const odd = (cx + cy) & 1;
        // Crisp futuristic hex/tile border + warm gold accent inlay
        const fx = (u * 8) % 1, fy = (v * 8) % 1;
        const border = (fx < 0.07 || fx > 0.93 || fy < 0.07 || fy > 0.93);
        const i = (y * size + x) * 4;
        if (border) {
          data[i] = 235; data[i + 1] = 185; data[i + 2] = 75; data[i + 3] = 255;
        } else if (odd) {
          data[i] = 44; data[i + 1] = 128; data[i + 2] = 212; data[i + 3] = 255;
        } else {
          data[i] = 228; data[i + 1] = 236; data[i + 2] = 248; data[i + 3] = 255;
        }
      }
    }
    const tex = new THREE.DataTexture(data, size, size);
    tex.needsUpdate = true;
    return tex;
  }

  function makeBevelNormalTex(size) {
    const data = new Uint8Array(size * size * 4);
    for (let y = 0; y < size; y++) {
      for (let x = 0; x < size; x++) {
        const fx = ((x / size) * 8) % 1;
        const fy = ((y / size) * 8) % 1;
        let nx = 0, ny = 0, nz = 1.0;
        if (fx < 0.14) nx = -0.78; else if (fx > 0.86) nx = 0.78;
        if (fy < 0.14) ny = -0.78; else if (fy > 0.86) ny = 0.78;
        // Subtle hammer ripple inside tiles
        nx += Math.sin(x * 0.35) * 0.14;
        ny += Math.cos(y * 0.35) * 0.14;
        const l = Math.hypot(nx, ny, nz) || 1;
        const i = (y * size + x) * 4;
        data[i + 0] = Math.round(((nx / l) * 0.5 + 0.5) * 255);
        data[i + 1] = Math.round(((ny / l) * 0.5 + 0.5) * 255);
        data[i + 2] = Math.round(((nz / l) * 0.5 + 0.5) * 255);
        data[i + 3] = 255;
      }
    }
    const tex = new THREE.DataTexture(data, size, size);
    tex.needsUpdate = true;
    return tex;
  }

  const albedoTex = makeCheckerAlbedoTex(256);
  const normalTex = makeBevelNormalTex(256);

  // =========================================================================
  // SCENE 1: Textured PBR + Normal Map + Material Gallery + GLB Showcase
  // =========================================================================
  const groupPBR = new THREE.Group();
  scene.add(groupPBR);

  // Center Hero: Textured + Normal-Mapped PBR Sphere
  const heroSphere = new THREE.Mesh(
    new THREE.SphereGeometry(0.95, 48, 32),
    new THREE.MeshStandardMaterial({
      color: 0xffffff, map: albedoTex, normalMap: normalTex,
      metalness: 0.35, roughness: 0.28
    })
  );
  heroSphere.position.set(0, 1.35, 0);
  heroSphere.castShadow = true;
  groupPBR.add(heroSphere);

  // Pedestal ring
  const ped = new THREE.Mesh(
    new THREE.CylinderGeometry(1.35, 1.55, 0.26, 48),
    new THREE.MeshStandardMaterial({ color: 0x263145, metalness: 0.65, roughness: 0.32 })
  );
  ped.position.set(0, 0.13, 0);
  ped.castShadow = true;
  groupPBR.add(ped);

  // Left: Real .GLB model loaded from disk via ArcaGLBLoader!
  const glbGroup = ArcaGLBLoader.load('/tmp/arca_three_sample.glb', THREE);
  glbGroup.position.set(-2.55, 1.25, 0.3);
  groupPBR.add(glbGroup);

  // Right: Normal-Mapped Hammered Copper TorusKnot (vanilla Three.js procedural geometry!)
  const knot = new THREE.Mesh(
    new THREE.TorusKnotGeometry(0.62, 0.20, 128, 24),
    new THREE.MeshStandardMaterial({
      color: 0xe6914c, normalMap: normalTex, metalness: 0.88, roughness: 0.24
    })
  );
  knot.position.set(2.55, 1.25, 0.3);
  knot.castShadow = true;
  groupPBR.add(knot);

  // Back Row: Real PNG Texture decoded natively via Apple ImageIO (format=1!) on a 3D Studio Display Board!
  const pngBytes = __arca.readFile('examples/arca3d-frieren/renders/frieren_idle.png');
  if (pngBytes && pngBytes.byteLength > 0) {
    const pngTex = new THREE.Texture({ encodedBytes: pngBytes });
    pngTex.needsUpdate = true;
    const screenMat = new THREE.MeshStandardMaterial({ color: 0xffffff, map: pngTex, metalness: 0.08, roughness: 0.35 });
    const screen = new THREE.Mesh(new THREE.PlaneGeometry(2.8, 1.575), screenMat);
    screen.position.set(0, 1.65, -2.6);
    screen.castShadow = true;
    groupPBR.add(screen);
    const frame = new THREE.Mesh(
      new THREE.BoxGeometry(2.94, 1.72, 0.10),
      new THREE.MeshStandardMaterial({ color: 0x1e293b, metalness: 0.80, roughness: 0.28 })
    );
    frame.position.set(0, 1.65, -2.66);
    frame.castShadow = true;
    groupPBR.add(frame);
  }

  // Flanking Back Row: Anime Toon Sphere + Wireframe Icosahedron
  const toonSphere = new THREE.Mesh(
    new THREE.SphereGeometry(0.58, 36, 24),
    new THREE.MeshToonMaterial({ color: 0x38bdf8 })
  );
  toonSphere.position.set(-2.4, 0.72, -2.1);
  toonSphere.castShadow = true;
  groupPBR.add(toonSphere);

  const wireIco = new THREE.Mesh(
    new THREE.IcosahedronGeometry(0.68, 1),
    new THREE.MeshStandardMaterial({ color: 0x34d399, emissive: 0x10b981, emissiveIntensity: 0.6, wireframe: true })
  );
  wireIco.position.set(2.4, 0.85, -2.1);
  groupPBR.add(wireIco);

  // 3D Line Coordinate Axis Ring
  const ringPts = [];
  for (let i = 0; i <= 64; i++) {
    const a = (i / 64) * Math.PI * 2;
    ringPts.push(new THREE.Vector3(Math.cos(a) * 3.8, 0.04, Math.sin(a) * 3.8));
  }
  const lineRing = new THREE.Line(
    new THREE.BufferGeometry().setFromPoints(ringPts),
    new THREE.LineBasicMaterial({ color: 0x60a5fa })
  );
  groupPBR.add(lineRing);

  // =========================================================================
  // SCENE 2: GPU-Skinned THREE.SkinnedMesh + THREE.Skeleton (Metal GPU Skinning!)
  // =========================================================================
  const groupSkin = new THREE.Group();
  groupSkin.visible = false;
  scene.add(groupSkin);

  const segHeight = 0.85;
  const segCount = 4;
  const totalH = segHeight * segCount;
  const skinGeo = new THREE.CylinderGeometry(0.32, 0.44, totalH, 28, segCount * 10, false);
  skinGeo.translate(0, totalH * 0.5, 0); // base sits at y = 0

  const pos = skinGeo.attributes.position;
  const skinIndices = [];
  const skinWeights = [];
  for (let i = 0; i < pos.count; i++) {
    const y = pos.getY(i);
    const idx = Math.min(segCount - 1, Math.floor(y / segHeight));
    const frac = Math.max(0, Math.min(1, (y - idx * segHeight) / segHeight));
    skinIndices.push(idx, Math.min(segCount, idx + 1), 0, 0);
    skinWeights.push(1 - frac, frac, 0, 0);
  }
  skinGeo.setAttribute('skinIndex', new THREE.Uint16BufferAttribute(skinIndices, 4));
  skinGeo.setAttribute('skinWeight', new THREE.Float32BufferAttribute(skinWeights, 4));

  const bones = [];
  let prevBone = new THREE.Bone();
  prevBone.position.y = 0;
  bones.push(prevBone);
  for (let i = 1; i <= segCount; i++) {
    const b = new THREE.Bone();
    b.position.y = segHeight;
    prevBone.add(b);
    bones.push(b);
    prevBone = b;
  }

  const skinMat = new THREE.MeshStandardMaterial({
    color: 0xffffff, map: albedoTex, normalMap: normalTex,
    metalness: 0.55, roughness: 0.30
  });
  const skinnedMesh = new THREE.SkinnedMesh(skinGeo, skinMat);
  skinnedMesh.castShadow = true;
  const skeleton = new THREE.Skeleton(bones);
  skinnedMesh.add(bones[0]);
  skinnedMesh.bind(skeleton);
  groupSkin.add(skinnedMesh);

  // Add twin flanking metallic spheres to cast dramatic shadows alongside the flexing GPU-skinned column
  const skinOrbL = new THREE.Mesh(new THREE.SphereGeometry(0.45, 32, 24), new THREE.MeshStandardMaterial({ color: 0xf59e0b, metalness: 0.90, roughness: 0.20 }));
  skinOrbL.position.set(-1.9, 0.55, 0.4); skinOrbL.castShadow = true; groupSkin.add(skinOrbL);
  const skinOrbR = new THREE.Mesh(new THREE.SphereGeometry(0.45, 32, 24), new THREE.MeshStandardMaterial({ color: 0x38bdf8, metalness: 0.85, roughness: 0.22 }));
  skinOrbR.position.set(1.9, 0.55, 0.4); skinOrbR.castShadow = true; groupSkin.add(skinOrbR);

  // =========================================================================
  // SCENE 3: 5,000-Instance THREE.InstancedMesh Stress Benchmark (1 Draw Call!)
  // =========================================================================
  const groupInst = new THREE.Group();
  groupInst.visible = false;
  scene.add(groupInst);

  const INST_N = 5000;
  const instGeo = new THREE.BoxGeometry(0.22, 0.22, 0.22);
  const instMat = new THREE.MeshStandardMaterial({ color: 0xffffff, metalness: 0.62, roughness: 0.26 });
  const instMesh = new THREE.InstancedMesh(instGeo, instMat, INST_N);
  instMesh.castShadow = true;
  const dummy = new THREE.Object3D();
  const tmpCol = new THREE.Color();
  const GRID = 71; // 71 x 71 = 5041 >= 5000
  for (let i = 0; i < INST_N; i++) {
    const gx = (i % GRID) - GRID * 0.5;
    const gz = Math.floor(i / GRID) - GRID * 0.5;
    const dist = Math.hypot(gx, gz);
    tmpCol.setHSL((dist * 0.022 + 0.52) % 1.0, 0.78, 0.54);
    instMesh.setColorAt(i, tmpCol);
  }
  if (instMesh.instanceColor) instMesh.instanceColor.needsUpdate = true;
  groupInst.add(instMesh);

  // --- Scene Switcher & Keyboard Controls ---
  let activeScene = 1; // 1=PBR+Tex+GLB, 2=GPU SkinnedMesh, 3=5,000 InstancedMesh
  function setActiveScene(idx) {
    activeScene = idx;
    groupPBR.visible = (idx === 1);
    groupSkin.visible = (idx === 2);
    groupInst.visible = (idx === 3);
    if (idx === 1) {
      controls.target = { x: 0, y: 1.15, z: 0 }; controls.yaw = 0.96; controls.pitch = 0.28; controls.distance = 6.6;
    } else if (idx === 2) {
      controls.target = { x: 0, y: 1.65, z: 0 }; controls.yaw = 1.15; controls.pitch = 0.16; controls.distance = 5.6;
    } else {
      controls.target = { x: 0, y: 0.8, z: 0 }; controls.yaw = 0.78; controls.pitch = 0.48; controls.distance = 16.5;
    }
  }

  window.addEventListener('keydown', (e) => {
    if (e.keyCode === 49) setActiveScene(1);
    if (e.keyCode === 50) setActiveScene(2);
    if (e.keyCode === 51) setActiveScene(3);
  });

  // --- Main Native requestAnimationFrame Render Loop ---
  let frame = 0;
  let lastMs = performance.now();
  let fpsSmooth = 60;
  let cpuSmooth = 1.0;

  function animate(nowMs) {
    const dt = Math.min(0.05, Math.max(0.001, (nowMs - lastMs) / 1000));
    lastMs = nowMs;
    fpsSmooth = fpsSmooth * 0.90 + (1 / dt) * 0.10;
    const t = nowMs * 0.001;

    // Orbit dynamic point lights
    ptA.position.set(Math.cos(t * 0.9) * 3.6, 2.4 + Math.sin(t * 1.4) * 0.4, Math.sin(t * 0.9) * 3.6);
    ptB.position.set(Math.cos(t * 0.9 + Math.PI) * 3.6, 2.1 + Math.cos(t * 1.2) * 0.4, Math.sin(t * 0.9 + Math.PI) * 3.6);

    if (activeScene === 1) {
      heroSphere.rotation.y = t * 0.55;
      glbGroup.rotation.y = t * 0.75;
      glbGroup.rotation.x = Math.sin(t * 0.9) * 0.35;
      knot.rotation.y = -t * 0.65;
      knot.rotation.x = t * 0.38;
      wireIco.rotation.y = t * 0.9;
    } else if (activeScene === 2) {
      // Animate GPU SkinnedMesh skeleton bones!
      for (let i = 1; i < bones.length; i++) {
        bones[i].rotation.z = Math.sin(t * 2.8 - i * 0.45) * 0.42;
        bones[i].rotation.x = Math.cos(t * 2.1 - i * 0.35) * 0.24;
      }
      skeleton.update();
    } else if (activeScene === 3) {
      for (let i = 0; i < INST_N; i++) {
        const gx = (i % GRID) - GRID * 0.5;
        const gz = Math.floor(i / GRID) - GRID * 0.5;
        const dist = Math.hypot(gx, gz);
        const y = 0.65 + Math.sin(dist * 0.42 - t * 3.2) * 0.65;
        dummy.position.set(gx * 0.34, y, gz * 0.34);
        dummy.rotation.set(t * 0.8 + gx * 0.06, t * 1.1 + gz * 0.06, 0);
        const s = 0.65 + 0.45 * (0.5 + 0.5 * Math.sin(dist * 0.42 - t * 3.2));
        dummy.scale.set(s, s * 1.5, s);
        dummy.updateMatrix();
        instMesh.setMatrixAt(i, dummy.matrix);
      }
      instMesh.instanceMatrix.needsUpdate = true;
    }

    controls.update();

    const t0 = performance.now();
    // Native CoreText Glass HUD
    const sceneNames = ['', '1: TEXTURED PBR + NORMAL MAP + .GLB', '2: GPU SKINNEDMESH (SKELETON)', '3: 5,000-INSTANCE INSTANCEDMESH'];
    __arca.hudClear();
    __arca.hudRect(16, 16, 372, 134, 12, 0x0B101CD8, 0x38BDF877);
    __arca.hudText('Arca Three.js Native Runtime (three r' + THREE.REVISION + ' + Metal)', 28, 26, 12.2, 0xEEF4FFFF);
    __arca.hudText('SCENE: ' + sceneNames[activeScene], 28, 47, 10.6, 0x7DD3FCFF);
    __arca.hudText(
      'FPS: ' + Math.round(fpsSmooth) + ' | JS+ACD3: ' + cpuSmooth.toFixed(2) + ' ms | Draws: ' +
      renderer.info.render.calls + ' | Inst: ' + renderer.info.render.instances,
      28, 67, 10.6, 0xCBD5E1FF
    );
    __arca.hudText(
      'Tris: ' + renderer.info.render.triangles + ' | Meshes: ' + renderer.info.render.meshes +
      ' | Tex: ' + renderer.info.render.textures + ' | Arena: ' + Math.round(__arca.mark() / 1024) + ' KB',
      28, 86, 10.6, 0xCBD5E1FF
    );
    __arca.hudText('[1] PBR+Tex+GLB  [2] GPU SkinnedMesh  [3] 5k Instanced  [Esc] Quit', 28, 111, 10.0, 0x94A3B8FF);

    renderer.render(scene, camera);
    cpuSmooth = cpuSmooth * 0.88 + (performance.now() - t0) * 0.12;
    frame++;

    // Headless 3-scene Metal GPU visual verification + 60-frame zero-leak assertion!
    if (globalThis.__ARCA_HEADLESS) {
      if (frame === 10) {
        __arca.savePng('/tmp/arca_three_pbr_glb.png');
        setActiveScene(2);
      } else if (frame === 22) {
        __arca.savePng('/tmp/arca_three_skinned.png');
        setActiveScene(3);
      } else if (frame === 34) {
        const ok = __arca.savePng('/tmp/arca_three_instanced_5k.png');
        globalThis.__ARCA_WARMUP_ARENA = __arca.mark();
        console.log('[three-app] Headless 3-scene Metal capture complete! ok=' + ok +
          ' calls=' + renderer.info.render.calls +
          ' instances=' + renderer.info.render.instances +
          ' tris=' + renderer.info.render.triangles +
          ' textures=' + renderer.info.render.textures +
          ' persistentArenaKB=' + Math.round(globalThis.__ARCA_WARMUP_ARENA / 1024));
      } else if (frame === 94) {
        const leak = __arca.mark() - globalThis.__ARCA_WARMUP_ARENA;
        console.log('[three-app] 60-frame stress check: arena_leak_bytes=' + leak + ' avg_cpu_ms=' + cpuSmooth.toFixed(2));
        if (leak !== 0) throw new Error('Arena leak detected: ' + leak);
        __arca.quit();
      }
    }

    requestAnimationFrame(animate);
  }

  requestAnimationFrame(animate);
})();
