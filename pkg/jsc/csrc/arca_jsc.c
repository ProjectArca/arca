/* Arca first-party JavaScriptCore host adapter (macOS JavaScriptCore.framework).
 * Zero stack-swapping, zero per-frame allocations on the hot seek() path.
 */
#include <JavaScriptCore/JavaScript.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <limits.h>

#define ARCA_JSC_MAX_CTX 64

typedef struct {
    int in_use;
    JSGlobalContextRef ctx;
    JSObjectRef seek_fn;
    char base_dir[PATH_MAX];
    char *res_buf;
    size_t res_cap;
    char *err_buf;
    size_t err_cap;
} ArcaJscSlot;

static ArcaJscSlot g_jsc_slots[ARCA_JSC_MAX_CTX];

const char *arca_jsc_backend_info(void) {
    return "JavaScriptCore.framework";
}

static void jsc_store_buf(char **buf, size_t *cap, const char *s, size_t n) {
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

static void jsc_store_jsstr(char **buf, size_t *cap, JSStringRef js) {
    if (!js) {
        jsc_store_buf(buf, cap, "", 0);
        return;
    }
    size_t max_n = JSStringGetMaximumUTF8CStringSize(js);
    if (max_n + 1 > *cap) {
        size_t nc = max_n < 1024 ? 1024 : max_n * 2;
        char *p = (char *)realloc(*buf, nc);
        if (!p) return;
        *buf = p;
        *cap = nc;
    }
    size_t written = JSStringGetUTF8CString(js, *buf, *cap);
    if (written == 0) (*buf)[0] = '\0';
}

static JSValueRef jsc_cb_console(JSContextRef ctx, JSObjectRef fn, JSObjectRef self,
                                 size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)ctx; (void)fn; (void)self; (void)argc; (void)argv; (void)exc;
    return JSValueMakeUndefined(ctx);
}

