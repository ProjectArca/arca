/* Portable QuickJS-NG host adapter for Arca pkg/jsc (Linux / cross-platform).
 * Implements the exact same 7 C FFI entrypoints as macOS JavaScriptCore (`arca_jsc.c`).
 */
#include "quickjs/quickjs.h"
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PATH_MAX
#define PATH_MAX 4096
#endif

#define ARCA_JSC_MAX_CTX 64

typedef struct {
    int in_use;
    JSRuntime *rt;
    JSContext *ctx;
    JSValue seek_fn;
    int has_seek_fn;
    char base_dir[PATH_MAX];
    char *res_buf;
    size_t res_cap;
    char *err_buf;
    size_t err_cap;
} ArcaQjsSlot;

static ArcaQjsSlot g_qjs_slots[ARCA_JSC_MAX_CTX];

const char *arca_jsc_backend_info(void) {
    return "QuickJS-NG (portable)";
}

static void qjs_store_buf(char **buf, size_t *cap, const char *s, size_t n) {
    if (n + 1 > *cap) {
        size_t nc = (n + 1) < 1024 ? 1024 : (n + 1) * 2;
        char *p = (char *)realloc(*buf, nc);
        if (!p) return;
        *buf = p;
        *cap = nc;
    }
    if (n > 0) memcpy(*buf, s, n);
    (*buf)[n] = '\0';
}

static void qjs_store_jsval_str(JSContext *ctx, char **buf, size_t *cap, JSValueConst val) {
    size_t len = 0;
    const char *s = JS_ToCStringLen(ctx, &len, val);
    if (!s) {
        qjs_store_buf(buf, cap, "", 0);
        return;
    }
    qjs_store_buf(buf, cap, s, len);
    JS_FreeCString(ctx, s);
}

static JSValue qjs_cb_console(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv) {
    (void)ctx; (void)this_val; (void)argc; (void)argv;
    return JS_UNDEFINED;
}

static JSValue qjs_cb_read_file(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv) {
    (void)this_val;
    if (argc < 1) return JS_NULL;
    const char *rel = JS_ToCString(ctx, argv[0]);
    if (!rel) return JS_NULL;

    const char *base = "";
    for (int i = 1; i < ARCA_JSC_MAX_CTX; i++) {
        if (g_qjs_slots[i].in_use && g_qjs_slots[i].ctx == ctx) {
            base = g_qjs_slots[i].base_dir;
            break;
        }
    }

    char full[PATH_MAX];
    if (rel[0] == '/' || base[0] == '\0') {
        snprintf(full, sizeof(full), "%s", rel);
    } else {
        const char *p = rel;
        if (p[0] == '.' && p[1] == '/') p += 2;
        snprintf(full, sizeof(full), "%s/%s", base, p);
    }
    JS_FreeCString(ctx, rel);

    FILE *f = fopen(full, "rb");
    if (!f) return JS_NULL;
    fseek(f, 0, SEEK_END);
    long sz = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (sz < 0 || sz > 64 * 1024 * 1024) {
        fclose(f);
        return JS_NULL;
    }
    char *data = (char *)malloc((size_t)sz + 1);
    if (!data) {
        fclose(f);
        return JS_NULL;
    }
    size_t rd = fread(data, 1, (size_t)sz, f);
    data[rd] = '\0';
    fclose(f);

    JSValue val = JS_NewStringLen(ctx, data, rd);
    free(data);
    return val;
}

static JSValue qjs_cb_gc(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv) {
    (void)this_val; (void)argc; (void)argv;
    JS_RunGC(JS_GetRuntime(ctx));
    return JS_UNDEFINED;
}

int64_t arca_jsc_create(void) {
    for (int i = 1; i < ARCA_JSC_MAX_CTX; i++) {
        if (!g_qjs_slots[i].in_use) {
            memset(&g_qjs_slots[i], 0, sizeof(ArcaQjsSlot));
            JSRuntime *rt = JS_NewRuntime();
            if (!rt) return 0;
            JS_SetMemoryLimit(rt, 256 * 1024 * 1024);
            JS_SetMaxStackSize(rt, 8 * 1024 * 1024);
            JSContext *ctx = JS_NewContext(rt);
            if (!ctx) {
                JS_FreeRuntime(rt);
                return 0;
            }
            g_qjs_slots[i].in_use = 1;
            g_qjs_slots[i].rt = rt;
            g_qjs_slots[i].ctx = ctx;
            g_qjs_slots[i].seek_fn = JS_UNDEFINED;
            g_qjs_slots[i].has_seek_fn = 0;

            JSValue global = JS_GetGlobalObject(ctx);

            /* console.{log,warn,error,info,debug} */
            JSValue cons = JS_NewObject(ctx);
            const char *cmethods[] = {"log", "warn", "error", "info", "debug"};
            for (int m = 0; m < 5; m++) {
                JS_SetPropertyStr(ctx, cons, cmethods[m], JS_NewCFunction(ctx, qjs_cb_console, cmethods[m], 0));
            }
            JS_SetPropertyStr(ctx, global, "console", cons);

            /* __arca_read_file */
            JS_SetPropertyStr(ctx, global, "__arca_read_file", JS_NewCFunction(ctx, qjs_cb_read_file, "__arca_read_file", 1));

            /* __arca_gc */
            JS_SetPropertyStr(ctx, global, "__arca_gc", JS_NewCFunction(ctx, qjs_cb_gc, "__arca_gc", 0));

            JS_FreeValue(ctx, global);

            qjs_store_buf(&g_qjs_slots[i].res_buf, &g_qjs_slots[i].res_cap, "", 0);
            qjs_store_buf(&g_qjs_slots[i].err_buf, &g_qjs_slots[i].err_cap, "", 0);
            return (int64_t)i;
        }
    }
    return 0;
}

