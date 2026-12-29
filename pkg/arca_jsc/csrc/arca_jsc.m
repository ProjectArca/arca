// Native macOS JavaScriptCore Runtime + Zero-Copy ACD3 Arena Bridge for Arca.
// Links macOS system JavaScriptCore.framework (0 KB binary bloat!) and exposes a
// 64 MiB demand-paged mmap linear arena directly to JS via JSObjectMakeArrayBufferWithBytesNoCopy.

#import <Foundation/Foundation.h>
#import <JavaScriptCore/JavaScriptCore.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>

// Symbols exported by pkg/arca3d_native/csrc/arca3d_metal.m
extern double arca3d_native_width(int64_t h);
extern double arca3d_native_height(int64_t h);
extern double arca3d_native_time_sec(void);
extern int64_t arca3d_native_render_cmdbuf(int64_t h, int64_t cmd_ptr);
extern int64_t arca3d_native_save_png(int64_t h, const char *path);
extern void arca3d_native_hud_clear(int64_t h);
extern void arca3d_native_hud_rect(int64_t h, double x, double y, double w, double hh, double r, int64_t fill_rgba, int64_t border_rgba);
extern void arca3d_native_hud_text(int64_t h, const char *text, double x, double y, double size, int64_t rgba);
extern int64_t arca3d_native_write_file_bytes(const char *path, int64_t ptr, int64_t len);

#define JSC_ARENA_CAP (64u * 1024u * 1024u) // 64 MiB demand-paged virtual arena

typedef struct {
    JSGlobalContextRef ctx;
    int64_t vp_handle;
    uint8_t *arena_base;
    size_t arena_used;
    size_t arena_cap;
    int should_quit;
} ArcaJscCtx;

static ArcaJscCtx *g_jsc_slots[8];
static ArcaJscCtx *g_active_jsc = NULL;

static ArcaJscCtx *get_jsc(int64_t h) {
    if (h <= 0 || h > 8) return NULL;
    return g_jsc_slots[h - 1];
}

static char *js_to_cstr(JSContextRef ctx, JSValueRef val) {
    JSStringRef s = JSValueToStringCopy(ctx, val, NULL);
    if (!s) return strdup("");
    size_t max_len = JSStringGetMaximumUTF8CStringSize(s);
    char *buf = (char *)malloc(max_len + 1);
    JSStringGetUTF8CString(s, buf, max_len);
    JSStringRelease(s);
    return buf;
}

static void log_js_exception(JSContextRef ctx, JSValueRef exc, const char *where) {
    if (!exc) return;
    char *msg = js_to_cstr(ctx, exc);
    fprintf(stderr, "[arca_jsc] JS error (%s): %s\n", where ? where : "eval", msg);
    if (JSValueIsObject(ctx, exc)) {
        JSObjectRef obj = JSValueToObject(ctx, exc, NULL);
        JSStringRef kStack = JSStringCreateWithUTF8CString("stack");
        JSValueRef st = JSObjectGetProperty(ctx, obj, kStack, NULL);
        JSStringRelease(kStack);
        if (st && !JSValueIsUndefined(ctx, st)) {
            char *s = js_to_cstr(ctx, st);
            fprintf(stderr, "%s\n", s);
            free(s);
        }
    }
    free(msg);
}

static void noop_dealloc(void *bytes, void *deallocatorContext) {
    (void)bytes; (void)deallocatorContext;
}

// --- Native Host Functions Exposed on globalThis.__arca ---

static JSValueRef jsc_fn_log(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                             size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)exc;
    for (size_t i = 0; i < argc; i++) {
        char *s = js_to_cstr(ctx, argv[i]);
        if (i > 0) fputc(' ', stdout);
        fputs(s, stdout);
        free(s);
    }
    fputc('\n', stdout);
    fflush(stdout);
    return JSValueMakeUndefined(ctx);
}

static JSValueRef jsc_fn_error(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                               size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)exc;
    fputs("[js:err] ", stderr);
    for (size_t i = 0; i < argc; i++) {
        char *s = js_to_cstr(ctx, argv[i]);
        if (i > 0) fputc(' ', stderr);
        fputs(s, stderr);
        free(s);
    }
    fputc('\n', stderr);
    fflush(stderr);
    return JSValueMakeUndefined(ctx);
}