static JSValueRef jsc_cb_read_file(JSContextRef ctx, JSObjectRef fn, JSObjectRef self,
                                   size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)self;
    if (argc < 1) return JSValueMakeNull(ctx);
    JSStringRef ps = JSValueToStringCopy(ctx, argv[0], exc);
    if (!ps) return JSValueMakeNull(ctx);
    char rel[PATH_MAX];
    JSStringGetUTF8CString(ps, rel, sizeof(rel));
    JSStringRelease(ps);

    const char *base = "";
    for (int i = 1; i < ARCA_JSC_MAX_CTX; i++) {
        if (g_jsc_slots[i].in_use && g_jsc_slots[i].ctx == JSContextGetGlobalContext(ctx)) {
            base = g_jsc_slots[i].base_dir;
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

    FILE *f = fopen(full, "rb");
    if (!f) return JSValueMakeNull(ctx);
    fseek(f, 0, SEEK_END);
    long sz = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (sz < 0 || sz > 64 * 1024 * 1024) {
        fclose(f);
        return JSValueMakeNull(ctx);
    }
    char *data = (char *)malloc((size_t)sz + 1);
    if (!data) {
        fclose(f);
        return JSValueMakeNull(ctx);
    }
    size_t rd = fread(data, 1, (size_t)sz, f);
    data[rd] = '\0';
    fclose(f);

    JSStringRef out = JSStringCreateWithUTF8CString(data);
    free(data);
    JSValueRef val = JSValueMakeString(ctx, out);
    JSStringRelease(out);
    return val;
}

static JSValueRef jsc_cb_gc(JSContextRef ctx, JSObjectRef fn, JSObjectRef self,
                            size_t argc, const JSValueRef argv[], JSValueRef *exc) {
    (void)fn; (void)self; (void)argc; (void)argv; (void)exc;
    JSGarbageCollect(ctx);
    return JSValueMakeUndefined(ctx);
}

int64_t arca_jsc_create(void) {
    for (int i = 1; i < ARCA_JSC_MAX_CTX; i++) {
        if (!g_jsc_slots[i].in_use) {
            memset(&g_jsc_slots[i], 0, sizeof(ArcaJscSlot));
            JSGlobalContextRef ctx = JSGlobalContextCreate(NULL);
            if (!ctx) return 0;
            g_jsc_slots[i].in_use = 1;
            g_jsc_slots[i].ctx = ctx;

            JSObjectRef global = JSContextGetGlobalObject(ctx);

            /* console.{log,warn,error,info,debug} */
            JSObjectRef cons = JSObjectMake(ctx, NULL, NULL);
            JSStringRef fn_name = JSStringCreateWithUTF8CString("log");
            JSObjectRef log_fn = JSObjectMakeFunctionWithCallback(ctx, fn_name, jsc_cb_console);
            JSStringRelease(fn_name);
            const char *cmethods[] = {"log", "warn", "error", "info", "debug"};
            for (int m = 0; m < 5; m++) {
                JSStringRef k = JSStringCreateWithUTF8CString(cmethods[m]);
                JSObjectSetProperty(ctx, cons, k, log_fn, kJSPropertyAttributeNone, NULL);
                JSStringRelease(k);
            }
            JSStringRef ck = JSStringCreateWithUTF8CString("console");
            JSObjectSetProperty(ctx, global, ck, cons, kJSPropertyAttributeNone, NULL);
            JSStringRelease(ck);

            /* __arca_read_file */
            JSStringRef rk = JSStringCreateWithUTF8CString("__arca_read_file");
            JSObjectRef rfn = JSObjectMakeFunctionWithCallback(ctx, rk, jsc_cb_read_file);
            JSObjectSetProperty(ctx, global, rk, rfn, kJSPropertyAttributeNone, NULL);
            JSStringRelease(rk);

            /* __arca_gc */
            JSStringRef gk = JSStringCreateWithUTF8CString("__arca_gc");
            JSObjectRef gfn = JSObjectMakeFunctionWithCallback(ctx, gk, jsc_cb_gc);
            JSObjectSetProperty(ctx, global, gk, gfn, kJSPropertyAttributeNone, NULL);
            JSStringRelease(gk);

            jsc_store_buf(&g_jsc_slots[i].res_buf, &g_jsc_slots[i].res_cap, "", 0);
            jsc_store_buf(&g_jsc_slots[i].err_buf, &g_jsc_slots[i].err_cap, "", 0);
            return (int64_t)i;
        }
    }
    return 0;
}

void arca_jsc_set_base_dir(int64_t h, const char *dir) {
    if (h <= 0 || h >= ARCA_JSC_MAX_CTX || !g_jsc_slots[h].in_use) return;
    snprintf(g_jsc_slots[h].base_dir, sizeof(g_jsc_slots[h].base_dir), "%s", dir ? dir : "");
}

static const char *jsc_eval_internal(int64_t h, const char *code, const char *filename, int *ok_out) {
    if (ok_out) *ok_out = 0;
    if (h <= 0 || h >= ARCA_JSC_MAX_CTX || !g_jsc_slots[h].in_use) return "";
    ArcaJscSlot *slot = &g_jsc_slots[h];
    jsc_store_buf(&slot->err_buf, &slot->err_cap, "", 0);

    JSStringRef script = JSStringCreateWithUTF8CString(code ? code : "");
    JSStringRef url = JSStringCreateWithUTF8CString(filename ? filename : "<eval>");
    JSValueRef exc = NULL;
    JSValueRef res = JSEvaluateScript(slot->ctx, script, NULL, url, 1, &exc);
    JSStringRelease(script);
    JSStringRelease(url);

    if (exc) {
        JSStringRef es = JSValueToStringCopy(slot->ctx, exc, NULL);
        jsc_store_jsstr(&slot->err_buf, &slot->err_cap, es);
        if (es) JSStringRelease(es);
        jsc_store_buf(&slot->res_buf, &slot->res_cap, "", 0);
        return "";
    }
    if (ok_out) *ok_out = 1;
    if (!res || JSValueIsUndefined(slot->ctx, res) || JSValueIsNull(slot->ctx, res)) {
        jsc_store_buf(&slot->res_buf, &slot->res_cap, "", 0);
        return slot->res_buf;
    }
    JSStringRef rs = JSValueToStringCopy(slot->ctx, res, NULL);
    jsc_store_jsstr(&slot->res_buf, &slot->res_cap, rs);
    if (rs) JSStringRelease(rs);
    return slot->res_buf;
}

const char *arca_jsc_eval(int64_t h, const char *code, const char *filename) {
    return jsc_eval_internal(h, code, filename, NULL);
}

int64_t arca_jsc_eval_ok(int64_t h, const char *code, const char *filename) {
    int ok = 0;
    jsc_eval_internal(h, code, filename, &ok);
    return (int64_t)ok;
}

const char *arca_jsc_last_error(int64_t h) {
    if (h <= 0 || h >= ARCA_JSC_MAX_CTX || !g_jsc_slots[h].in_use) return "";
    return g_jsc_slots[h].err_buf ? g_jsc_slots[h].err_buf : "";
}

const char *arca_jsc_call_seek(int64_t h, double time_sec) {
    if (h <= 0 || h >= ARCA_JSC_MAX_CTX || !g_jsc_slots[h].in_use) return "";
    ArcaJscSlot *slot = &g_jsc_slots[h];
    JSGlobalContextRef ctx = slot->ctx;

    if (!slot->seek_fn) {
        JSObjectRef global = JSContextGetGlobalObject(ctx);
        JSStringRef sk = JSStringCreateWithUTF8CString("__arca_seek");
        JSValueRef fv = JSObjectGetProperty(ctx, global, sk, NULL);
        JSStringRelease(sk);
        if (fv && JSValueIsObject(ctx, fv)) {
            JSObjectRef fo = JSValueToObject(ctx, fv, NULL);
            if (fo && JSObjectIsFunction(ctx, fo)) {
                JSValueProtect(ctx, fo);
                slot->seek_fn = fo;
            }
        }
    }
    if (!slot->seek_fn) return "";

    JSValueRef arg = JSValueMakeNumber(ctx, time_sec);
    JSValueRef exc = NULL;
    JSValueRef res = JSObjectCallAsFunction(ctx, slot->seek_fn, NULL, 1, &arg, &exc);
    if (exc) {
        JSStringRef es = JSValueToStringCopy(ctx, exc, NULL);
        jsc_store_jsstr(&slot->err_buf, &slot->err_cap, es);
        if (es) JSStringRelease(es);
        return "";
    }
    if (!res || JSValueIsUndefined(ctx, res) || JSValueIsNull(ctx, res)) {
        jsc_store_buf(&slot->res_buf, &slot->res_cap, "", 0);
        return slot->res_buf;
    }
    JSStringRef rs = JSValueToStringCopy(ctx, res, NULL);
    jsc_store_jsstr(&slot->res_buf, &slot->res_cap, rs);
    if (rs) JSStringRelease(rs);
    return slot->res_buf;
}

void arca_jsc_destroy(int64_t h) {
    if (h <= 0 || h >= ARCA_JSC_MAX_CTX || !g_jsc_slots[h].in_use) return;
    ArcaJscSlot *slot = &g_jsc_slots[h];
    if (slot->seek_fn) {
        JSValueUnprotect(slot->ctx, slot->seek_fn);
        slot->seek_fn = NULL;
    }
    if (slot->ctx) {
        JSGlobalContextRelease(slot->ctx);
        slot->ctx = NULL;
    }
    free(slot->res_buf);
    free(slot->err_buf);
    memset(slot, 0, sizeof(ArcaJscSlot));
}
