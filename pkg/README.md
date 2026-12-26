# Arca First-Party Packages (`pkg/`)

First-party, capability-audited packages bundled with Arca. Add any package in `arca.toml` with:

```toml
[dependencies]
ui = { source = "arca" }
```

Inspect live signatures with `arca map pkg/ --sig --docs` and audit capabilities with `arca pkg audit`.

## GPU Native UI & Graphics
- **Pure (`caps = []`):** `math`, `color`, `motion`, `ui_tokens`, `ui_render_plan`, `gpu`, `ui`, `image`, `audio`, `svg`
- **Native Host Adapters:** `ui_app` (`caps = ["Ffi"]`, `allow_ffi = true`, macOS Cocoa/Metal + Linux/Windows stubs), `ui_desktop` (`caps = ["Ffi"]`, `allow_ffi = true`, clipboard, dark mode, URL, file dialogs)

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
