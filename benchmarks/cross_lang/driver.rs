use std::{
    fs::File,
    hint::black_box,
    io::{BufWriter, Write},
    time::Instant,
};

type Kernel = unsafe extern "C" fn(u64) -> u64;

const NUM_ARMS: usize = 5;
const ARMS: [&str; NUM_ARMS] = ["arca_c", "arca_cl", "rust", "blood", "go"];
const ROUNDS: i32 = 50; // 10 balanced 5x5 Latin-square blocks (every arm visits every slot 10x)

struct Job {
    name: &'static str,
    n: usize,
    f: [Kernel; NUM_ARMS],
}

macro_rules! job {
    ($name:literal, $n:literal, $($func:ident),+) => {{
        extern "C" { $(fn $func(seed: u64) -> u64;)+ }
        Job { name: $name, n: $n, f: [$($func),+] }
    }}
}

extern "C" {
    fn blood_last_trap_code() -> i32;
}

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut x = *state;
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn shuffle<T>(a: &mut [T], state: &mut u64) {
    for i in (1..a.len()).rev() {
        let j = next(state) as usize % (i + 1);
        a.swap(i, j);
    }
}

/// Generate a randomized 5x5 Latin square: each arm appears in every position 0..5 once.
fn latin_block(state: &mut u64) -> [[usize; NUM_ARMS]; NUM_ARMS] {
    let mut perm = [0, 1, 2, 3, 4];
    shuffle(&mut perm, state);
    let mut block = [[0usize; NUM_ARMS]; NUM_ARMS];
    for r in 0..NUM_ARMS {
        for c in 0..NUM_ARMS {
            block[r][c] = perm[(r + c) % NUM_ARMS];
        }
    }
    shuffle(&mut block, state);
    block
}

#[inline(never)]
fn batch(f: Kernel, seeds: &[u64], results: &mut [u64]) -> u128 {
    let f = black_box(f);
    let t = Instant::now();
    for (&seed, out) in seeds.iter().zip(results.iter_mut()) {
        *out = unsafe { f(seed) };
    }
    black_box(results);
    t.elapsed().as_nanos()
}

fn main() {
    let jobs = [
        job!("sieve", 256, ac_sieve, acl_sieve, rust_sieve, bl_sieve, go_sieve),
        job!("heapsort", 40, ac_heapsort, acl_heapsort, rust_heapsort, bl_heapsort, go_heapsort),
        job!("queens", 28, ac_queens, acl_queens, rust_queens, bl_queens, go_queens),
        job!("collatz", 5, ac_collatz, acl_collatz, rust_collatz, bl_collatz, go_collatz),
        job!("matrix", 320, ac_matrix, acl_matrix, rust_matrix, bl_matrix, go_matrix),
        job!("mandel", 2, ac_mandel, acl_mandel, rust_mandel, bl_mandel, go_mandel),
    ];

    let args: Vec<String> = std::env::args().collect();

    // Oracle check mode: print seed + all 6 results after checking all 5 arms match exactly.
    if args.get(1).map(|s| s.as_str()) == Some("--oracle") {
        let oracle_seeds: [u64; 4] = [0, u64::MAX, 0xD1B54A32D192ED06, 0x8CB92BA72F3D8DDB];
        for &seed in &oracle_seeds {
            let mut vals = [0u64; 6];
            for (ji, j) in jobs.iter().enumerate() {
                let mut ref_val = 0u64;
                for a in 0..NUM_ARMS {
                    let v = unsafe { (j.f[a])(seed) };
                    if a == 3 {
                        assert_eq!(unsafe { blood_last_trap_code() }, 0);
                    }
                    if a == 0 {
                        ref_val = v;
                    } else {
                        assert_eq!(
                            ref_val, v,
                            "ORACLE MISMATCH task={} seed={} arm={} got={} expected={}",
                            j.name, seed, ARMS[a], v, ref_val
                        );
                    }
                }
                vals[ji] = ref_val;
            }
            println!(
                "{} {} {} {} {} {} {}",
                seed, vals[0], vals[1], vals[2], vals[3], vals[4], vals[5]
            );
        }
        return;
    }

    let mut ledger = BufWriter::new(File::create(args.get(1).expect("answers.csv path")).unwrap());
    let mut state = 0x5ca1ab1e2026ab00u64;
    let mut sequence = [0, 1, 2, 3, 4, 5];
    let mut block = latin_block(&mut state);

    println!("task,round,position,arm,seed_state,n,ns,digest");
    writeln!(ledger, "task,round,seed,value").unwrap();

    // Two full warmup rounds (-2, -1), followed by 50 balanced rounds (10 Latin blocks of 5).
    for r in -2i32..ROUNDS {
        if r >= 0 && r % (NUM_ARMS as i32) == 0 {
            block = latin_block(&mut state);
        }
        shuffle(&mut sequence, &mut state);
        for id in sequence {
            let j = &jobs[id];
            let base = state;
            let seeds: Vec<_> = (0..j.n).map(|_| next(&mut state)).collect();
            let mut reference = vec![0u64; j.n];
            let mut dst = vec![0u64; j.n];
            let arms = block[r.rem_euclid(NUM_ARMS as i32) as usize];
            let mut times = [0u128; NUM_ARMS];
            for (p, &a) in arms.iter().enumerate() {
                dst.fill(0);
                times[p] = batch(j.f[a], &seeds, &mut dst);
                if a == 3 {
                    assert_eq!(unsafe { blood_last_trap_code() }, 0);
                }
                assert!(dst.iter().all(|&x| x > 0), "zero result in {} {}", j.name, ARMS[a]);
                if p == 0 {
                    reference.copy_from_slice(&dst);
                } else {
                    assert_eq!(
                        reference, dst,
                        "MISMATCH task={} round={} arm={}",
                        j.name, r, ARMS[a]
                    );
                }
            }
            if r < 0 {
                continue;
            }
            let mut digest = 0u64;
            for (s, x) in seeds.iter().zip(&reference) {
                digest = digest.rotate_left(7) ^ x;
                writeln!(ledger, "{},{r},{s},{x}", j.name).unwrap();
            }
            for (p, &a) in arms.iter().enumerate() {
                println!(
                    "{},{r},{p},{},{base},{},{},{digest}",
                    j.name, ARMS[a], j.n, times[p]
                );
            }
        }
    }
    ledger.flush().unwrap();
}
