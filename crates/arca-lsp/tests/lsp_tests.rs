use arca_lsp::daemon::LspDaemon;
use arca_lsp::LspServer;
use std::fs;

#[test]
fn test_lsp_completion_and_semantic_hover() {
    let mut lsp = LspServer::new();
    let uri = "file:///main.arca";
    let code = "enum Mode { Fast, Safe(i32) }\nfn add(a: i64, b: i64) -> i64 { a + b }\nfn main() { let count: i64 = 1\n println(add(count, 2)) }\n";

    lsp.open_document(uri.into(), code.into());

    let completions = lsp.get_completion(uri, 2, 1);
    assert!(completions.iter().any(|c| c.label == "defer" && c.kind == "Keyword"));
    assert!(completions.iter().any(|c| c.label == "add" && c.kind == "Function"));
    assert!(completions.iter().any(|c| c.label == "Mode" && c.kind == "Enum"));
    assert!(completions.iter().any(|c| c.label == "count" && c.kind == "Variable"));

    let hover_fn = lsp.get_hover(uri, 3, 10).unwrap();
    assert!(hover_fn.contents.contains("fn add(a: i64, b: i64) -> i64"), "{}", hover_fn.contents);

    let hover_var = lsp.get_hover(uri, 3, 14).unwrap();
    assert!(hover_var.contents.contains("let count: i64"), "{}", hover_var.contents);
}

#[test]
fn test_lsp_dot_completion_struct_and_enum() {
    let mut lsp = LspServer::new();
    let uri = "file:///user.arca";
    let code = "enum Status { Ok, Err(string) }\nstruct User { name: string }\nstruct Other { age: i64 }\nextend User { fn greet(self) -> string { self.name } }\nfn main() { let u = User { name: \"A\" }; u.\nlet s = Status. }\n";
    lsp.open_document(uri.into(), code.into());

    let struct_items = lsp.get_completion(uri, 4, 42);
    assert!(struct_items.iter().any(|c| c.label == "name" && c.kind == "Field"));
    assert!(struct_items.iter().any(|c| c.label == "greet" && c.kind == "Method"));
    assert!(!struct_items.iter().any(|c| c.label == "age"));

    let enum_items = lsp.get_completion(uri, 5, 15);
    assert!(enum_items.iter().any(|c| c.label == "Ok" && c.kind == "EnumMember"));
    assert!(enum_items.iter().any(|c| c.label == "Err" && c.kind == "EnumMember"));
}

#[test]
fn test_lsp_daemon_jsonrpc_full_roundtrip_and_cross_file_def() {
    let tmp = std::env::temp_dir().join("arca_lsp_crossfile_test");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let helper_path = tmp.join("helper.arca");
    let main_path = tmp.join("main.arca");
    fs::write(&helper_path, "// helper\nexport fn compute(x: i64) -> i64 { x * 2 }\n").unwrap();
    let main_src = "import { compute } from \"./helper\"\nfn main() -> i32 {\n    let mut v = 1\n    v = compute(v)\n    0\n}\n";
    fs::write(&main_path, main_src).unwrap();
    let main_uri = format!("file://{}", fs::canonicalize(&main_path).unwrap().display());
    let helper_uri = format!("file://{}", fs::canonicalize(&helper_path).unwrap().display());

    let mut daemon = LspDaemon::new(tmp.clone());

    let init = daemon.process_raw_message(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    assert!(init[0].contains("\"definitionProvider\":true"));
    assert!(init[0].contains("\"documentFormattingProvider\":true"));

    let open = daemon.process_raw_message(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": main_uri, "text": main_src } }
    }).to_string());
    assert!(open[0].contains("textDocument/publishDiagnostics"));
    assert!(open[0].contains("\"diagnostics\":[]"));

    let hover = daemon.process_raw_message(&serde_json::json!({
        "jsonrpc": "2.0", "id": 2, "method": "textDocument/hover",
        "params": { "textDocument": { "uri": main_uri }, "position": { "line": 3, "character": 10 } }
    }).to_string());
    assert!(hover[0].contains("fn compute(x: i64) -> i64"), "{}", hover[0]);

    let def = daemon.process_raw_message(&serde_json::json!({
        "jsonrpc": "2.0", "id": 3, "method": "textDocument/definition",
        "params": { "textDocument": { "uri": main_uri }, "position": { "line": 3, "character": 10 } }
    }).to_string());
    assert!(def[0].contains(&helper_uri), "{}", def[0]);
    assert!(def[0].contains("\"line\":1"), "{}", def[0]);

    let comp = daemon.process_raw_message(&serde_json::json!({
        "jsonrpc": "2.0", "id": 4, "method": "textDocument/completion",
        "params": { "textDocument": { "uri": main_uri }, "position": { "line": 2, "character": 4 } }
    }).to_string());
    assert!(comp[0].contains("\"compute\""));

    let fmt = daemon.process_raw_message(&serde_json::json!({
        "jsonrpc": "2.0", "id": 5, "method": "textDocument/formatting",
        "params": { "textDocument": { "uri": main_uri } }
    }).to_string());
    assert!(fmt[0].contains("\"newText\""), "{}", fmt[0]);

    // Verify diagnostic reporting on immutable reassignment (E0213)
    let bad = daemon.process_raw_message(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": main_uri },
            "contentChanges": [{ "text": "function main() { const x = 1\n x = 2 }\n" }]
        }
    }).to_string());
    assert!(bad[0].contains("E0213"), "{}", bad[0]);

    let _ = fs::remove_dir_all(&tmp);
}
