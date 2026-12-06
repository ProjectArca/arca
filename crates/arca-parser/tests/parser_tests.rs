use arca_ast::*;
use arca_lexer::Lexer;
use arca_parser::Parser;

#[test]
fn test_parse_struct_and_extend() {
    let src = r#"
struct User {
    name: string,
    age: i32,
    fn inline_method() -> i32 {
        return 42
    }
}

extend User {
    fn new(name: string, age: i32) -> User {
        return User { name, age }
    }
}
"#;
    let lexer = Lexer::new(src);
    let mut parser = Parser::new(lexer);
    let program = parser.parse_program();

    assert!(parser.diagnostics().is_empty());
    assert_eq!(program.declarations.len(), 2);

    match &program.declarations[0] {
        Decl::Struct { name, fields, methods, .. } => {
            assert_eq!(name, "User");
            assert_eq!(fields.len(), 2);
            assert_eq!(methods.len(), 1);
            assert_eq!(methods[0].name, "inline_method");
        }
        _ => panic!("Expected Struct declaration"),
    }

    match &program.declarations[1] {
        Decl::Extend { target_name, methods, .. } => {
            assert_eq!(target_name, "User");
            assert_eq!(methods.len(), 1);
            assert_eq!(methods[0].name, "new");
        }
        _ => panic!("Expected Extend declaration"),
    }
}

#[test]
fn test_parse_expressions_and_intrinsics() {
    let src = r#"
fn test_fn() {
    let b = borrow(user)
    let m = move(user)
    let intr = @borrow(user)
    const table = comptime {
        generateTable()
    }
    spawn {
        process()
    }
}
"#;
    let lexer = Lexer::new(src);
    let mut parser = Parser::new(lexer);
    let program = parser.parse_program();

    assert!(parser.diagnostics().is_empty());
    assert_eq!(program.declarations.len(), 1);

    if let Decl::Fn(fndecl) = &program.declarations[0] {
        assert_eq!(fndecl.name, "test_fn");
        println!("Parsed statements: {:#?}", fndecl.body.statements);
        assert!(!fndecl.body.statements.is_empty());
    } else {
        panic!("Expected Fn declaration");
    }
}

#[test]
fn test_parse_expression_oriented_if() {
    let src = r#"
fn check(ok: bool) -> i32 {
    let val = if ok { 100 } else { 200 }
    return val
}
"#;
    let lexer = Lexer::new(src);
    let mut parser = Parser::new(lexer);
    let program = parser.parse_program();

    assert!(parser.diagnostics().is_empty());
    assert_eq!(program.declarations.len(), 1);
}

/// Regression: a declaration that fails on a recovery sync token (the keyword
/// `spawn` used as a fn name) used to loop forever in `parse_program`.
#[test]
fn test_parse_recovers_from_keyword_used_as_fn_name() {
    let src = r#"
fn spawn(x: i64) -> i64 {
    x
}

fn main() {
    println(1)
}
"#;

    let (tx, rx) = std::sync::mpsc::channel();
    let src = src.to_string();
    std::thread::spawn(move || {
        let lexer = Lexer::new(&src);
        let mut parser = Parser::new(lexer);
        let program = parser.parse_program();
        let diags = parser.diagnostics().to_vec();
        tx.send((program, diags)).ok();
    });

    let (program, diags) = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("parser did not terminate: parse_program made no progress");

    assert!(
        diags.iter().any(|d| d.message.contains("Expected function name identifier")),
        "expected a parse error, got {:?}",
        diags.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    let names: Vec<&str> = program
        .declarations
        .iter()
        .filter_map(|d| match d {
            Decl::Fn(f) => Some(f.name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(names, vec!["main"], "recovery must resume at the next declaration");
}

/// Regression: the lexer re-based offsets on `restore`, so a second parenthesised
/// (non-closure) group made the parser read tokens from a wrong source offset.
#[test]
fn test_multiple_parenthesised_groups_parse_correctly() {
    let src = r#"
fn main() {
    let a = (1 + 2) * (3 + 4)
    let b = (5 + 6) * (7 + 8)
    println(a + b)
}
"#;
    let mut parser = Parser::new(Lexer::new(src));
    let program = parser.parse_program();
    assert!(parser.diagnostics().is_empty(), "{:?}", parser.diagnostics());

    let mut products = Vec::new();
    if let Decl::Fn(f) = &program.declarations[0] {
        for stmt in &f.body.statements {
            if let Stmt::VarDecl { init: Some(expr), .. } = stmt {
                if let Expr::Binary { op: BinaryOp::Mul, .. } = expr {
                    products.push(format!("{:?}", expr));
                }
            }
        }
    }
    assert_eq!(products.len(), 2, "both products must parse as multiplications");
    assert!(products[0].contains("1") && products[0].contains("2") && products[0].contains("3") && products[0].contains("4"));
    assert!(products[1].contains("5") && products[1].contains("6") && products[1].contains("7") && products[1].contains("8"),
        "second group was read from a wrong offset: {}", products[1]);
}

/// Regression: `let mut x = 0;` failed to parse as a declaration and the parser
/// recovered into a bare assignment, so `x` was never declared.
#[test]
fn test_let_mut_binds_a_variable_instead_of_an_assignment() {
    let src = r#"
fn main() {
    let mut total = 0
    total = total + 1
}
"#;
    let mut parser = Parser::new(Lexer::new(src));
    let program = parser.parse_program();
    assert!(
        parser.diagnostics().is_empty(),
        "`let mut` must parse without diagnostics, got {:?}",
        parser.diagnostics()
    );
    let body = program
        .declarations
        .iter()
        .find_map(|d| match d {
            Decl::Fn(f) if f.name == "main" => Some(&f.body.statements),
            _ => None,
        })
        .expect("main");
    assert!(
        matches!(&body[0], Stmt::VarDecl { name, init: Some(_), .. } if name == "total"),
        "`let mut total = 0` must declare `total`, got {:?}",
        body[0]
    );
    assert!(matches!(&body[1], Stmt::Assign { target, .. } if target == "total"));
}

/// Regression: `a +` with nothing after the operator was accepted as `a`.
#[test]
fn test_a_dangling_operator_is_a_syntax_error() {
        let src = r#"
fn broken() -> i64 {
    1 +
}
"#;
        let mut parser = Parser::new(Lexer::new(src));
        parser.parse_program();
        let messages: Vec<String> = parser.diagnostics().iter().map(|d| d.message.clone()).collect();
        assert!(
            messages.iter().any(|m| m.contains("Expected an expression after `+`")),
            "{:?}",
            messages
        );
    }