static JSValueRef jsc_fn_time_ms(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                 size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)argc; (void)argv; (void)exc;
    return JSValueMakeNumber(ctx, arca3d_native_time_sec() * 1000.0);
}

static JSValueRef jsc_fn_vp_width(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                  size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)argc; (void)argv; (void)exc;
    ArcaJscCtx *c = g_active_jsc;
    return JSValueMakeNumber(ctx, c ? arca3d_native_width(c->vp_handle) : 1280.0);
}

static JSValueRef jsc_fn_vp_height(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                   size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)argc; (void)argv; (void)exc;
    ArcaJscCtx *c = g_active_jsc;
    return JSValueMakeNumber(ctx, c ? arca3d_native_height(c->vp_handle) : 720.0);
}

static JSValueRef jsc_fn_arena_alloc(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                     size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)exc;
    ArcaJscCtx *c = g_active_jsc;
    if (!c || argc < 1) return JSValueMakeNumber(ctx, -1);
    size_t n = (size_t)JSValueToNumber(ctx, argv[0], NULL);
    n = (n + 15u) & ~15u;
    if (c->arena_used + n > c->arena_cap) return JSValueMakeNumber(ctx, -1);
    size_t off = c->arena_used;
    c->arena_used += n;
    return JSValueMakeNumber(ctx, (double)off);
}

static JSValueRef jsc_fn_arena_mark(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                    size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)argc; (void)argv; (void)exc;
    ArcaJscCtx *c = g_active_jsc;
    return JSValueMakeNumber(ctx, c ? (double)c->arena_used : 0.0);
}

static JSValueRef jsc_fn_arena_reset(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                     size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)exc;
    ArcaJscCtx *c = g_active_jsc;
    if (c && argc >= 1) {
        size_t m = (size_t)JSValueToNumber(ctx, argv[0], NULL);
        if (m <= c->arena_used) c->arena_used = m;
    }
    return JSValueMakeUndefined(ctx);
}

// Writes 64-bit native pointer (arena_base + byte_offset) into arena u32 word pair [word_idx, word_idx+1]
static JSValueRef jsc_fn_write_ptr64(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                     size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)exc;
    ArcaJscCtx *c = g_active_jsc;
    if (!c || argc < 2) return JSValueMakeUndefined(ctx);
    size_t dst_byte_off = (size_t)JSValueToNumber(ctx, argv[0], NULL);
    size_t target_byte_off = (size_t)JSValueToNumber(ctx, argv[1], NULL);
    if (dst_byte_off + 8 <= c->arena_cap && target_byte_off < c->arena_cap) {
        uint64_t addr = (uint64_t)(uintptr_t)(c->arena_base + target_byte_off);
        uint32_t *w = (uint32_t *)(c->arena_base + dst_byte_off);
        w[0] = (uint32_t)(addr & 0xFFFFFFFFu);
        w[1] = (uint32_t)(addr >> 32);
    }
    return JSValueMakeUndefined(ctx);
}

static JSValueRef jsc_fn_submit_cmdbuf(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                       size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)exc;
    ArcaJscCtx *c = g_active_jsc;
    if (!c || argc < 1) return JSValueMakeNumber(ctx, 0);
    size_t off = (size_t)JSValueToNumber(ctx, argv[0], NULL);
    if (off >= c->arena_cap) return JSValueMakeNumber(ctx, 0);
    int64_t ok = arca3d_native_render_cmdbuf(c->vp_handle, (int64_t)(uintptr_t)(c->arena_base + off));
    return JSValueMakeNumber(ctx, (double)ok);
}

static JSValueRef jsc_fn_save_png(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                  size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)exc;
    ArcaJscCtx *c = g_active_jsc;
    if (!c || argc < 1) return JSValueMakeBoolean(ctx, false);
    char *path = js_to_cstr(ctx, argv[0]);
    int64_t ok = arca3d_native_save_png(c->vp_handle, path);
    free(path);
    return JSValueMakeBoolean(ctx, ok != 0);
}

