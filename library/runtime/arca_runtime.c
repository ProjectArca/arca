#include "arca_runtime.h"
#include <stddef.h>
#include <string.h>
#include <stdlib.h>
#include <stdio.h>
#include <time.h>
#include <ctype.h>
#include <unistd.h>
#include <sys/stat.h>
#ifndef _WIN32
#include <sys/mman.h>
#ifndef MAP_ANONYMOUS
#define MAP_ANONYMOUS MAP_ANON
#endif
#endif

ArcaClosure* arca_closure_new(void* fn_ptr, const void* env_data, int64_t env_size) {
    size_t esz = env_size > 0 ? (size_t)env_size : 0;
    ArcaClosure* c = (ArcaClosure*)arca_scratch_alloc(sizeof(ArcaClosure) + esz);
    if (!c) return NULL;
    c->fn = fn_ptr;
    if (esz > 0 && env_data) {
        c->env = (void*)(c + 1);
        memcpy(c->env, env_data, esz);
    } else {
        c->env = NULL;
    }
    return c;
}

void arca_print_int(int64_t v) { printf("%lld", (long long)v); }
void arca_print_string(const char* s) { if (s) fwrite(s, strlen(s), 1, stdout); }
void arca_println_int(int64_t v) { printf("%lld\n", (long long)v); }
void arca_println_string(const char* s) { if (s) puts(s); else putchar('\n'); }

int64_t arca_time_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000LL + (int64_t)ts.tv_nsec;
}

int64_t arca_time_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000LL + ((int64_t)ts.tv_nsec / 1000000LL);
}

int64_t arca_unix_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    return (int64_t)ts.tv_sec * 1000LL + ((int64_t)ts.tv_nsec / 1000000LL);
}

int32_t arca_strcmp(const char* a, const char* b) {
    if (!a || !b) return a == b ? 0 : -1;
    return strcmp(a, b);
}

int32_t arca_starts_with(const char* s, const char* prefix) {
    if (!s || !prefix) return 0;
    return strncmp(s, prefix, strlen(prefix)) == 0 ? 1 : 0;
}

#define ARCA_SCRATCH_BASE_CAP (1024 * 1024)
typedef struct ArcaArenaChunk {
    struct ArcaArenaChunk* next;
    size_t cap;
    size_t off;
    char data[];
} ArcaArenaChunk;

static ArcaArenaChunk* g_arca_arena_base = NULL;
static ArcaArenaChunk* g_arca_arena_cur = NULL;
static int g_arca_scratch_depth = 0;
static uint64_t g_arca_scratch_gen = 1;

static ArcaArenaChunk* arca_arena_new_chunk(size_t cap) {
    ArcaArenaChunk* c = (ArcaArenaChunk*)malloc(sizeof(ArcaArenaChunk) + cap);
    if (!c) return NULL;
    c->next = NULL;
    c->cap = cap;
    c->off = 0;
    return c;
}

uint64_t arca_scratch_gen(void) {
    return g_arca_scratch_gen;
}

int64_t arca_scratch_gen_i64(void) {
    return (int64_t)g_arca_scratch_gen;
}

void arca_scratch_begin(void) {
    if (!g_arca_arena_base) {
        g_arca_arena_base = arca_arena_new_chunk(ARCA_SCRATCH_BASE_CAP);
    }
    if (g_arca_scratch_depth == 0 && g_arca_arena_base) {
        g_arca_arena_base->off = 0;
        g_arca_arena_cur = g_arca_arena_base;
    }
    g_arca_scratch_depth++;
}

void arca_scratch_end(void) {
    if (g_arca_scratch_depth > 0) {
        g_arca_scratch_depth--;
        if (g_arca_scratch_depth == 0) {
            if (g_arca_arena_base) {
                ArcaArenaChunk* extra = g_arca_arena_base->next;
                while (extra) {
                    ArcaArenaChunk* nxt = extra->next;
                    free(extra);
                    extra = nxt;
                }
                g_arca_arena_base->next = NULL;
                g_arca_arena_base->off = 0;
                g_arca_arena_cur = g_arca_arena_base;
            }
            g_arca_scratch_gen++;
        }
    }
}

