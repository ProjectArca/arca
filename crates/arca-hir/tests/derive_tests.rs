use arca_hir::Lowerer;
use arca_lexer::Lexer;
use arca_parser::Parser;

#[test]
fn test_derive_show_and_json_generate_methods() {
    let src = r#"
@derive(Show, Eq, Json)
struct User {
    id: i64,
    name: string
}
"#;
    let mut parser = Parser::new(Lexer::new(src));
    let prog = parser.parse_program();
    assert!(parser.diagnostics().is_empty(), "{:?}", parser.diagnostics());
    let hir = Lowerer::new().lower_program(&prog);
    let user = hir.structs.get("User").expect("User struct missing");
    assert!(user.methods.contains_key("show"), "expected derived show() method");
    assert!(user.methods.contains_key("eq"), "expected derived eq() method");
    assert!(user.methods.contains_key("to_json"), "expected derived to_json() method");
}