static JSValueRef jsc_fn_quit(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                              size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)argc; (void)argv; (void)exc;
    if (g_active_jsc) g_active_jsc->should_quit = 1;
    return JSValueMakeUndefined(ctx);
}

static JSValueRef jsc_fn_hud_clear(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                   size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)argc; (void)argv; (void)exc;
    if (g_active_jsc) arca3d_native_hud_clear(g_active_jsc->vp_handle);
    return JSValueMakeUndefined(ctx);
}

static JSValueRef jsc_fn_hud_rect(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                  size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)exc;
    if (!g_active_jsc || argc < 7) return JSValueMakeUndefined(ctx);
    arca3d_native_hud_rect(
        g_active_jsc->vp_handle,
        JSValueToNumber(ctx, argv[0], NULL),
        JSValueToNumber(ctx, argv[1], NULL),
        JSValueToNumber(ctx, argv[2], NULL),
        JSValueToNumber(ctx, argv[3], NULL),
        JSValueToNumber(ctx, argv[4], NULL),
        (int64_t)(uint64_t)JSValueToNumber(ctx, argv[5], NULL),
        (int64_t)(uint64_t)JSValueToNumber(ctx, argv[6], NULL)
    );
    return JSValueMakeUndefined(ctx);
}

static JSValueRef jsc_fn_hud_text(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                  size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)exc;
    if (!g_active_jsc || argc < 5) return JSValueMakeUndefined(ctx);
    char *txt = js_to_cstr(ctx, argv[0]);
    arca3d_native_hud_text(
        g_active_jsc->vp_handle,
        txt,
        JSValueToNumber(ctx, argv[1], NULL),
        JSValueToNumber(ctx, argv[2], NULL),
        JSValueToNumber(ctx, argv[3], NULL),
        (int64_t)(uint64_t)JSValueToNumber(ctx, argv[4], NULL)
    );
    free(txt);
    return JSValueMakeUndefined(ctx);
}

static void free_file_dealloc(void *bytes, void *deallocatorContext) {
    (void)deallocatorContext;
    free(bytes);
}

static JSValueRef jsc_fn_read_file(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                   size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj;
    if (argc < 1) return JSValueMakeNull(ctx);
    char *path = js_to_cstr(ctx, argv[0]);
    FILE *f = fopen(path, "rb");
    free(path);
    if (!f) return JSValueMakeNull(ctx);
    fseek(f, 0, SEEK_END);
    long sz = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (sz < 0) { fclose(f); return JSValueMakeNull(ctx); }
    uint8_t *buf = (uint8_t *)malloc((size_t)sz + 1);
    size_t rd = fread(buf, 1, (size_t)sz, f);
    fclose(f);
    return JSObjectMakeTypedArrayWithBytesNoCopy(
        ctx, kJSTypedArrayTypeUint8Array, buf, rd, free_file_dealloc, NULL, exc
    );
}

static JSValueRef jsc_fn_read_text(JSContextRef ctx, JSObjectRef fn, JSObjectRef thisObj,
                                   size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)thisObj; (void)exc;
    if (argc < 1) return JSValueMakeNull(ctx);
    char *path = js_to_cstr(ctx, argv[0]);
    FILE *f = fopen(path, "rb");
    free(path);
    if (!f) return JSValueMakeNull(ctx);
    fseek(f, 0, SEEK_END);
    long sz = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (sz < 0) { fclose(f); return JSValueMakeNull(ctx); }
    char *buf = (char *)malloc((size_t)sz + 1);
    size_t rd = fread(buf, 1, (size_t)sz, f);
    buf[rd] = '\0';
    fclose(f);
    JSStringRef s = JSStringCreateWithUTF8CString(buf);
    free(buf);
    JSValueRef out = JSValueMakeString(ctx, s);
    JSStringRelease(s);
    return out;
}

static void set_fn(JSContextRef ctx, JSObjectRef obj, const char *name, JSObjectCallAsFunctionCallback cb) {
    JSStringRef k = JSStringCreateWithUTF8CString(name);
    JSObjectRef f = JSObjectMakeFunctionWithCallback(ctx, k, cb);
    JSObjectSetProperty(ctx, obj, k, f, kJSPropertyAttributeNone, NULL);
    JSStringRelease(k);
}