void* arca_scratch_alloc(size_t n) {
    if (g_arca_scratch_depth > 0 && g_arca_arena_cur) {
        size_t aligned = (n + 7) & ~(size_t)7;
        if (g_arca_arena_cur->off + aligned <= g_arca_arena_cur->cap) {
            void* p = g_arca_arena_cur->data + g_arca_arena_cur->off;
            g_arca_arena_cur->off += aligned;
            return p;
        }
        size_t ncap = aligned > ARCA_SCRATCH_BASE_CAP ? aligned + 4096 : ARCA_SCRATCH_BASE_CAP;
        ArcaArenaChunk* nc = arca_arena_new_chunk(ncap);
        if (nc) {
            g_arca_arena_cur->next = nc;
            g_arca_arena_cur = nc;
            void* p = nc->data;
            nc->off = aligned;
            return p;
        }
    }
    return malloc(n);
}

/* ─── Safe Ref-Counted Immutable String (`ArcStr`) ──────────────────────────
 * C-ABI compatible (`const char*` points directly to `bytes[0]`).
 * Managed pointers are tracked in an open-addressed pointer hash-set so static
 * string literals and stack/arena strings are NEVER dereferenced before `ptr`
 * (100% UB-free, zero page-fault risk). Promoting a scratch-arena string with
 * `arca_str_own()` copies it once into a ref-counted heap block (rc=1); calling
 * `arca_str_own()` / `arca_str_retain()` on an existing `ArcStr` is O(1) rc++.
 */
typedef struct {
    uint32_t rc;
    uint32_t len;
    char bytes[];
} ArcaArcStr;

static const char** g_arcstr_set = NULL;
static size_t g_arcstr_cap = 0;
static size_t g_arcstr_count = 0;

static size_t arcstr_hash(const char* p) {
    uintptr_t v = (uintptr_t)p;
    v ^= v >> 33;
    v *= 0xff51afd7ed558ccdULL;
    v ^= v >> 33;
    return (size_t)v;
}

static void arcstr_set_grow(void) {
    size_t ncap = g_arcstr_cap == 0 ? 1024 : g_arcstr_cap * 2;
    const char** ntab = (const char**)calloc(ncap, sizeof(const char*));
    if (!ntab) return;
    size_t mask = ncap - 1;
    for (size_t i = 0; i < g_arcstr_cap; i++) {
        const char* p = g_arcstr_set[i];
        if (p && p != (const char*)1) {
            size_t slot = arcstr_hash(p) & mask;
            while (ntab[slot]) slot = (slot + 1) & mask;
            ntab[slot] = p;
        }
    }
    free(g_arcstr_set);
    g_arcstr_set = ntab;
    g_arcstr_cap = ncap;
}

static int arcstr_is_managed(const char* p) {
    if (!p || !g_arcstr_set || g_arcstr_cap == 0) return 0;
    size_t mask = g_arcstr_cap - 1;
    size_t slot = arcstr_hash(p) & mask;
    for (size_t i = 0; i < g_arcstr_cap; i++) {
        const char* cur = g_arcstr_set[slot];
        if (!cur) return 0;
        if (cur == p) return 1;
        slot = (slot + 1) & mask;
    }
    return 0;
}

static void arcstr_register(const char* p) {
    if (g_arcstr_count * 2 >= g_arcstr_cap) arcstr_set_grow();
    if (!g_arcstr_set) return;
    size_t mask = g_arcstr_cap - 1;
    size_t slot = arcstr_hash(p) & mask;
    while (g_arcstr_set[slot] && g_arcstr_set[slot] != (const char*)1) {
        slot = (slot + 1) & mask;
    }
    g_arcstr_set[slot] = p;
    g_arcstr_count++;
}

