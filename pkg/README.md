# Arca First-Party Packages (`pkg/`)

First-party, capability-audited packages bundled with Arca. Add any package in `arca.toml` with:

```toml
[dependencies]
csv = { source = "arca" }
```

Inspect live signatures with `arca map pkg/ --sig --docs` and audit capabilities with `arca pkg audit`.

## Pure / Sans-I/O Core (`caps = []`)

- `verify` — Deterministic PRNG, property-based testing, and integer shrinking helpers
- `jsonrpc` — JSON-RPC 2.0 request/response framing and message builders
- `mcp` — Pure sans-I/O Model Context Protocol (MCP) server core layered on `jsonrpc`
- `csv` — CSV/TSV field escaping and row formatting
- `toml` — Lightweight TOML key/value and section helpers
- `yaml` — YAML mapping and sequence helpers
- `md` — Markdown heading and link builders
- `diff` — Unified diff line and hunk header helpers
- `kv` — Log-structured key-value record helpers
- `semver` — Semantic version parsing and comparison (`major.minor.patch`)
- `http` — HTTP/1.1 request/response builders and status text helpers

## Host I/O Adapters (Explicit `caps`)

- `mcp_stdio` (`caps = ["Stdio"]`) — Stdio transport adapter for `pkg/mcp`
- `http_net` (`caps = ["Net", "Clock"]`) — Network transport adapter for `pkg/http`
