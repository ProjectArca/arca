/* Standalone dynamic runtime loader (`dlopen`) for optional Skia backend plugin (`libarca_skia.{dylib,so}`).
 * Zero hard link dependencies — compiles cleanly with `zig cc`, `clang`, and `gcc` on macOS/Linux/Windows.
 */
#include "arca_skia.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(__APPLE__) || defined(__linux__)
#include <dlfcn.h>
#include <unistd.h>
#ifdef __APPLE__
#include <mach-o/dyld.h>
#endif
#define ARCA_SKIA_POSIX_DL 1
#endif

static int g_sk_tried = 0;
static const ArcaSkiaApi *g_sk_api = NULL;
static char g_sk_info_buf[256];
static char g_sk_op_buf[65536];

#ifdef ARCA_SKIA_POSIX_DL
static void *try_open(const char *path) {
    if (!path || !path[0]) return NULL;
    return dlopen(path, RTLD_LAZY | RTLD_LOCAL);
}

static void self_dir(char *out, size_t cap) {
    if (!out || cap == 0) return;
    out[0] = '\0';
    char tmp[1024];
#ifdef __APPLE__
    uint32_t sz = (uint32_t)sizeof(tmp);
    if (_NSGetExecutablePath(tmp, &sz) == 0) {
        strncpy(out, tmp, cap - 1);
        out[cap - 1] = '\0';
    }
#else
    ssize_t n = readlink("/proc/self/exe", tmp, sizeof(tmp) - 1);
    if (n > 0) {
        tmp[n] = '\0';
        strncpy(out, tmp, cap - 1);
        out[cap - 1] = '\0';
    }
#endif
    char *sl = strrchr(out, '/');
    if (sl) *sl = '\0';
    else out[0] = '\0';
}
#endif

static int ensure_loaded(void) {
    if (g_sk_tried) return g_sk_api != NULL;
    g_sk_tried = 1;
#ifdef ARCA_SKIA_POSIX_DL
#ifdef __APPLE__
    const char *lib = "libarca_skia.dylib";
#else
    const char *lib = "libarca_skia.so";
#endif
    void *hdl = NULL;
    const char *env = getenv("ARCAMOTION_SKIA_LIB");
    if (!env || !env[0]) env = getenv("ARCA_SKIA_LIB");
    if (env && env[0]) hdl = try_open(env);
    if (!hdl) {
        char d[1024], cand[1280];
        self_dir(d, sizeof(d));
        if (d[0]) {
            snprintf(cand, sizeof(cand), "%s/%s", d, lib);
            hdl = try_open(cand);
            if (!hdl) {
                char *sl = strrchr(d, '/');
                if (sl) {
                    *sl = '\0';
                    snprintf(cand, sizeof(cand), "%s/lib/%s", d, lib);
                    hdl = try_open(cand);
                }
            }
        }
    }
    if (!hdl) {
        const char *home = getenv("HOME");
        if (home && home[0]) {
            char cand[1280];
            snprintf(cand, sizeof(cand), "%s/.local/lib/arcamotion/%s", home, lib);
            hdl = try_open(cand);
        }
    }
    if (!hdl) hdl = try_open(lib);
    if (!hdl) return 0;

    ArcaSkiaGetApiFn get_fn = (ArcaSkiaGetApiFn)dlsym(hdl, "arca_skia_get_api");
    if (!get_fn) { dlclose(hdl); return 0; }
    const ArcaSkiaApi *api = get_fn();
    if (!api || api->abi_version != ARCA_SKIA_ABI_VERSION || !api->create || !api->destroy) {
        dlclose(hdl);
        return 0;
    }
    g_sk_api = api;
    return 1;
#else
    return 0;
#endif
}

int64_t arca_pkg_skia_available(void) { return ensure_loaded() ? 1 : 0; }
int64_t arca_pkg_skia_caps(void) { return ensure_loaded() ? (int64_t)g_sk_api->caps : 0; }

const char *arca_pkg_skia_info(int64_t use_gpu) {
    if (!ensure_loaded()) {
#ifdef __APPLE__
        return "unavailable (set ARCA_SKIA_LIB or drop libarca_skia.dylib next to binary)";
#elif defined(__linux__)
        return "unavailable (set ARCA_SKIA_LIB or drop libarca_skia.so next to binary)";
#else
        return "unavailable (unsupported platform)";
#endif
    }
    if (g_sk_api->backend_info) {
        const char *s = g_sk_api->backend_info(use_gpu ? 1 : 0);
        if (s && s[0]) {
            snprintf(g_sk_info_buf, sizeof(g_sk_info_buf), "%s", s);
            return g_sk_info_buf;
        }
    }
    return "Skia ABI v1";
}

int64_t arca_pkg_skia_create(int64_t w, int64_t h, int64_t use_gpu) {
    if (!ensure_loaded()) return 0;
    return g_sk_api->create((int)w, (int)h, use_gpu ? 1 : 0);
}

void arca_pkg_skia_destroy(int64_t sh) {
    if (ensure_loaded() && g_sk_api->destroy) g_sk_api->destroy(sh);
}

void arca_pkg_skia_clear(int64_t sh, int64_t rgba) {
    if (ensure_loaded() && g_sk_api->clear) g_sk_api->clear(sh, rgba);
}

void arca_pkg_skia_save(int64_t sh) {
    if (ensure_loaded() && g_sk_api->save) g_sk_api->save(sh);
}