static void arcstr_unregister(const char* p) {
    if (!g_arcstr_set || g_arcstr_cap == 0) return;
    size_t mask = g_arcstr_cap - 1;
    size_t slot = arcstr_hash(p) & mask;
    for (size_t i = 0; i < g_arcstr_cap; i++) {
        const char* cur = g_arcstr_set[slot];
        if (!cur) return;
        if (cur == p) {
            g_arcstr_set[slot] = (const char*)1;
            if (g_arcstr_count > 0) g_arcstr_count--;
            return;
        }
        slot = (slot + 1) & mask;
    }
}

const char* arca_str_own(const char* s) {
    if (!s || !s[0]) return "";
    if (arcstr_is_managed(s)) {
        ArcaArcStr* h = (ArcaArcStr*)((char*)s - offsetof(ArcaArcStr, bytes));
        h->rc++;
        return s;
    }
    size_t n = strlen(s);
    ArcaArcStr* h = (ArcaArcStr*)malloc(sizeof(ArcaArcStr) + n + 1);
    if (!h) return "";
    h->rc = 1;
    h->len = (uint32_t)n;
    memcpy(h->bytes, s, n + 1);
    arcstr_register(h->bytes);
    return h->bytes;
}

const char* arca_str_retain(const char* s) {
    if (!s || !arcstr_is_managed(s)) return s ? s : "";
    ArcaArcStr* h = (ArcaArcStr*)((char*)s - offsetof(ArcaArcStr, bytes));
    h->rc++;
    return s;
}

void arca_str_release(const char* s) {
    if (!s || !arcstr_is_managed(s)) return;
    ArcaArcStr* h = (ArcaArcStr*)((char*)s - offsetof(ArcaArcStr, bytes));
    if (h->rc <= 1) {
        arcstr_unregister(s);
        free(h);
    } else {
        h->rc--;
    }
}

const char* arca_strcat(const char* a, const char* b) {
    if (!a) a = "";
    if (!b) b = "";
    size_t alen = strlen(a);
    size_t blen = strlen(b);
    char* result = (char*)arca_scratch_alloc(alen + blen + 1);
    if (!result) return a;
    memcpy(result, a, alen);
    memcpy(result + alen, b, blen + 1);
    return result;
}

int32_t arca_parse_int(const char* s) { return s ? (int32_t)atoi(s) : 0; }
int64_t arca_parse_i64(const char* s) { return s ? (int64_t)strtoll(s, NULL, 10) : 0; }

const char* arca_int_to_str(int64_t n) {
    char* buf = (char*)arca_scratch_alloc(32);
    if (!buf) {
        static _Thread_local char slots[32][32];
        static _Thread_local int idx = 0;
        buf = slots[idx];
        idx = (idx + 1) & 31;
    }
    snprintf(buf, 32, "%lld", (long long)n);
    return buf;
}

int32_t arca_str_rfind(const char* s, char c) {
    if (!s) return -1;
    const char* p = strrchr(s, c);
    return p ? (int32_t)(p - s) : -1;
}

const char* arca_str_slice(const char* s, int32_t start) {
    if (!s) return "";
    size_t len = strlen(s);
    if (start < 0 || (size_t)start >= len) return "";
    return s + start;
}

const char* arca_str_trim(const char* s) {
    if (!s) return "";
    while (*s == ' ' || *s == '\t' || *s == '\n' || *s == '\r') s++;
    return s;
}

int32_t arca_str_contains(const char* s, const char* sub) {
    if (!s || !sub) return 0;
    return strstr(s, sub) != NULL ? 1 : 0;
}

int64_t arca_str_len(const char* s) { return s ? (int64_t)strlen(s) : 0; }

int32_t arca_ends_with(const char* s, const char* suffix) {
    if (!s || !suffix) return 0;
    size_t slen = strlen(s);
    size_t suflen = strlen(suffix);
    if (suflen > slen) return 0;
    return strcmp(s + slen - suflen, suffix) == 0 ? 1 : 0;
}

