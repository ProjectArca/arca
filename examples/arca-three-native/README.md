# Arca Three.js Native Runtime (`three@0.188.0` + Apple Metal)

Run **unmodified vanilla Three.js (`three@0.188.0`)** natively on Apple Metal with zero browser, zero Electron, and a **157 KB native ARM64 binary** — powered by `pkg/arca_jsc` (macOS system `JavaScriptCore.framework` = 0 KB binary bloat) + `pkg/arca_three` (`ArcaNativeRenderer`) + `pkg/arca3d_native` (`ACD3 v2+` Metal PBR, 2048×2048 PCF shadows, 4× MSAA, ImageIO PNG/JPEG textures, tangent-space normal maps, and GPU skeletal skinning).

## Renders (Apple Metal 4× MSAA — Vanilla `three@0.188.0`)

| Scene 1: Textured PBR + Normal Map + ImageIO PNG + `.GLB` | Scene 2: GPU-Skinned `THREE.SkinnedMesh` (`THREE.Skeleton`) |
| :---: | :---: |
| ![Textured PBR + Normal Map + GLB](./renders/arca_three_pbr_glb.png) | ![GPU SkinnedMesh](./renders/arca_three_skinned.png) |

| Scene 3: 5,000-Instance `THREE.InstancedMesh` (2 Draw Calls, 60k Tris) |
| :---: |
| ![5,000-Instance InstancedMesh](./renders/arca_three_instanced_5k.png) |

## Footprint Comparison

| Runtime | Native Binary Size | Total Arena / Memory | Notes |
| :--- | :---: | :---: | :--- |
| Electron + Three.js | ~445 MB | ~900+ MB RSS | Full Chromium + V8 + Node.js |
| **Arca Three.js Native Runtime** | **157 KB** (+ 749 KB `three.iife.js`) | **1.4 MB persistent arena**, **0 B/frame leak** | Cranelift ARM64 + OS JSC + Metal `ACD3 v2+` zero-copy |

## Architecture

```text
Vanilla Three.js r188 (Scene, Camera, Mesh, SkinnedMesh, InstancedMesh, Lights)
        │  new THREE.WebGLRenderer() -> aliased to ArcaNativeRenderer
        ▼
pkg/arca_three/js/arca-three-renderer.js   (zero-copy writes into 64 MiB mmap arena)
        │  ACD3 v2+ Binary Command Buffer (OP_UPLOAD_MESH / TEXTURE / SKIN / SET_BONES / DRAW)
        ▼
pkg/arca_jsc (OS JavaScriptCore.framework) ──► pkg/arca3d_native (Apple Metal 4× MSAA + 2048 PCF)
```

## Run

```sh
# 1. Install three@0.188.0 and bundle vendor/three.iife.js (once)
bash examples/arca-three-native/setup.sh

# 2. Run interactively on Apple Metal!
arca run examples/arca-three-native/src/main.arca

# Or run your own vanilla Three.js script natively:
arca build examples/arca-three-native/src/main.arca -o /tmp/arca-three-native
/tmp/arca-three-native path/to/your_three_app.js
```

### Controls

- `[1]` Scene 1: Textured PBR + Normal Map + Apple ImageIO PNG + `.GLB` Loader
- `[2]` Scene 2: GPU-Skinned `THREE.SkinnedMesh` + `THREE.Skeleton`
- `[3]` Scene 3: 5,000-Instance `THREE.InstancedMesh` Benchmark
- Drag / Right-Drag / Scroll: Interactive `ArcaOrbitControls` · `[Esc]` Quit
