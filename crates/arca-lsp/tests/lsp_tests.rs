use arca_lsp::daemon::LspDaemon;
use arca_lsp::LspServer;
use std::path::PathBuf;

#[test]
fn test_lsp_completion_and_hover() {
    let mut lsp = LspServer::new();
    let uri = "file:///main.arca";
    let code = "fn main() { println(\"Hello\") }";

    lsp.open_document(uri.into(), code.into());

    let completions = lsp.get_completion(uri, 1, 5);
    assert!(!completions.is_empty());
    assert_eq!(completions[0].label, "Array<T>");

    let hover = lsp.get_hover(uri, 1, 5);
    assert!(hover.is_some());
}

#[test]
fn test_lsp_formatting_and_diagnostics() {
    let mut lsp = LspServer::new();
    let uri = "file:///main.arca";
    let code = "fn main() { let x = 10 }";

    lsp.open_document(uri.into(), code.into());

    let formatted = lsp.format_document(uri).unwrap();
    assert!(!formatted.is_empty());

    let diags = lsp.diagnose(uri);
    assert!(diags.is_empty());
}

#[test]
fn test_lsp_dot_completion() {
    let mut lsp = LspServer::new();
    let uri = "file:///user.arca";
    let code = "struct User { name: string }\nstruct Other { age: i64 }\nextend User { fn greet(self) -> string { self.name } }\nfn main() { let u = User { name: \"A\" }; u. }";
    lsp.open_document(uri.into(), code.into());
    let items = lsp.get_completion(uri, 3, 42);
    assert!(items.iter().any(|c| c.label == "name" && c.kind == "Field"));
    assert!(items.iter().any(|c| c.label == "greet" && c.kind == "Method"));
    assert!(!items.iter().any(|c| c.label == "age"));
}

#[test]
fn test_lsp_daemon_jsonrpc_roundtrip() {
    let mut daemon = LspDaemon::new(PathBuf::from("."));

    let init = daemon.process_raw_message(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    assert_eq!(init.len(), 1);
    assert!(init[0].contains("\"definitionProvider\":true"));

    let open = daemon.process_raw_message(
        r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///a.arca","text":"fn helper() -> i64 { 1 }\nfn main() { helper() }\n"}}}"#,
    );
    assert_eq!(open.len(), 1);
    assert!(open[0].contains("textDocument/publishDiagnostics"));
    assert!(open[0].contains("\"diagnostics\":[]"));

    let def = daemon.process_raw_message(
        r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/definition","params":{"textDocument":{"uri":"file:///a.arca"},"position":{"line":1,"character":14}}}"#,
    );
    assert_eq!(def.len(), 1);
    assert!(def[0].contains("\"line\":0"));
}