static _Thread_local int64_t g_arca_last_error = 0;
int64_t __arca_get_last_error(void) { return g_arca_last_error; }
void __arca_clear_last_error(void) { g_arca_last_error = 0; }

#define ARCA_TRY_MAX 256
typedef struct { jmp_buf buf; int64_t value; } ArcaTryFrame;
static __thread ArcaTryFrame g_arca_try_frames[ARCA_TRY_MAX];
static __thread int32_t g_arca_try_depth = -1;

void __arca_try_push(void) {
    if (g_arca_try_depth + 1 >= ARCA_TRY_MAX) {
        fflush(stdout);
        fprintf(stderr, "Exception handler stack overflow (more than %d nested try blocks)\n", ARCA_TRY_MAX);
        exit(70);
    }
    g_arca_try_depth++;
}

jmp_buf* __arca_try_jmpbuf(void) { return &g_arca_try_frames[g_arca_try_depth].buf; }
void __arca_try_pop(void) { if (g_arca_try_depth >= 0) g_arca_try_depth--; }
int64_t __arca_try_value(void) { return g_arca_try_frames[g_arca_try_depth].value; }

void __arca_throw(int64_t err) {
    if (g_arca_try_depth < 0) {
        fflush(stdout);
        fprintf(stderr, "Uncaught exception: %lld\n", (long long)err);
        exit(70);
    }
    g_arca_try_frames[g_arca_try_depth].value = err;
    longjmp(g_arca_try_frames[g_arca_try_depth].buf, 1);
}

void __arca_assert_eq(int64_t actual, int64_t expected) {
    if (actual == expected) {
        printf("  ✓ PASS\n");
    } else {
        printf("  ✗ FAIL (expected %lld, got %lld)\n", (long long)expected, (long long)actual);
        _exit(1);
    }
}

void __arca_assert_throw(int64_t fn_ptr) {
    if (!fn_ptr) {
        printf("  ✗ FAIL (assert_throw received no function to call)\n");
        _exit(1);
    }
    __arca_try_push();
    if (setjmp(*__arca_try_jmpbuf()) == 0) {
        ((void (*)(void))(intptr_t)fn_ptr)();
        __arca_try_pop();
        printf("  ✗ FAIL (expected an exception, none was thrown)\n");
        _exit(1);
    }
    __arca_try_pop();
    printf("  ✓ PASS (exception caught)\n");
}

void __arca_match_snapshot(int64_t actual) {
    const char* actual_str = (const char*)actual;
    const char* key = getenv("__arca_snapshot_key");
    if (!key || *key == 0) {
        printf("  ✓ (snapshot: %s)\n", actual_str ? actual_str : "null");
        return;
    }
    char path[512];
    snprintf(path, sizeof(path), "__snapshots__/%s.snap", key);
    mkdir("__snapshots__", 0755);
    char expected[65536] = {0};
    FILE* f = fopen(path, "r");
    if (f) {
        fread(expected, 1, sizeof(expected) - 1, f);
        expected[sizeof(expected) - 1] = 0;
        fclose(f);
    }
    const char* actual_cmp = actual_str ? actual_str : "";
    if (strcmp(expected, actual_cmp) != 0) {
        printf("  ✗ FAIL (snapshot mismatch for %s)\n", key);
        if (getenv("__arca_update_snapshots")) {
            f = fopen(path, "w");
            if (f) { fputs(actual_cmp, f); fclose(f); }
        }
        _exit(1);
    }
    printf("  ✓ (snapshot match)\n");
}