// Standard Web / Three.js browser globals shim evaluated once on VM creation
static const char *ARCA_JSC_PRELUDE =
"(function(g){\n"
"  g.window = g; g.self = g; g.globalThis = g;\n"
"  g.devicePixelRatio = 2;\n"
"  g.console = { log: (...a) => __arca.log(...a), warn: (...a) => __arca.log('[warn]', ...a), error: (...a) => __arca.error(...a) };\n"
"  g.performance = { now: () => __arca.timeMs() };\n"
"  const _rafs = new Map(); let _nextRaf = 1;\n"
"  g.requestAnimationFrame = (cb) => { const id = _nextRaf++; _rafs.set(id, cb); return id; };\n"
"  g.cancelAnimationFrame = (id) => { _rafs.delete(id); };\n"
"  const _timers = new Map(); let _nextT = 1;\n"
"  g.setTimeout = (cb, ms) => { const id = _nextT++; _timers.set(id, { cb, at: __arca.timeMs() + (ms || 0) }); return id; };\n"
"  g.clearTimeout = (id) => { _timers.delete(id); };\n"
"  g.queueMicrotask = (cb) => Promise.resolve().then(cb);\n"
"  g.__arca_tick_raf = (nowMs) => {\n"
"    for (const [id, t] of Array.from(_timers.entries())) {\n"
"      if (nowMs >= t.at) { _timers.delete(id); t.cb(); }\n"
"    }\n"
"    const batch = Array.from(_rafs.values());\n"
"    _rafs.clear();\n"
"    for (let i = 0; i < batch.length; i++) batch[i](nowMs);\n"
"    return batch.length;\n"
"  };\n"
"  // Minimal EventTarget for window & canvas (supports OrbitControls & keyboard controls!)\n"
"  function mkEventTarget(base) {\n"
"    const L = new Map();\n"
"    base.addEventListener = (t, fn) => { if (!L.has(t)) L.set(t, []); L.get(t).push(fn); };\n"
"    base.removeEventListener = (t, fn) => { const a = L.get(t); if (a) { const i = a.indexOf(fn); if (i >= 0) a.splice(i, 1); } };\n"
"    base.dispatchEvent = (ev) => { const a = L.get(ev.type); if (a) for (const fn of a) fn(ev); };\n"
"    return base;\n"
"  }\n"
"  mkEventTarget(g);\n"
"  const _canvas = mkEventTarget({\n"
"    style: {},\n"
"    get clientWidth() { return __arca.vpWidth(); },\n"
"    get clientHeight() { return __arca.vpHeight(); },\n"
"    get width() { return Math.round(__arca.vpWidth() * g.devicePixelRatio); },\n"
"    get height() { return Math.round(__arca.vpHeight() * g.devicePixelRatio); },\n"
"    getBoundingClientRect() { return { left: 0, top: 0, width: __arca.vpWidth(), height: __arca.vpHeight(), right: __arca.vpWidth(), bottom: __arca.vpHeight() }; },\n"
"    setPointerCapture() {}, releasePointerCapture() {}, focus() {}\n"
"  });\n"
"  g.__arca_canvas = _canvas;\n"
"  Object.defineProperty(g, 'innerWidth', { get: () => __arca.vpWidth() });\n"
"  Object.defineProperty(g, 'innerHeight', { get: () => __arca.vpHeight() });\n"
"  g.document = mkEventTarget({\n"
"    body: { appendChild() {}, style: {} },\n"
"    createElement: (tag) => (tag === 'canvas' ? _canvas : mkEventTarget({ style: {} })),\n"
"    createElementNS: (ns, tag) => (tag === 'canvas' ? _canvas : mkEventTarget({ style: {} })),\n"
"    getElementById: () => _canvas,\n"
"    querySelector: () => _canvas\n"
"  });\n"
"  g.__arca_on_event = (kind, code, x, y) => {\n"
"    const p = { preventDefault(){}, stopPropagation(){}, clientX: x, clientY: y, pageX: x, pageY: y, button: code, keyCode: code, which: code, pointerId: 1, pointerType: 'mouse' };\n"
"    if (kind === 2) { p.type = 'keydown'; p.key = String.fromCharCode(code); g.dispatchEvent(p); }\n"
"    else if (kind === 3) { p.type = 'keyup'; p.key = String.fromCharCode(code); g.dispatchEvent(p); }\n"
"    else if (kind === 4) { p.type = 'pointermove'; _canvas.dispatchEvent(p); g.dispatchEvent(p); p.type = 'mousemove'; _canvas.dispatchEvent(p); }\n"
"    else if (kind === 5) { p.type = 'pointerdown'; _canvas.dispatchEvent(p); p.type = 'mousedown'; _canvas.dispatchEvent(p); }\n"
"    else if (kind === 6) { p.type = 'pointerup'; _canvas.dispatchEvent(p); g.dispatchEvent(p); p.type = 'mouseup'; g.dispatchEvent(p); }\n"
"    else if (kind === 7) { p.type = 'wheel'; p.deltaX = x; p.deltaY = -y * 40; _canvas.dispatchEvent(p); }\n"
"    else if (kind === 8) { p.type = 'resize'; g.dispatchEvent(p); }\n"
"  };\n"
"  // TextDecoder / TextEncoder (UTF-8)\n"
"  g.TextDecoder = class TextDecoder {\n"
"    decode(buf) {\n"
"      const u8 = buf instanceof Uint8Array ? buf : new Uint8Array(buf.buffer || buf, buf.byteOffset || 0, buf.byteLength || buf.length);\n"
"      let out = '', i = 0;\n"
"      while (i < u8.length) {\n"
"        const c = u8[i++];\n"
"        if (c < 128) out += String.fromCharCode(c);\n"
"        else if ((c & 0xE0) === 0xC0) out += String.fromCharCode(((c & 31) << 6) | (u8[i++] & 63));\n"
"        else if ((c & 0xF0) === 0xE0) out += String.fromCharCode(((c & 15) << 12) | ((u8[i++] & 63) << 6) | (u8[i++] & 63));\n"
"        else { const cp = ((c & 7) << 18) | ((u8[i++] & 63) << 12) | ((u8[i++] & 63) << 6) | (u8[i++] & 63) - 0x10000; out += String.fromCharCode(0xD800 + (cp >> 10), 0xDC00 + (cp & 1023)); }\n"
"      }\n"
"      return out;\n"
"    }\n"
"  };\n"
"  g.TextEncoder = class TextEncoder {\n"
"    encode(str) {\n"
"      const a = [];\n"
"      for (let i = 0; i < str.length; i++) {\n"
"        const c = str.charCodeAt(i);\n"
"        if (c < 128) a.push(c);\n"
"        else if (c < 2048) a.push(0xC0 | (c >> 6), 0x80 | (c & 63));\n"
"        else a.push(0xE0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));\n"
"      }\n"
"      return new Uint8Array(a);\n"
"    }\n"
"  };\n"
"  // Local file & data: URI fetch() for GLTFLoader / FileLoader\n"
"  g.fetch = async (url) => {\n"
"    const u8 = __arca.readFile(String(url));\n"
"    if (!u8) return { ok: false, status: 404, arrayBuffer: async () => new ArrayBuffer(0), text: async () => '', json: async () => ({}) };\n"
"    return {\n"
"      ok: true, status: 200,\n"
"      arrayBuffer: async () => u8.buffer.slice(u8.byteOffset, u8.byteOffset + u8.byteLength),\n"
"      text: async () => new TextDecoder().decode(u8),\n"
"      json: async () => JSON.parse(new TextDecoder().decode(u8))\n"
"    };\n"
"  };\n"
"})(globalThis);\n";

