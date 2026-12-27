# Arca First-Party Packages (`pkg/`)

First-party, capability-audited packages bundled with Arca. Add any package in `arca.toml` with:

```toml
[dependencies]
ui = { source = "arca" }
```

Inspect live signatures with `arca map pkg/ --sig --docs` and audit capabilities with `arca pkg audit`.

## GPU Native UI, Media/Raster, Desktop OS & Build Tooling
- **Pure (`caps = []`):** `ui` (35+ widgets, Signals, Flex/Grid/VirtualList, A11y), `i18n`, `math`, `color`, `motion`, `ui_tokens`, `ui_render_plan`, `gpu`, `image`, `audio`, `svg`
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