typedef struct { int32_t tag; int64_t val; } ArcaResult;
int64_t arca_result_ok(int64_t val) {
    ArcaResult* r = (ArcaResult*)malloc(sizeof(ArcaResult));
    r->tag = 0; r->val = val;
    return (int64_t)r;
}
int64_t arca_result_err(int64_t err) {
    ArcaResult* r = (ArcaResult*)malloc(sizeof(ArcaResult));
    r->tag = 1; r->val = err;
    return (int64_t)r;
}
int32_t arca_result_is_ok(int64_t res) { return res && ((ArcaResult*)res)->tag == 0 ? 1 : 0; }
int64_t arca_result_unwrap(int64_t res) { return res ? ((ArcaResult*)res)->val : 0; }
int64_t arca_option_some(int64_t val) { return arca_result_ok(val); }
int32_t arca_option_is_some(int64_t opt) { return arca_result_is_ok(opt); }

int64_t __arca_str_is_empty(const char* s) { return !s || *s == 0 ? 1 : 0; }
const char* __arca_str_at(const char* s, int64_t i) {
    static char buf[2];
    if (!s || i < 0 || i >= (int64_t)strlen(s)) { buf[0] = 0; return buf; }
    buf[0] = s[i]; buf[1] = 0;
    return buf;
}
const char* __arca_str_lower(const char* s) {
    static char buf[4096];
    if (!s) return "";
    size_t i;
    for (i = 0; s[i] && i < sizeof(buf) - 1; i++) buf[i] = (char)tolower((unsigned char)s[i]);
    buf[i] = 0;
    return buf;
}
const char* __arca_str_upper(const char* s) {
    static char buf[4096];
    if (!s) return "";
    size_t i;
    for (i = 0; s[i] && i < sizeof(buf) - 1; i++) buf[i] = (char)toupper((unsigned char)s[i]);
    buf[i] = 0;
    return buf;
}
const char* __arca_str_repeat(const char* s, int64_t n) {
    static char buf[4096];
    if (!s) return "";
    buf[0] = 0;
    size_t len = strlen(s);
    int64_t pos = 0;
    for (int64_t i = 0; i < n && pos < (int64_t)sizeof(buf) - (int64_t)len; i++) {
        memcpy(buf + pos, s, len);
        pos += (int64_t)len;
    }
    buf[pos] = 0;
    return buf;
}
const char* __arca_str_lines(const char* s) { return s ? s : ""; }
int32_t __arca_str_find(const char* s, const char* sub) {
    if (!s || !sub) return -1;
    const char* p = strstr(s, sub);
    return p ? (int32_t)(p - s) : -1;
}
int32_t __arca_str_count(const char* s, const char* sub) {
    if (!s || !sub || !*sub) return 0;
    int32_t count = 0; const char* p = s;
    while ((p = strstr(p, sub)) != NULL) { count++; p++; }
    return count;
}
const char* __arca_hostname(void) {
    static char buf[256];
    if (gethostname(buf, sizeof(buf)) == 0) { buf[sizeof(buf)-1] = 0; return buf; }
    return "unknown";
}
const char* __arca_username(void) {
    const char* u = getenv("USER");
    return u ? u : "unknown";
}

void arca_sleep_ms(int64_t ms) {
    struct timespec ts;
    ts.tv_sec = ms / 1000;
    ts.tv_nsec = (ms % 1000) * 1000000L;
    nanosleep(&ts, NULL);
}
int64_t arca_duration_ms(int64_t ms) { return ms; }
int64_t arca_timer_start(void) { return arca_time_ms(); }
int64_t arca_timer_stop(int64_t timer) { return arca_time_ms() - timer; }

const char* arca_env_get(const char* name) {
    if (!name) return "";
    const char* v = getenv(name);
    return v ? v : "";
}
int32_t arca_env_set(const char* name, const char* value) {
    if (!name || !value) return -1;
    return setenv(name, value, 1) == 0 ? 0 : -1;
}
const char* arca_current_dir(void) {
    char* cwd = getcwd(NULL, 0);
    return cwd ? cwd : "";
}
static int g_arca_argc = 0;
static char** g_arca_argv = NULL;

