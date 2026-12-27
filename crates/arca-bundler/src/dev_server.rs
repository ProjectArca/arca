//! Zero-dependency HTTP/1.1 + SSE live-reload dev server (`arca dev [dir] [--port=5173]`).

use crate::transform::{strip_typescript, transform_jsx};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const LIVE_RELOAD_SNIPPET: &str = r#"<script>
(() => {
  const es = new EventSource('/__arca_hmr');
  es.onmessage = (e) => { if (e.data === 'reload') location.reload(); };
})();
</script>"#;

fn content_type_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" | "ts" | "tsx" | "jsx" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "wasm" => "application/wasm",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}

fn snapshot_mtimes(root: &Path) -> HashMap<PathBuf, SystemTime> {
    let mut map = HashMap::new();
    if let Ok(rd) = fs::read_dir(root) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_file() {
                if let Ok(meta) = fs::metadata(&p) {
                    if let Ok(m) = meta.modified() {
                        map.insert(p, m);
                    }
                }
            }
        }
    }
    map
}

/// Start the instant-transform Arca dev server serving `root_dir` on `127.0.0.1:<port>`.
pub fn serve_dev(root_dir: &Path, port: u16) -> Result<(), String> {
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).map_err(|e| format!("Failed to bind {addr}: {e}"))?;
    println!("[arca-dev] Ready at http://{addr}/ (root: {})", root_dir.display());
    println!("[arca-dev] Instant TS/JSX transform + SSE live reload enabled (Ctrl+C to stop).");

    let mut mtimes = snapshot_mtimes(root_dir);

    for stream in listener.incoming().flatten() {
        let mut stream = stream;
        let mut buf = [0u8; 4096];
        let n = match stream.read(&mut buf) {
            Ok(n) if n > 0 => n,
            _ => continue,
        };
        let req = String::from_utf8_lossy(&buf[..n]);
        let req_line = req.lines().next().unwrap_or("");
        let raw_path = req_line.split_whitespace().nth(1).unwrap_or("/");
        let path_only = raw_path.split('?').next().unwrap_or("/");

        if path_only == "/__arca_hmr" {
            let cur = snapshot_mtimes(root_dir);
            let changed = cur != mtimes;
            mtimes = cur;
            let event = if changed { "data: reload\n\n" } else { "data: ok\n\n" };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{event}"
            );
            let _ = stream.write_all(resp.as_bytes());
            continue;
        }

        let rel = path_only.trim_start_matches('/');
        let file_path = if rel.is_empty() {
            root_dir.join("index.html")
        } else {
            root_dir.join(rel)
        };
        if !file_path.is_file() {
            let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\n\r\nNot Found";
            let _ = stream.write_all(resp.as_bytes());
            continue;
        }
        let ct = content_type_for(&file_path);
        let ext = file_path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let body: Vec<u8> = match ext {
            "ts" => strip_typescript(&fs::read_to_string(&file_path).unwrap_or_default()).into_bytes(),
            "tsx" => transform_jsx(&strip_typescript(&fs::read_to_string(&file_path).unwrap_or_default()), "h").into_bytes(),
            "jsx" => transform_jsx(&fs::read_to_string(&file_path).unwrap_or_default(), "h").into_bytes(),
            "html" => {
                let mut html = fs::read_to_string(&file_path).unwrap_or_default();
                if let Some(pos) = html.rfind("</body>") {
                    html.insert_str(pos, LIVE_RELOAD_SNIPPET);
                } else {
                    html.push_str(LIVE_RELOAD_SNIPPET);
                }
                html.into_bytes()
            }
            _ => fs::read(&file_path).unwrap_or_default(),
        };
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(&body);
    }
    Ok(())
}
