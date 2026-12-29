# Arca3D — Frieren Anatomical 3D Rig & Action Showcase

Pure-Arca (`caps = []`) procedural 3D character benchmark compiling from the exact same codebase to both a **246 KB Native Apple Metal** binary and a **190 KB WebAssembly (WebGL2)** module — with **0 bytes** per-frame heap leak.

## Renders (Apple Metal 4× MSAA Anime Toon)

| Hero Idle (Hand-Locked Staff) | Sculpted Face (Deadpan) |
| :---: | :---: |
| ![Frieren Hero Idle](./renders/frieren_idle.png) | ![Frieren Face Deadpan](./renders/frieren_face_deadpan.png) |

| Expression: Smug (`=w=`) | 3/4 Side Profile |
| :---: | :---: |
| ![Frieren Face Smug](./renders/frieren_face_smug.png) | ![Frieren Side Profile](./renders/frieren_profile.png) |

| Walk Cycle (Walking-Stick Staff) | Action: Zoltraak! |
| :---: | :---: |
| ![Frieren Walk Cycle](./renders/frieren_walk.png) | ![Frieren Zoltraak Action](./renders/frieren_zoltraak.png) |

## Features

- **Sculpted Anime Anatomy**: 32×40 V-jawline head with integrated 3D nose, orbital eye sockets, flush multi-layer emerald-teal anime eyes (limbal ring, speculars, winged eyelashes, double eyelid), almond-profile hair ribbons, seamless 2-bone twin-tails, contoured torso, sloped white/gold capelet, pleated skirt, and detailed knee-high boots.
- **Full Skeletal Rig & 5-Finger Hands**: Depth-6 bone hierarchy (`root → hips → torso → shoulder → elbow → hand → finger_prox → finger_dist`) with 20 articulated finger bones and staff physically parented to `e_r_hand`.
- **4 Animation States + 4 Expressions**: `Idle (Hero Staff)`, `Walk Cycle`, `Action: Zoltraak!` (dual rotating magic circles + energy beam + dynamic point light), and `Turnaround A-Pose`; `Deadpan`, `Smug (=w=)`, `Battle`, and `Happy` + natural auto-blink.
- **Live Anime Toon ↔ PBR Shader & Mana Swarm Benchmark**: Toggle 2-band cel shading or Cook-Torrance GGX PBR, plus spawn up to 1,000 orbiting mana crystals.

## Run

### Native Apple Metal (macOS)

```sh
arca run examples/arca3d-frieren/src/main_native.arca
```

### Browser WebAssembly (WebGL2)

```sh
bash examples/arca3d-frieren/build.sh
arca dev examples/arca3d-frieren/web --port=5173
```

### Controls

- `[P]` Cycle Animation (Idle / Walk / Zoltraak / A-Pose)
- `[F]` Cycle Expression (Deadpan / `=w=` Smug / Battle / Happy)
- `[C]` Toggle Anime Toon ↔ Studio PBR
- `[1]`–`[4]` Camera Presets (Full / Face / Hands / Wide Action)
- `[Space]` Mana Crystal Swarm Benchmark (`0` / `250` / `1000`)
- `[R]` Turntable · `[G]` Wireframe · `[E]` Export `.GLB` (Native)