#if (defined(__APPLE__) || (defined(__linux__) && defined(__GLIBC__)))
#include <execinfo.h>
#include <signal.h>
#include <unistd.h>
static void arca_crash_signal_handler(int sig) {
    const char* msg = "\n[arca] fatal signal ";
    ssize_t _w = write(STDERR_FILENO, msg, strlen(msg));
    (void)_w;
    char num[16];
    int n = snprintf(num, sizeof(num), "%d (backtrace):\n", sig);
    if (n > 0) {
        _w = write(STDERR_FILENO, num, (size_t)n);
        (void)_w;
    }
    void* frames[32];
    int count = backtrace(frames, 32);
    if (count > 0) backtrace_symbols_fd(frames, count, STDERR_FILENO);
    signal(sig, SIG_DFL);
    raise(sig);
}
static void arca_install_crash_handler(void) {
    const char* dis = getenv("ARCA_NO_BACKTRACE");
    if (dis && dis[0] == '1') return;
    signal(SIGSEGV, arca_crash_signal_handler);
    signal(SIGBUS, arca_crash_signal_handler);
    signal(SIGILL, arca_crash_signal_handler);
}
#else
static void arca_install_crash_handler(void) {}
#endif

void arca_panic(const char* msg) {
    const char* prefix = "[arca] panic: ";
    ssize_t _w = write(STDERR_FILENO, prefix, strlen(prefix));
    (void)_w;
    if (msg) {
        _w = write(STDERR_FILENO, msg, strlen(msg));
        (void)_w;
    }
    _w = write(STDERR_FILENO, "\n", 1);
    (void)_w;
#if (defined(__APPLE__) || (defined(__linux__) && defined(__GLIBC__)))
    void* frames[32];
    int count = backtrace(frames, 32);
    if (count > 0) backtrace_symbols_fd(frames, count, STDERR_FILENO);
#endif
    exit(101);
}

void arca_set_args(int argc, char** argv) {
    g_arca_argc = argc;
    g_arca_argv = argv;
    arca_install_crash_handler();
}
int32_t arca_env_argc(void) { return (int32_t)g_arca_argc; }
const char* arca_env_args(int index) {
    if (index < 0 || index >= g_arca_argc || !g_arca_argv || !g_arca_argv[index]) return "";
    return g_arca_argv[index];
}

const char* arca_stdin_read_line(void) {
    static char buf[4096];
    if (!fgets(buf, sizeof(buf), stdin)) return "";
    size_t len = strlen(buf);
    if (len > 0 && buf[len-1] == '\n') buf[len-1] = 0;
    return buf;
}
void arca_stdout_write(const char* s) { if (s) fputs(s, stdout); }
void arca_stderr_write(const char* s) { if (s) fputs(s, stderr); }
void arca_exit(int64_t code) { exit((int)code); }

static int64_t g_arca_rt_slots[256];
int64_t arca_rt_slot_get(int64_t idx) {
    return (idx >= 0 && idx < 256) ? g_arca_rt_slots[idx] : 0;
}
void arca_rt_slot_set(int64_t idx, int64_t val) {
    if (idx >= 0 && idx < 256) g_arca_rt_slots[idx] = val;
}

/* Contiguous virtual-reserved linear bump arena (256 MiB virtual, demand-paged physical RAM).
 * Provides identical zero-GC bump + O(1) mark/reset semantics as the WASM linear memory backend. */
#define ARCA_LINEAR_ARENA_CAP ((size_t)256 * 1024 * 1024)
static uint8_t* g_arca_lin_base = NULL;
static size_t g_arca_lin_cap = 0;
static size_t g_arca_lin_off = 0;

