# Arca Revival Plan DAG (v0.3.2 -> v0.5.0)

Status: R2 Active (R0 + R1 Complete, R2-01..R2-03 Verified)
Target: Stabilkan core compiler & runtime sebelum lanjut Roadmap 4 (AI stdlib & tooling).

## Keputusan Desain yang Dikunci
1. **Identitas Bahasa:** Sintaks TypeScript-like, native-compiled ke C (`AIR -> C -> Clang/GCC`), first-class C FFI, work-stealing concurrency.
2. **Memory Model:** Explicit allocators/arena (`library/alloc`) untuk kontrol manual + Perceus-style RC & in-place reuse untuk tipe high-level (string, dynamic array, closure). `arca-borrowck` diperkecil menjadi cek ringan (use-after-free & escape check), bukan borrow checker penuh ala Rust.
3. **Verifikasi (Oracle):** Setiap program di `tests/corpus/` harus menghasilkan output identik antara `AIR` reference interpreter dan binary C (dengan `-fsanitize=address,undefined`).
4. **Tooling Freeze:** Tidak ada fitur baru di `arca-lsp`, `arca-pkg`, `arca-fmt`, dan AI stdlib sampai R2 selesai.

## Ring 0: Hygiene, Baseline & Crate DAG (Target: Hari 1-3)
- [x] R0-01: Jalankan `cargo test` di `main` dan catat semua test yang gagal/flaky sebagai baseline.
- [x] R0-02: Bersihkan root repo (hapus file nyasar `-a`, pindahkan `mock_api.py` ke `tests/`).
- [x] R0-03: Buat `docs/spec.md` ringkas yang merangkum sintaks aktif, instruksi `AIR`, dan RFC-0005 / RFC-0009 / RFC-0010.
- [x] R0-04: Audit `Cargo.toml` di 18 crate agar dependensi strictly acyclic:
      - L0: `arca-diagnostics`, `arca-ast`
      - L1: `arca-lexer`, `arca-parser`, `arca-hir`, `arca-modules`
      - L2: `arca-typechecker`, `arca-capabilities`, `arca-borrowck`
      - L3: `arca-air`, `arca-ffi`
      - L4: `arca-backend`, `arca-rt`, `arca-stdlib`
      - L5: `arca-cli`, `arca-fmt`, `arca-lsp`, `arca-pkg`

## Ring 1: AIR Oracle & Golden Corpus (Target: Minggu 1-2)
- [x] R1-01: Buat crate/modul `arca-air-eval` (reference interpreter sederhana langsung di atas `arca-air`).
- [x] R1-02: Buat 2-way differential test runner: `AIR eval == C binary` (stdout, exit code, error value).
- [x] R1-03: Aktifkan ASan + UBSan (`-fsanitize=address,undefined`) di pipeline kompilasi test C backend + `arca_runtime.c`.
- [x] R1-04: Kurasi 20 program end-to-end di `tests/corpus/`:
      - 01-05: Primitif, kontrol alur, fungsi, rekursi, array literal `[1, 2, 3]`
      - 06-10: Struct, error handling, modules, `comptime`, capabilities (`RFC-0005`)
      - 11-15: Allocator/arena, string/slice lifetime, Perceus RC reuse, escape check
      - 16-20: `spawn` work-stealing (`RFC-0010`), C FFI (`RFC-0009`), pure-Arca HTTP route

## Ring 2: Core Hardening -> Rilis v0.4.0 (Target: Minggu 3-4)
- [x] R2-01: Perbaiki semua divergence antara `arca-air-eval` dan `arca-backend` sampai 20/20 corpus hijau.
- [x] R2-02: Nol warning/error dari ASan & UBSan di `arca_runtime.c` dan generated C.
- [x] R2-03: Tambahkan CI workflow (GitHub Actions) yang menjalankan unit test + 2-way oracle + ASan/UBSan di setiap push.
- [ ] R2-04: Tag rilis `v0.4.0` (Verified Core).

## Ring 3: Dataflow-Lite Parallelism (Opsional, Inspirasi Zed)
- [ ] R3-01: Tambahkan operasi koleksi paralel deterministik (`par_map`, `par_filter`, `par_fold`) di atas work-stealing `arca-rt`.
- [ ] R3-02: Verifikasi hasil deterministik pada 1 thread vs N threads lewat corpus test.

## Ring 4: Unfreeze Roadmap 4 & Ecosystem -> v0.5.0
- [ ] R4-01: Lanjutkan Roadmap 4 Phase 2 (AI Standard Library) di atas core yang sudah terverifikasi.
- [ ] R4-02: Hidupkan kembali pengembangan `arca-lsp`, `arca-pkg`, dan `arca-fmt`.