// --- Exported C FFI Entrypoints for Arca ---

int64_t arca_jsc_available(void) { return 1; }

int64_t arca_jsc_create(int64_t vp_handle) {
    @autoreleasepool {
        int slot = -1;
        for (int i = 0; i < 8; i++) {
            if (!g_jsc_slots[i]) { slot = i; break; }
        }
        if (slot < 0) return 0;

        ArcaJscCtx *c = (ArcaJscCtx *)calloc(1, sizeof(ArcaJscCtx));
        c->vp_handle = vp_handle;
        c->arena_cap = JSC_ARENA_CAP;
        c->arena_base = (uint8_t *)mmap(NULL, c->arena_cap, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
        if (c->arena_base == MAP_FAILED) { free(c); return 0; }
        c->arena_used = 0;
        c->ctx = JSGlobalContextCreate(NULL);
        g_jsc_slots[slot] = c;
        g_active_jsc = c;

        JSObjectRef global = JSContextGetGlobalObject(c->ctx);
        JSObjectRef arca = JSObjectMake(c->ctx, NULL, NULL);

        // Expose the 64 MiB zero-copy linear arena directly as globalThis.__arca.memory (ArrayBuffer)
        JSValueRef exc = NULL;
        JSObjectRef memBuf = JSObjectMakeArrayBufferWithBytesNoCopy(
            c->ctx, c->arena_base, c->arena_cap, noop_dealloc, NULL, &exc
        );
        if (exc) log_js_exception(c->ctx, exc, "memBuf");
        JSStringRef kMem = JSStringCreateWithUTF8CString("memory");
        JSObjectSetProperty(c->ctx, arca, kMem, memBuf, kJSPropertyAttributeReadOnly, NULL);
        JSStringRelease(kMem);

        set_fn(c->ctx, arca, "log", jsc_fn_log);
        set_fn(c->ctx, arca, "error", jsc_fn_error);
        set_fn(c->ctx, arca, "timeMs", jsc_fn_time_ms);
        set_fn(c->ctx, arca, "vpWidth", jsc_fn_vp_width);
        set_fn(c->ctx, arca, "vpHeight", jsc_fn_vp_height);
        set_fn(c->ctx, arca, "alloc", jsc_fn_arena_alloc);
        set_fn(c->ctx, arca, "mark", jsc_fn_arena_mark);
        set_fn(c->ctx, arca, "reset", jsc_fn_arena_reset);
        set_fn(c->ctx, arca, "writePtr64", jsc_fn_write_ptr64);
        set_fn(c->ctx, arca, "submit", jsc_fn_submit_cmdbuf);
        set_fn(c->ctx, arca, "savePng", jsc_fn_save_png);
        set_fn(c->ctx, arca, "quit", jsc_fn_quit);
        set_fn(c->ctx, arca, "hudClear", jsc_fn_hud_clear);
        set_fn(c->ctx, arca, "hudRect", jsc_fn_hud_rect);
        set_fn(c->ctx, arca, "hudText", jsc_fn_hud_text);
        set_fn(c->ctx, arca, "readFile", jsc_fn_read_file);
        set_fn(c->ctx, arca, "readText", jsc_fn_read_text);

        JSStringRef kArca = JSStringCreateWithUTF8CString("__arca");
        JSObjectSetProperty(c->ctx, global, kArca, arca, kJSPropertyAttributeNone, NULL);
        JSStringRelease(kArca);

        // Install browser/Three.js prelude
        JSStringRef pCode = JSStringCreateWithUTF8CString(ARCA_JSC_PRELUDE);
        JSStringRef pUrl = JSStringCreateWithUTF8CString("arca:prelude.js");
        exc = NULL;
        JSEvaluateScript(c->ctx, pCode, NULL, pUrl, 1, &exc);
        JSStringRelease(pCode);
        JSStringRelease(pUrl);
        if (exc) log_js_exception(c->ctx, exc, "prelude");

        return (int64_t)(slot + 1);
    }
}

void arca_jsc_destroy(int64_t h) {
    ArcaJscCtx *c = get_jsc(h);
    if (!c) return;
    g_jsc_slots[h - 1] = NULL;
    if (g_active_jsc == c) g_active_jsc = NULL;
    if (c->ctx) JSGlobalContextRelease(c->ctx);
    if (c->arena_base) munmap(c->arena_base, c->arena_cap);
    free(c);
}

int64_t arca_jsc_eval(int64_t h, const char *code, const char *filename) {
    ArcaJscCtx *c = get_jsc(h);
    if (!c || !code) return 0;
    g_active_jsc = c;
    JSStringRef sCode = JSStringCreateWithUTF8CString(code);
    JSStringRef sUrl = JSStringCreateWithUTF8CString(filename ? filename : "<eval>");
    JSValueRef exc = NULL;
    JSEvaluateScript(c->ctx, sCode, NULL, sUrl, 1, &exc);
    JSStringRelease(sCode);
    JSStringRelease(sUrl);
    if (exc) {
        log_js_exception(c->ctx, exc, filename);
        return 0;
    }
    return 1;
}

int64_t arca_jsc_eval_file(int64_t h, const char *path) {
    if (!path) return 0;
    FILE *f = fopen(path, "rb");
    if (!f) {
        fprintf(stderr, "[arca_jsc] Cannot open JS file: %s\n", path);
        return 0;
    }
    fseek(f, 0, SEEK_END);
    long sz = ftell(f);
    fseek(f, 0, SEEK_SET);
    char *buf = (char *)malloc((size_t)sz + 1);
    size_t rd = fread(buf, 1, (size_t)sz, f);
    buf[rd] = '\0';
    fclose(f);
    int64_t ok = arca_jsc_eval(h, buf, path);
    free(buf);
    return ok;
}

void arca_jsc_dispatch_event(int64_t h, int64_t kind, int64_t code, double x, double y) {
    ArcaJscCtx *c = get_jsc(h);
    if (!c) return;
    g_active_jsc = c;
    JSObjectRef global = JSContextGetGlobalObject(c->ctx);
    JSStringRef kFn = JSStringCreateWithUTF8CString("__arca_on_event");
    JSValueRef fnVal = JSObjectGetProperty(c->ctx, global, kFn, NULL);
    JSStringRelease(kFn);
    if (JSValueIsObject(c->ctx, fnVal)) {
        JSObjectRef fn = JSValueToObject(c->ctx, fnVal, NULL);
        if (JSObjectIsFunction(c->ctx, fn)) {
            JSValueRef args[4] = {
                JSValueMakeNumber(c->ctx, (double)kind),
                JSValueMakeNumber(c->ctx, (double)code),
                JSValueMakeNumber(c->ctx, x),
                JSValueMakeNumber(c->ctx, y)
            };
            JSValueRef exc = NULL;
            JSObjectCallAsFunction(c->ctx, fn, global, 4, args, &exc);
            if (exc) log_js_exception(c->ctx, exc, "on_event");
        }
    }
}

int64_t arca_jsc_tick_raf(int64_t h, double now_ms) {
    ArcaJscCtx *c = get_jsc(h);
    if (!c) return 0;
    g_active_jsc = c;
    JSObjectRef global = JSContextGetGlobalObject(c->ctx);
    JSStringRef kFn = JSStringCreateWithUTF8CString("__arca_tick_raf");
    JSValueRef fnVal = JSObjectGetProperty(c->ctx, global, kFn, NULL);
    JSStringRelease(kFn);
    if (JSValueIsObject(c->ctx, fnVal)) {
        JSObjectRef fn = JSValueToObject(c->ctx, fnVal, NULL);
        if (JSObjectIsFunction(c->ctx, fn)) {
            JSValueRef arg = JSValueMakeNumber(c->ctx, now_ms);
            JSValueRef exc = NULL;
            JSValueRef res = JSObjectCallAsFunction(c->ctx, fn, global, 1, &arg, &exc);
            if (exc) { log_js_exception(c->ctx, exc, "tick_raf"); return 0; }
            return (int64_t)JSValueToNumber(c->ctx, res, NULL);
        }
    }
    return 0;
}

int64_t arca_jsc_arena_used(int64_t h) {
    ArcaJscCtx *c = get_jsc(h);
    return c ? (int64_t)c->arena_used : 0;
}

int64_t arca_jsc_should_quit(int64_t h) {
    ArcaJscCtx *c = get_jsc(h);
    return c ? (int64_t)c->should_quit : 1;
}
