//! JSON-RPC LSP daemon over stdio for Arca.

use crate::LspServer;
use arca_diagnostics::Severity;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct JsonRpcRequest {
    jsonrpc: String,
    #[serde(default)]
    id: serde_json::Value,
    method: String,
    #[serde(default)]
    params: Option<serde_json::Value>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct JsonRpcResponse {
    jsonrpc: String,
    id: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<serde_json::Value>,
}

pub struct LspDaemon {
    server: LspServer,
    #[allow(dead_code)]
    root: PathBuf,
}

impl LspDaemon {
    pub fn new(root: PathBuf) -> Self {
        Self {
            server: LspServer::new(),
            root,
        }
    }

    pub fn run(&mut self) -> Result<(), String> {
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        let mut reader = BufReader::new(stdin.lock());
        let mut writer = stdout.lock();

        loop {
            let mut header_line = String::new();
            let Ok(n) = reader.read_line(&mut header_line) else { break };
            if n == 0 {
                break;
            }
            let trimmed = header_line.trim();
            if trimmed.is_empty() {
                continue;
            }

            let is_lsp_framed = trimmed.starts_with("Content-Length:");
            let payload = if let Some(len_str) = trimmed.strip_prefix("Content-Length:") {
                let len: usize = len_str.trim().parse().unwrap_or(0);
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                        break;
                    }
                }
                let mut buf = vec![0u8; len];
                if reader.read_exact(&mut buf).is_err() {
                    break;
                }
                String::from_utf8_lossy(&buf).to_string()
            } else {
                trimmed.to_string()
            };

            let is_exit = payload.contains("\"exit\"");
            for msg in self.process_raw_message(&payload) {
                if is_lsp_framed {
                    let frame = format!("Content-Length: {}\r\n\r\n{}", msg.len(), msg);
                    writer.write_all(frame.as_bytes()).map_err(|e| e.to_string())?;
                } else {
                    writer.write_all(msg.as_bytes()).map_err(|e| e.to_string())?;
                    writer.write_all(b"\n").map_err(|e| e.to_string())?;
                }
            }
            writer.flush().map_err(|e| e.to_string())?;
            if is_exit {
                break;
            }
        }
        Ok(())
    }

    pub fn process_raw_message(&mut self, payload: &str) -> Vec<String> {
        let Ok(req) = serde_json::from_str::<JsonRpcRequest>(payload) else {
            return Vec::new();
        };
        self.handle(req)
    }

    fn handle(&mut self, req: JsonRpcRequest) -> Vec<String> {
        let mut out = Vec::new();
        let has_id = !req.id.is_null();

        let result = match req.method.as_str() {
            "initialize" => Some(serde_json::json!({
                "capabilities": {
                    "textDocumentSync": 1,
                    "completionProvider": { "triggerCharacters": ["."] },
                    "hoverProvider": true,
                    "definitionProvider": true,
                    "documentFormattingProvider": true
                }
            })),
            "shutdown" => Some(serde_json::json!(null)),
            "exit" => return out,
            "textDocument/didOpen" => {
                if let Some(params) = req.params.as_ref() {
                    if let Some(td) = params.get("textDocument") {
                        if let (Some(uri), Some(text)) = (
                            td.get("uri").and_then(|v| v.as_str()),
                            td.get("text").and_then(|v| v.as_str()),
                        ) {
                            self.server.open_document(uri.to_string(), text.to_string());
                            out.push(self.publish_diagnostics_json(uri));
                        }
                    }
                }
                None
            }
            "textDocument/didChange" => {
                if let Some(params) = req.params.as_ref() {
                    if let Some(td) = params.get("textDocument") {
                        if let (Some(uri), Some(changes)) = (
                            td.get("uri").and_then(|v| v.as_str()),
                            params.get("contentChanges").and_then(|v| v.as_array()),
                        ) {
                            if let Some(text) = changes.first().and_then(|c| c.get("text")).and_then(|v| v.as_str()) {
                                self.server.open_document(uri.to_string(), text.to_string());
                                out.push(self.publish_diagnostics_json(uri));
                            }
                        }
                    }
                }
                None
            }
            "textDocument/completion" => {
                let (uri, line, ch) = extract_position(req.params);
                Some(serde_json::json!(self.server.get_completion(&uri, line, ch)))
            }
            "textDocument/hover" => {
                let (uri, line, ch) = extract_position(req.params);
                self.server.get_hover(&uri, line, ch).map(|h| serde_json::json!(h))
            }
            "textDocument/definition" => {
                let (uri, line, ch) = extract_position(req.params);
                self.server
                    .word_at(&uri, line, ch)
                    .and_then(|sym| self.server.go_to_definition(&uri, &sym))
                    .map(|(def_uri, def_line)| {
                        serde_json::json!({
                            "uri": def_uri,
                            "range": {
                                "start": { "line": def_line, "character": 0 },
                                "end": { "line": def_line, "character": 0 }
                            }
                        })
                    })
            }
            "textDocument/formatting" => {
                let uri = req
                    .params
                    .as_ref()
                    .and_then(|p| p.get("textDocument"))
                    .and_then(|td| td.get("uri"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                self.server.format_document(uri).ok().map(|formatted| {
                    serde_json::json!([{
                        "range": {
                            "start": { "line": 0, "character": 0 },
                            "end": { "line": 999999, "character": 0 }
                        },
                        "newText": formatted
                    }])
                })
            }
            _ => None,
        };

        if has_id || result.is_some() {
            out.push(make_response(req.id, result));
        }
        out
    }

    fn publish_diagnostics_json(&self, uri: &str) -> String {
        let diags: Vec<serde_json::Value> = self
            .server
            .diagnose(uri)
            .into_iter()
            .map(|d| {
                let line = d.span.as_ref().map(|s| s.start_loc.line.saturating_sub(1)).unwrap_or(0);
                let col = d.span.as_ref().map(|s| s.start_loc.column.saturating_sub(1)).unwrap_or(0);
                let end_line = d.span.as_ref().map(|s| s.end_loc.line.saturating_sub(1)).unwrap_or(line);
                let end_col = d.span.as_ref().map(|s| s.end_loc.column.saturating_sub(1)).unwrap_or(col + 1);
                let sev = match d.severity {
                    Severity::Error => 1,
                    Severity::Warning => 2,
                    Severity::Note => 3,
                };
                serde_json::json!({
                    "range": {
                        "start": { "line": line, "character": col },
                        "end": { "line": end_line, "character": end_col }
                    },
                    "severity": sev,
                    "code": d.code.unwrap_or_else(|| "E0000".to_string()),
                    "source": "arca",
                    "message": d.message
                })
            })
            .collect();
        serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": uri,
                "diagnostics": diags
            }
        })
        .to_string()
    }
}

fn extract_position(params: Option<serde_json::Value>) -> (String, usize, usize) {
    let mut uri = String::new();
    let mut line = 0usize;
    let mut character = 0usize;
    if let Some(params) = params {
        if let Some(text_doc) = params.get("textDocument") {
            if let Some(u) = text_doc.get("uri").and_then(|v| v.as_str()) {
                uri = u.to_string();
            }
        }
        if let Some(pos) = params.get("position") {
            if let Some(l) = pos.get("line").and_then(|v| v.as_u64()) {
                line = l as usize;
            }
            if let Some(c) = pos.get("character").and_then(|v| v.as_u64()) {
                character = c as usize;
            }
        }
    }
    (uri, line, character)
}

fn make_response(id: serde_json::Value, result: Option<serde_json::Value>) -> String {
    let resp = JsonRpcResponse {
        jsonrpc: "2.0".to_string(),
        id,
        result,
        error: None,
    };
    serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into())
}
