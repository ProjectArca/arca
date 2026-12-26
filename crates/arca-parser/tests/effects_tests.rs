use arca_ast::Decl;
use arca_lexer::Lexer;
use arca_parser::Parser;

#[test]
fn test_parse_needs_and_provide_effects() {
    let src = r#"
fn load_port() -> i32 needs { std.sys.Fs, Clock } {
    provide { std.sys.MemFs } {
        return 8080
    }
}
"#;
    let mut parser = Parser::new(Lexer::new(src));
    let prog = parser.parse_program();
    assert!(
        parser.diagnostics().is_empty(),
        "unexpected parse diagnostics: {:?}",
        parser.diagnostics()
    );
    assert_eq!(prog.declarations.len(), 1);
    match &prog.declarations[0] {
        Decl::Fn(f) => {
            assert_eq!(f.name, "load_port");
            assert_eq!(f.needs, vec!["std.sys.Fs", "Clock"]);
        }
        other => panic!("expected Fn decl, got {:?}", other),
    }
}

#[test]
fn test_parse_derive_attribute() {
    let src = r#"
@derive(Json, Eq, Show)
struct User {
    id: i64,
    name: string
}
"#;
    let mut parser = Parser::new(Lexer::new(src));
    let prog = parser.parse_program();
    assert!(
        parser.diagnostics().is_empty(),
        "unexpected parse diagnostics: {:?}",
        parser.diagnostics()
    );
    assert_eq!(prog.declarations.len(), 1);
    match &prog.declarations[0] {
        Decl::Struct { name, fields, .. } => {
            assert_eq!(name, "User");
            assert_eq!(fields.len(), 2);
        }
        other => panic!("expected Struct decl, got {:?}", other),
    }
}

#[test]
fn test_parse_structured_concurrency_fork_and_race() {
    let src = r#"
fn run_replicas() -> i32 needs { Tasks } {
    fork {
        let a = 1
    }
    race {
        let b = 2
    }
    return 0
}
"#;
    let mut parser = Parser::new(Lexer::new(src));
    let prog = parser.parse_program();
    assert!(
        parser.diagnostics().is_empty(),
        "unexpected parse diagnostics: {:?}",
        parser.diagnostics()
    );
    assert_eq!(prog.declarations.len(), 1);
}