void arca_jsc_set_base_dir(int64_t h, const char *dir) {
    if (h <= 0 || h >= ARCA_JSC_MAX_CTX || !g_qjs_slots[h].in_use) return;
    snprintf(g_qjs_slots[h].base_dir, sizeof(g_qjs_slots[h].base_dir), "%s", dir ? dir : "");
}

static const char *qjs_eval_internal(int64_t h, const char *code, const char *filename, int *ok_out) {
    if (ok_out) *ok_out = 0;
    if (h <= 0 || h >= ARCA_JSC_MAX_CTX || !g_qjs_slots[h].in_use) return "";
    ArcaQjsSlot *slot = &g_qjs_slots[h];
    qjs_store_buf(&slot->err_buf, &slot->err_cap, "", 0);

    const char *src = code ? code : "";
    const char *fn = filename ? filename : "<eval>";
    JSValue res = JS_Eval(slot->ctx, src, strlen(src), fn, JS_EVAL_TYPE_GLOBAL);

    if (JS_IsException(res)) {
        JSValue exc = JS_GetException(slot->ctx);
        qjs_store_jsval_str(slot->ctx, &slot->err_buf, &slot->err_cap, exc);
        JS_FreeValue(slot->ctx, exc);
        qjs_store_buf(&slot->res_buf, &slot->res_cap, "", 0);
        return "";
    }
    if (ok_out) *ok_out = 1;
    if (JS_IsUndefined(res) || JS_IsNull(res)) {
        JS_FreeValue(slot->ctx, res);
        qjs_store_buf(&slot->res_buf, &slot->res_cap, "", 0);
        return slot->res_buf;
    }
    qjs_store_jsval_str(slot->ctx, &slot->res_buf, &slot->res_cap, res);
    JS_FreeValue(slot->ctx, res);
    return slot->res_buf;
}

const char *arca_jsc_eval(int64_t h, const char *code, const char *filename) {
    return qjs_eval_internal(h, code, filename, NULL);
}

int64_t arca_jsc_eval_ok(int64_t h, const char *code, const char *filename) {
    int ok = 0;
    qjs_eval_internal(h, code, filename, &ok);
    return (int64_t)ok;
}

const char *arca_jsc_last_error(int64_t h) {
    if (h <= 0 || h >= ARCA_JSC_MAX_CTX || !g_qjs_slots[h].in_use) return "";
    return g_qjs_slots[h].err_buf ? g_qjs_slots[h].err_buf : "";
}

const char *arca_jsc_call_seek(int64_t h, double time_sec) {
    if (h <= 0 || h >= ARCA_JSC_MAX_CTX || !g_qjs_slots[h].in_use) return "";
    ArcaQjsSlot *slot = &g_qjs_slots[h];
    JSContext *ctx = slot->ctx;

    if (!slot->has_seek_fn) {
        JSValue global = JS_GetGlobalObject(ctx);
        JSValue fv = JS_GetPropertyStr(ctx, global, "__arca_seek");
        JS_FreeValue(ctx, global);
        if (JS_IsFunction(ctx, fv)) {
            slot->seek_fn = fv;
            slot->has_seek_fn = 1;
        } else {
            JS_FreeValue(ctx, fv);
        }
    }
    if (!slot->has_seek_fn) return "";

    JSValue arg = JS_NewFloat64(ctx, time_sec);
    JSValue res = JS_Call(ctx, slot->seek_fn, JS_UNDEFINED, 1, &arg);
    JS_FreeValue(ctx, arg);

    if (JS_IsException(res)) {
        JSValue exc = JS_GetException(ctx);
        qjs_store_jsval_str(ctx, &slot->err_buf, &slot->err_cap, exc);
        JS_FreeValue(ctx, exc);
        return "";
    }
    if (JS_IsUndefined(res) || JS_IsNull(res)) {
        JS_FreeValue(ctx, res);
        qjs_store_buf(&slot->res_buf, &slot->res_cap, "", 0);
        return slot->res_buf;
    }
    qjs_store_jsval_str(ctx, &slot->res_buf, &slot->res_cap, res);
    JS_FreeValue(ctx, res);
    return slot->res_buf;
}

void arca_jsc_destroy(int64_t h) {
    if (h <= 0 || h >= ARCA_JSC_MAX_CTX || !g_qjs_slots[h].in_use) return;
    ArcaQjsSlot *slot = &g_qjs_slots[h];
    if (slot->has_seek_fn) {
        JS_FreeValue(slot->ctx, slot->seek_fn);
        slot->seek_fn = JS_UNDEFINED;
        slot->has_seek_fn = 0;
    }
    if (slot->ctx) {
        JS_FreeContext(slot->ctx);
        slot->ctx = NULL;
    }
    if (slot->rt) {
        JS_FreeRuntime(slot->rt);
        slot->rt = NULL;
    }
    free(slot->res_buf);
    free(slot->err_buf);
    memset(slot, 0, sizeof(ArcaQjsSlot));
}