void arca_pkg_skia_restore(int64_t sh) {
    if (ensure_loaded() && g_sk_api->restore) g_sk_api->restore(sh);
}

void arca_pkg_skia_translate(int64_t sh, double tx, double ty) {
    if (ensure_loaded() && g_sk_api->translate) g_sk_api->translate(sh, tx, ty);
}

void arca_pkg_skia_scale(int64_t sh, double sx, double sy) {
    if (ensure_loaded() && g_sk_api->scale) g_sk_api->scale(sh, sx, sy);
}

void arca_pkg_skia_rotate(int64_t sh, double rad) {
    if (ensure_loaded() && g_sk_api->rotate) g_sk_api->rotate(sh, rad);
}

void arca_pkg_skia_set_alpha(int64_t sh, double alpha) {
    if (ensure_loaded() && g_sk_api->set_alpha) g_sk_api->set_alpha(sh, alpha);
}

void arca_pkg_skia_set_blend(int64_t sh, int64_t mode) {
    if (ensure_loaded() && g_sk_api->set_blend) g_sk_api->set_blend(sh, (int)mode);
}

void arca_pkg_skia_clip_path_svg(int64_t sh, const char *d, int64_t even_odd) {
    if (ensure_loaded() && g_sk_api->clip_path_svg) g_sk_api->clip_path_svg(sh, d, even_odd ? 1 : 0);
}

void arca_pkg_skia_fill_rect(int64_t sh, double x, double y, double w, double h, int64_t rgba) {
    if (ensure_loaded() && g_sk_api->fill_rect) g_sk_api->fill_rect(sh, x, y, w, h, rgba);
}

void arca_pkg_skia_fill_rrect(int64_t sh, double x, double y, double w, double h, double r, int64_t rgba) {
    if (ensure_loaded() && g_sk_api->fill_rrect) g_sk_api->fill_rrect(sh, x, y, w, h, r, rgba);
}

void arca_pkg_skia_fill_circle(int64_t sh, double cx, double cy, double r, int64_t rgba) {
    if (ensure_loaded() && g_sk_api->fill_circle) g_sk_api->fill_circle(sh, cx, cy, r, rgba);
}

void arca_pkg_skia_path_fill_svg(int64_t sh, const char *d, int64_t rgba, int64_t even_odd) {
    if (ensure_loaded() && g_sk_api->path_fill_svg) g_sk_api->path_fill_svg(sh, d, rgba, even_odd ? 1 : 0);
}

void arca_pkg_skia_path_stroke_svg(int64_t sh, const char *d, double sw, int64_t cap, int64_t join, const char *dash_csv, int64_t rgba) {
    if (ensure_loaded() && g_sk_api->path_stroke_svg) g_sk_api->path_stroke_svg(sh, d, sw, (int)cap, (int)join, dash_csv, rgba);
}

const char *arca_pkg_skia_path_op_svg(const char *d_a, const char *d_b, int64_t op) {
    g_sk_op_buf[0] = '\0';
    if (ensure_loaded() && g_sk_api->path_op_svg) {
        g_sk_api->path_op_svg(d_a, d_b, (int)op, g_sk_op_buf, (int)sizeof(g_sk_op_buf));
    }
    return g_sk_op_buf;
}

void arca_pkg_skia_fill_gradient_conic(int64_t sh, double x, double y, double w, double h, double r,
                                       double cx, double cy, double angle_deg, const char *stops) {
    if (ensure_loaded() && g_sk_api->fill_gradient_conic) {
        g_sk_api->fill_gradient_conic(sh, x, y, w, h, r, cx, cy, angle_deg, stops);
    }
}

void arca_pkg_skia_blur_layer_begin(int64_t sh, double x, double y, double w, double h, double sigma) {
    if (ensure_loaded() && g_sk_api->blur_layer_begin) g_sk_api->blur_layer_begin(sh, x, y, w, h, sigma);
}

void arca_pkg_skia_blur_layer_end(int64_t sh) {
    if (ensure_loaded() && g_sk_api->blur_layer_end) g_sk_api->blur_layer_end(sh);
}

int64_t arca_pkg_skia_draw_sksl(int64_t sh, const char *sksl, double x, double y, double w, double h, const char *uniforms_csv) {
    if (ensure_loaded() && g_sk_api->draw_sksl) return g_sk_api->draw_sksl(sh, sksl, x, y, w, h, uniforms_csv) ? 1 : 0;
    return 0;
}

int64_t arca_pkg_skia_read_pixels_rgba(int64_t sh, int64_t dst_ptr, int64_t w, int64_t h) {
    if (ensure_loaded() && g_sk_api->read_pixels_rgba && dst_ptr != 0) {
        return g_sk_api->read_pixels_rgba(sh, (uint8_t *)(uintptr_t)dst_ptr, (int)w, (int)h) ? 1 : 0;
    }
    return 0;
}

int64_t arca_pkg_skia_write_pixels_rgba(int64_t sh, int64_t src_ptr, int64_t w, int64_t h) {
    if (ensure_loaded() && g_sk_api->write_pixels_rgba && src_ptr != 0) {
        return g_sk_api->write_pixels_rgba(sh, (const uint8_t *)(uintptr_t)src_ptr, (int)w, (int)h) ? 1 : 0;
    }
    return 0;
}
