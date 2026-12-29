# Arca3D — Norse Rune-Horn Warrior (Realistic Procedural PBR + T-Pose)

Pure-Arca (`caps = []`) realistic PBR character benchmark compiling from the exact same codebase to a **262 KB Native Apple Metal** binary and a **193 KB WebAssembly (WebGL2)** module — **zero external textures**, **1.33 MB total heap**, and **0 bytes** per-frame heap leak.

## Renders (Apple Metal 4× MSAA Procedural PBR)

| Exact T-Pose (Full Front) | Face, Beard Braid & Ridged Ram Horns |
| :---: | :---: |
| ![Warrior T-Pose Front](./renders/warrior_tpose_front.png) | ![Warrior Face Close-Up](./renders/warrior_face_closeup.png) |

| Forged Steel Cuirass, Clasps & Runes (3/4) | 240-Tuft Instanced Wolf-Fur Mantle (Back) |
| :---: | :---: |
| ![Warrior Torso 3/4](./renders/warrior_torso_34.png) | ![Warrior Back Wolf Fur](./renders/warrior_back_fur.png) |

| 4-Tier Tassets, Herringbone Trousers & War-Boots | Action: Rune Warcry (Dark Forge Lighting) |
| :---: | :---: |
| ![Warrior Boots & Tassets](./renders/warrior_boots_low.png) | ![Warrior Rune Warcry](./renders/warrior_warcry.png) |

## Technical Highlights

- **Zero-Texture Procedural PBR Shaders (Metal + WebGL2 Parity)**: 7 hardware-accelerated surface modes encoded cleanly in `mat.flags` with scale-invariant screen-space micro-bump (`dFdx`/`dFdy`) and Subsurface Scattering (`SSS`): realistic human skin + pores, hammered forged Viking steel, weathered grain leather, herringbone & braided Nordic textile weave, multi-tone wolf fur with grazing rim sheen, annular ridged ram horn, and glowing molten orange-gold Norse forearm rune lattice.
- **240+ Instanced 3D Wolf-Fur Tufts in 1 Draw Call**: Layered 5-blade shaggy fur clumps cascading from the collar over the shoulders into a V-shaped back pelt — rendered in a single GPU instanced batch with full 2048×2048 PCF shadows.
- **Heroic Masculine Anatomy & Depth-6 Skeletal Rig**: 38×48 sculpted head (square jaw, brow ridge, recessed orbital sockets, Roman nose, lips, full beard + twisted 3-strand chin braid with silver iron cuff), watertight ridged spiraling ram horns, 3-tier steel pauldrons, 4-tier overlapping steel tassets, buckled bracers, fingerless gloves exposing 5 articulated fingers per hand, and buckled knee-high war-boots.
- **4 Poses & Studio Lighting Modes**: Exact `T-Pose` (default), `Hero Battle Idle`, `Warrior March` walk cycle, and `Rune Warcry!` with dynamic firelight; live `Studio PBR` ↔ `Dark Forge` lighting toggle.

## Run

### Native Apple Metal (macOS)

```sh
arca run examples/arca3d-warrior/src/main_native.arca
```

### Browser WebAssembly (WebGL2)

```sh
bash examples/arca3d-warrior/build.sh
arca dev examples/arca3d-warrior/web --port=5173
```

### Controls

- `[P]` Cycle Pose (`T-Pose` / `Hero Idle` / `Warrior March` / `Rune Warcry!`)
- `[C]` Toggle `Studio PBR` ↔ `Dark Forge` Lighting
- `[1]`–`[5]` Camera Angles (Full T-Pose / Face Close-Up / Armor 3/4 / Back Fur / Low Boots)
- `[R]` Turntable · `[G]` Wireframe · `[E]` Export `.GLB` (Native)
