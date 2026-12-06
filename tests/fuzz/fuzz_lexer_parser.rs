//! Standalone lexer & parser fuzzer binary driver (`SEC-06`).

use arca_lexer::Lexer;
use arca_parser::Parser;
use std::time::{Duration, Instant};

fn next_u64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn main() {
    let secs: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    let seeds = [
        "fn main() -> i32 { 1 + 2 }",
        "fn main() { ((((1)))) }",
        "struct A { x: i32 } extend A { fn f(self) -> i32 { self.x } }",
        "let x = \"abc\\u00\" + `hello ${1 + 2}`",
        "if true { return fail(\"x\") } else { 0 }",
    ];
    let tokens = [
        "(", ")", "{", "}", "[", "]", "+", "-", "*", "?", "!", "fn", "let", "if",
        "\"", "`", "${", "1", "a", "\n", ";", ".", "<", ">", "=", ":"
    ];

    let start = Instant::now();
    let limit = Duration::from_secs(secs);
    let mut rng: u64 = 0x85ebca6b9e3779b9;
    let mut iters: u64 = 0;

    while start.elapsed() < limit {
        let mut src = seeds[(next_u64(&mut rng) as usize) % seeds.len()].to_string();
        let mode = next_u64(&mut rng) % 4;
        if mode == 0 {
            let depth = (next_u64(&mut rng) % 400) as usize;
            src = format!("fn main() -> i32 {{ {}1{} }}", "(".repeat(depth), ")".repeat(depth));
        } else if mode == 1 {
            let cnt = (next_u64(&mut rng) % 40) + 1;
            src.clear();
            for _ in 0..cnt {
                src.push_str(tokens[(next_u64(&mut rng) as usize) % tokens.len()]);
                src.push(' ');
            }
        } else if mode == 2 {
            let mut bytes = src.into_bytes();
            for _ in 0..4 {
                if !bytes.is_empty() {
                    let idx = (next_u64(&mut rng) as usize) % bytes.len();
                    bytes[idx] = (next_u64(&mut rng) & 0xFF) as u8;
                }
            }
            src = String::from_utf8_lossy(&bytes).into_owned();
        }
        let mut p = Parser::new(Lexer::new(&src));
        let _ = p.parse_program();
        iters += 1;
    }
    println!("fuzz_lexer_parser: {} iterations in {}s, 0 crashes", iters, secs);
}
