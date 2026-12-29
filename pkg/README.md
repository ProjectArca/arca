# Arca First-Party Packages (`pkg/`)

First-party, capability-audited packages bundled with Arca. Add any package in `arca.toml` with:

```toml
[dependencies]
ui = { source = "arca" }
```

Inspect live signatures with `arca map pkg/ --sig --docs` and audit capabilities with `arca pkg audit`.

## GPU Native UI, Media/Raster, Desktop OS & Build Tooling
- **Pure (`caps = []`):** `ui` (35+ widgets, Signals, Flex/Grid/VirtualList, A11y), `i18n`, `math`, `color`, `motion`, `ui_tokens`, `ui_render_plan`, `gpu`, `arca3d` (zero-GC dual-target 3D & Game Engine + `f64` precision CSG/SDF Surface Nets modeling + ECS, fixed-timestep rigid-body physics, PBR materials + texture/normal-map/GPU-skinning flags, multi-light rig, `ACD3 v1/v2+` binary command buffers, and pure-Arca `.OBJ`/`.STL`/`.GLB` codecs), `image`, `audio`, `svg`, `skia2d` (pure-Arca `tiny-skia`-class 2D vector engine: SVG paths, Bézier flattening, stroke caps/joins/dashes, Winding/EvenOdd scanline AA, arbitrary `clip_path`, Linear/Radial/Sweep gradients, 21 Porter-Duff/CSS blend modes, Gaussian blur/shadow/color matrix, and pure-Arca TrueType `.ttf` outline glyph parser & rasterizer)
- **Native 3D GPU & Three.js Runtime Adapters:**
  - `arca3d_native` (`caps = ["Ui", "Clock", "Fs", "Stdio"]`, `allow_ffi = true` — Apple Metal 3D Cook-Torrance GGX PBR, 2048×2048 PCF soft shadows, 4× MSAA, ImageIO PNG/JPEG + RGBA8 GPU mipmapped textures, cotangent-frame normal maps, GPU skeletal skinning, 3D line/gizmo overlay, native CoreText HUD, Cocoa input, and headless PNG capture)
  - `arca_jsc` (`caps = ["Ui", "Clock", "Fs", "Stdio"]`, `allow_ffi = true` — zero-copy macOS `JavaScriptCore.framework` host exposing a 64 MiB `mmap` linear arena to JS + direct `ACD3 v2+` Metal submission and Web/Canvas/rAF/EventTarget prelude)
  - `arca_three` (`caps = ["Ui", "Clock", "Fs", "Stdio"]` — drop-in native runtime for unmodified vanilla Three.js via `ArcaNativeRenderer`, `ArcaGLBLoader`, and `ArcaOrbitControls` running on `arca_jsc` + Apple Metal)
- **Optional Skia Host Adapter:** `skia` (`caps = ["Fs", "Stdio"]`, `allow_ffi = true` — runtime `dlopen` ABI v1 loader for Google Skia m144 CPU + Ganesh Metal/EGL-GLESv3, PathOps, SkSL, and GPU-resident `blur_layer_begin/end`)
- **Unified Native Host:** `native` (`caps = ["Ui", "Clipboard", "Fs", "Net", "Process", "Tty", "Stdio"]`, `allow_ffi = true` — Metal SDF + Liquid Glass + CoreText + Cocoa Desktop OS + WKWebView + POSIX TTY)
- **Headless Motion / Video Adapters:** `raster` (`caps = ["Fs", "Process", "Stdio", "Clock"]`, `allow_ffi = true` — ARM64 NEON SIMD RGBA8 rasterizer, SVG/Canvas 2D vector path engine, CSS filters, headless CoreText `@font-face`, ImageIO PNG/JPEG/WebP, BT.709 YUV420p FFmpeg pipe, multi-core worker spawn), `jsc` (`caps = ["Fs", "Stdio"]`, `allow_ffi = true` — macOS `JavaScriptCore.framework` host adapter)
- **Focused Adapters:** `ui_app`, `ui_desktop`
- **Build & Shipping Tooling:** `build` (`caps = ["Fs", "Process"]` — macOS `.app`/`Info.plist`/codesign/DMG, Linux `.desktop`)

## Terminal & TUI
- **Pure (`caps = []`):** `ansi`, `vt`, `tui`
- **Host Adapters:** `pty` (`caps = ["Process", "Tty"]`), `terminal` (`caps = ["Tty", "Stdio"]`)

## Data, Databases & Search
- **Databases:** `sql`, `bsqlite`, `kv`, `pg` (`caps = ["Net"]`), `redis` (`caps = ["Net"]`)
- **Formats:** `csv`, `toml`, `yaml`, `md`, `xml`, `html`, `pdf`, `mermaid`, `arrow`, `parquet`, `cbor`, `msgpack`, `proto`, `gguf`, `semver`
- **Text & Search:** `regex`, `diff`, `fuzzy`, `syntax`, `grammar`

## Networking, Protocols & Observability
- **Pure (`caps = []`):** `http`, `jsonrpc`, `mcp`, `tls`, `jwt`, `ratelimit`, `otel`, `metrics`
- **Host Adapters:** `http_net` (`caps = ["Net", "Clock"]`), `mcp_stdio` (`caps = ["Stdio"]`), `tls_io` (`caps = ["Fs", "Net"]`), `grpc` (`caps = ["Net"]`), `quic` (`caps = ["Net", "Clock"]`), `log` (`caps = ["Stdio"]`)

## Compression, Collections & Systems
- **Compression:** `zip`, `tar`, `lz4`, `snappy`, `brotli`, `xz`
- **Collections & Math:** `cache`, `pool`, `graph`, `trie`, `bitmap`, `decimal`, `rational`, `time`, `schedule`, `verify`
- **Systems:** `binfmt`, `abi`, `lua`, `git` (`caps = ["Fs"]`), `walk` (`caps = ["Fs"]`), `watch` (`caps = ["Fs"]`)