static void arca_lin_ensure_init(void) {
    if (g_arca_lin_base) return;
#ifndef _WIN32
    void* mem = mmap(NULL, ARCA_LINEAR_ARENA_CAP, PROT_READ | PROT_WRITE,
                     MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (mem && mem != MAP_FAILED) {
        g_arca_lin_base = (uint8_t*)mem;
        g_arca_lin_cap = ARCA_LINEAR_ARENA_CAP;
        g_arca_lin_off = 16; /* reserve offset 0 as sentinel */
        return;
    }
#endif
    size_t fallback_cap = (size_t)64 * 1024 * 1024;
    g_arca_lin_base = (uint8_t*)calloc(1, fallback_cap);
    g_arca_lin_cap = g_arca_lin_base ? fallback_cap : 0;
    g_arca_lin_off = 16;
}

int64_t arca_lin_alloc(int64_t bytes) {
    arca_lin_ensure_init();
    size_t sz = bytes > 0 ? (size_t)bytes : 8;
    size_t aligned = (sz + 7u) & ~(size_t)7u;
    if (!g_arca_lin_base || g_arca_lin_off + aligned > g_arca_lin_cap) {
        void* p = calloc(1, aligned);
        return (int64_t)(uintptr_t)p;
    }
    uint8_t* ptr = g_arca_lin_base + g_arca_lin_off;
    g_arca_lin_off += aligned;
    return (int64_t)(uintptr_t)ptr;
}

int64_t arca_lin_mark(void) {
    arca_lin_ensure_init();
    return (int64_t)g_arca_lin_off;
}

void arca_lin_reset(int64_t mark) {
    arca_lin_ensure_init();
    if (mark < 16) mark = 16;
    if ((size_t)mark <= g_arca_lin_cap) {
        g_arca_lin_off = (size_t)mark;
    }
}

int64_t arca_lin_heap_ptr(void) {
    arca_lin_ensure_init();
    return (int64_t)g_arca_lin_off;
}

void arca_mem_zero(int64_t ptr, int64_t bytes) {
    if (ptr && bytes > 0) memset((void*)(uintptr_t)ptr, 0, (size_t)bytes);
}

void arca_mem_copy(int64_t dst, int64_t src, int64_t bytes) {
    if (dst && src && bytes > 0) memmove((void*)(uintptr_t)dst, (const void*)(uintptr_t)src, (size_t)bytes);
}

void arca_mem_store_f32(int64_t ptr, double val) {
    float f = (float)val;
    memcpy((void*)(uintptr_t)ptr, &f, sizeof(float));
}

double arca_mem_load_f32(int64_t ptr) {
    float f = 0.0f;
    memcpy(&f, (const void*)(uintptr_t)ptr, sizeof(float));
    return (double)f;
}

void arca_mem_store_f64(int64_t ptr, double val) {
    memcpy((void*)(uintptr_t)ptr, &val, sizeof(double));
}

double arca_mem_load_f64(int64_t ptr) {
    double d = 0.0;
    memcpy(&d, (const void*)(uintptr_t)ptr, sizeof(double));
    return d;
}

void arca_mem_store_i32(int64_t ptr, int64_t val) {
    int32_t v = (int32_t)val;
    memcpy((void*)(uintptr_t)ptr, &v, sizeof(int32_t));
}

int64_t arca_mem_load_i32(int64_t ptr) {
    int32_t v = 0;
    memcpy(&v, (const void*)(uintptr_t)ptr, sizeof(int32_t));
    return (int64_t)v;
}

void arca_mem_store_u32(int64_t ptr, int64_t val) {
    uint32_t v = (uint32_t)val;
    memcpy((void*)(uintptr_t)ptr, &v, sizeof(uint32_t));
}

int64_t arca_mem_load_u32(int64_t ptr) {
    uint32_t v = 0;
    memcpy(&v, (const void*)(uintptr_t)ptr, sizeof(uint32_t));
    return (int64_t)v;
}

void arca_mem_store_u8(int64_t ptr, int64_t val) {
    uint8_t v = (uint8_t)(val & 0xFF);
    *((uint8_t*)(uintptr_t)ptr) = v;
}

int64_t arca_mem_load_u8(int64_t ptr) {
    return (int64_t)(*((const uint8_t*)(uintptr_t)ptr));
}

int64_t arca_f32_bits(double val) {
    float f = (float)val;
    uint32_t bits = 0;
    memcpy(&bits, &f, sizeof(uint32_t));
    return (int64_t)bits;
}
