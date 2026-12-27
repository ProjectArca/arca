/* Arca first-party ARM64 NEON SIMD headless RGBA8 rasterizer, compositor,
 * SVG/Canvas 2D vector path engine, CSS filters, tile hasher, and BT.709 YUV420p converter.
 */
#include "arca_raster.h"
#include <ctype.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(__ARM_NEON) || defined(__aarch64__)
#include <arm_neon.h>
#define ARCA_HAS_NEON 1
#else
#define ARCA_HAS_NEON 0
#endif

static ArcaPixelBuf g_bufs[ARCA_RASTER_MAX_BUFS];

/* Reusable vector path builder */
typedef struct { double x, y; } PathPt;
typedef struct { int start, count, closed; } SubPath;

static PathPt *g_pts = NULL;
static int g_pts_len = 0, g_pts_cap = 0;
static SubPath *g_subs = NULL;
static int g_subs_len = 0, g_subs_cap = 0;

/* External text hook from arca_font_headless.m */
extern void arca_font_draw(int64_t buf_h, const char *text, double x, double y,
                           const char *family, double size, int64_t weight,
                           int64_t rgba, double letter_spacing, double max_w, int64_t align);
void arca_raster_fill_circle(int64_t h, double cx, double cy, double r, int64_t rgba);

static inline int clamp_i(int v, int lo, int hi) { return v < lo ? lo : (v > hi ? hi : v); }
static inline double clamp_d(double v, double lo, double hi) { return v < lo ? lo : (v > hi ? hi : v); }
static inline uint8_t clamp_u8(int v) { return (uint8_t)(v < 0 ? 0 : (v > 255 ? 255 : v)); }

static void state_identity(ArcaRasterState *st, int w, int h) {
    st->a = 1.0; st->b = 0.0; st->c = 0.0; st->d = 1.0; st->tx = 0.0; st->ty = 0.0;
    st->alpha = 1.0;
    st->clip_x0 = 0; st->clip_y0 = 0; st->clip_x1 = w; st->clip_y1 = h;
    st->blend_mode = ARCA_BLEND_NORMAL;
}

static inline int is_axis_aligned(const ArcaRasterState *st) {
    return fabs(st->b) < 1e-6 && fabs(st->c) < 1e-6;
}

static inline void xform_pt(const ArcaRasterState *st, double x, double y, double *ox, double *oy) {
    *ox = st->a * x + st->c * y + st->tx;
    *oy = st->b * x + st->d * y + st->ty;
}

ArcaPixelBuf *arca_raster_get_buf(int64_t h) {
    if (h <= 0 || h >= ARCA_RASTER_MAX_BUFS || !g_bufs[h].in_use) return NULL;
    return &g_bufs[h];
}

int64_t arca_raster_alloc_buf(int w, int h) {
    if (w <= 0 || h <= 0 || w > 16384 || h > 16384) return 0;
    for (int i = 1; i < ARCA_RASTER_MAX_BUFS; i++) {
        if (!g_bufs[i].in_use) {
            size_t bytes = (size_t)w * (size_t)h * 4;
            uint8_t *px = NULL;
            if (posix_memalign((void **)&px, 64, bytes) != 0 || !px) return 0;
            memset(px, 0, bytes);
            memset(&g_bufs[i], 0, sizeof(ArcaPixelBuf));
            g_bufs[i].in_use = 1;
            g_bufs[i].width = w;
            g_bufs[i].height = h;
            g_bufs[i].pixels = px;
            state_identity(&g_bufs[i].state, w, h);
            return (int64_t)i;
        }
    }
    return 0;
}

int64_t arca_raster_create(int64_t w, int64_t h) {
    return arca_raster_alloc_buf((int)w, (int)h);
}

void arca_raster_destroy(int64_t h) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b) return;
    free(b->pixels);
    memset(b, 0, sizeof(ArcaPixelBuf));
}

int64_t arca_raster_width(int64_t h) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    return b ? (int64_t)b->width : 0;
}

int64_t arca_raster_height(int64_t h) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    return b ? (int64_t)b->height : 0;
}

/* Color unpacking: 0xRRGGBBAA */
static inline void unpack_rgba(int64_t rgba, uint8_t *r, uint8_t *g, uint8_t *b, uint8_t *a) {
    *r = (uint8_t)((rgba >> 24) & 0xFF);
    *g = (uint8_t)((rgba >> 16) & 0xFF);
    *b = (uint8_t)((rgba >> 8) & 0xFF);
    *a = (uint8_t)(rgba & 0xFF);
}

static inline void blend_pixel_mode(uint8_t *dst, uint8_t sr, uint8_t sg, uint8_t sb, uint8_t sa, int mode) {
    if (sa == 0) return;
    if (mode == ARCA_BLEND_NORMAL && sa == 255) {
        dst[0] = sr; dst[1] = sg; dst[2] = sb; dst[3] = 255;
        return;
    }
    uint32_t r = sr, g = sg, b = sb;
    if (mode != ARCA_BLEND_NORMAL) {
        uint32_t dr = dst[0], dg = dst[1], db = dst[2];
        switch (mode) {
        case ARCA_BLEND_MULTIPLY:
            r = (dr * sr) / 255; g = (dg * sg) / 255; b = (db * sb) / 255; break;
        case ARCA_BLEND_SCREEN:
            r = 255 - ((255 - dr) * (255 - sr)) / 255;
            g = 255 - ((255 - dg) * (255 - sg)) / 255;
            b = 255 - ((255 - db) * (255 - sb)) / 255; break;
        case ARCA_BLEND_OVERLAY:
            r = dr < 128 ? (2 * dr * sr) / 255 : 255 - (2 * (255 - dr) * (255 - sr)) / 255;
            g = dg < 128 ? (2 * dg * sg) / 255 : 255 - (2 * (255 - dg) * (255 - sg)) / 255;
            b = db < 128 ? (2 * db * sb) / 255 : 255 - (2 * (255 - db) * (255 - sb)) / 255; break;
        case ARCA_BLEND_DARKEN:
            r = dr < sr ? dr : sr; g = dg < sg ? dg : sg; b = db < sb ? db : sb; break;
        case ARCA_BLEND_LIGHTEN:
            r = dr > sr ? dr : sr; g = dg > sg ? dg : sg; b = db > sb ? db : sb; break;
        case ARCA_BLEND_ADD:
            r = dr + sr; if (r > 255) r = 255;
            g = dg + sg; if (g > 255) g = 255;
            b = db + sb; if (b > 255) b = 255; break;
        case ARCA_BLEND_DIFFERENCE:
            r = dr > sr ? dr - sr : sr - dr;
            g = dg > sg ? dg - sg : sg - dg;
            b = db > sb ? db - sb : sb - db; break;
        default: break;
        }
    }
    uint32_t inv = 255 - sa;
    dst[0] = (uint8_t)((r * sa + dst[0] * inv + 127) / 255);
    dst[1] = (uint8_t)((g * sa + dst[1] * inv + 127) / 255);
    dst[2] = (uint8_t)((b * sa + dst[2] * inv + 127) / 255);
    uint32_t oa = sa + (dst[3] * inv + 127) / 255;
    dst[3] = (uint8_t)(oa > 255 ? 255 : oa);
}

static inline void fill_span_rgba(uint8_t *row, int x0, int x1, uint8_t sr, uint8_t sg, uint8_t sb, uint8_t sa, int mode) {
    if (x0 >= x1 || sa == 0) return;
    int count = x1 - x0;
    uint8_t *p = row + (size_t)x0 * 4;
    if (mode == ARCA_BLEND_NORMAL && sa == 255) {
        uint32_t px = (uint32_t)sr | ((uint32_t)sg << 8) | ((uint32_t)sb << 16) | 0xFF000000u;
#if ARCA_HAS_NEON
        uint32x4_t v = vdupq_n_u32(px);
        int i = 0;
        for (; i + 4 <= count; i += 4) {
            vst1q_u32((uint32_t *)(p + (size_t)i * 4), v);
        }
        for (; i < count; i++) {
            ((uint32_t *)p)[i] = px;
        }
#else
        uint32_t *u = (uint32_t *)p;
        for (int i = 0; i < count; i++) u[i] = px;
#endif
        return;
    }
    if (mode == ARCA_BLEND_NORMAL) {
        uint32_t inv = 255 - sa;
#if ARCA_HAS_NEON
        uint16x8_t vsr = vdupq_n_u16((uint16_t)(sr * sa + 128));
        uint16x8_t vsg = vdupq_n_u16((uint16_t)(sg * sa + 128));
        uint16x8_t vsb = vdupq_n_u16((uint16_t)(sb * sa + 128));
        uint8x8_t vinv = vdup_n_u8((uint8_t)inv);
        int i = 0;
        for (; i + 8 <= count; i += 8) {
            uint8x8x4_t d = vld4_u8(p + (size_t)i * 4);
            uint16x8_t r16 = vmlal_u8(vsr, d.val[0], vinv);
            uint16x8_t g16 = vmlal_u8(vsg, d.val[1], vinv);
            uint16x8_t b16 = vmlal_u8(vsb, d.val[2], vinv);
            uint16x8_t a16 = vmlal_u8(vdupq_n_u16((uint16_t)(sa * 255 + 128)), d.val[3], vinv);
            d.val[0] = vshrn_n_u16(vaddq_u16(r16, vshrq_n_u16(r16, 8)), 8);
            d.val[1] = vshrn_n_u16(vaddq_u16(g16, vshrq_n_u16(g16, 8)), 8);
            d.val[2] = vshrn_n_u16(vaddq_u16(b16, vshrq_n_u16(b16, 8)), 8);
            d.val[3] = vqmovn_u16(vshrq_n_u16(vaddq_u16(a16, vshrq_n_u16(a16, 8)), 8));
            vst4_u8(p + (size_t)i * 4, d);
        }
        for (; i < count; i++) {
            blend_pixel_mode(p + (size_t)i * 4, sr, sg, sb, sa, ARCA_BLEND_NORMAL);
        }
        return;
#else
        for (int i = 0; i < count; i++) {
            blend_pixel_mode(p + (size_t)i * 4, sr, sg, sb, sa, ARCA_BLEND_NORMAL);
        }
        return;
#endif
    }
    for (int i = 0; i < count; i++) {
        blend_pixel_mode(p + (size_t)i * 4, sr, sg, sb, sa, mode);
    }
}

void arca_raster_clear(int64_t h, int64_t rgba) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b) return;
    uint8_t r, g, bl, a;
    unpack_rgba(rgba, &r, &g, &bl, &a);
    uint32_t px = (uint32_t)r | ((uint32_t)g << 8) | ((uint32_t)bl << 16) | ((uint32_t)a << 24);
    size_t total = (size_t)b->width * (size_t)b->height;
    uint32_t *u = (uint32_t *)b->pixels;
#if ARCA_HAS_NEON
    uint32x4_t v = vdupq_n_u32(px);
    size_t i = 0;
    for (; i + 4 <= total; i += 4) vst1q_u32(u + i, v);
    for (; i < total; i++) u[i] = px;
#else
    for (size_t i = 0; i < total; i++) u[i] = px;
#endif
}

/* State stack */
void arca_raster_save(int64_t h) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || b->stack_top >= ARCA_RASTER_MAX_STACK) return;
    b->stack[b->stack_top++] = b->state;
}

void arca_raster_restore(int64_t h) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || b->stack_top <= 0) return;
    b->state = b->stack[--b->stack_top];
}

void arca_raster_reset_state(int64_t h) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b) return;
    b->stack_top = 0;
    state_identity(&b->state, b->width, b->height);
}

void arca_raster_translate(int64_t h, double tx, double ty) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b) return;
    ArcaRasterState *s = &b->state;
    s->tx += s->a * tx + s->c * ty;
    s->ty += s->b * tx + s->d * ty;
}

void arca_raster_scale(int64_t h, double sx, double sy) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b) return;
    ArcaRasterState *s = &b->state;
    s->a *= sx; s->b *= sx;
    s->c *= sy; s->d *= sy;
}

void arca_raster_rotate(int64_t h, double rad) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b) return;
    double cs = cos(rad), sn = sin(rad);
    ArcaRasterState *s = &b->state;
    double na = s->a * cs + s->c * sn;
    double nb = s->b * cs + s->d * sn;
    double nc = -s->a * sn + s->c * cs;
    double nd = -s->b * sn + s->d * cs;
    s->a = na; s->b = nb; s->c = nc; s->d = nd;
}

void arca_raster_concat(int64_t h, double a, double bb, double c, double d, double tx, double ty) {
    ArcaPixelBuf *buf = arca_raster_get_buf(h);
    if (!buf) return;
    ArcaRasterState *s = &buf->state;
    double na = s->a * a + s->c * bb;
    double nb = s->b * a + s->d * bb;
    double nc = s->a * c + s->c * d;
    double nd = s->b * c + s->d * d;
    double ntx = s->a * tx + s->c * ty + s->tx;
    double nty = s->b * tx + s->d * ty + s->ty;
    s->a = na; s->b = nb; s->c = nc; s->d = nd; s->tx = ntx; s->ty = nty;
}

void arca_raster_set_alpha(int64_t h, double alpha) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b) return;
    b->state.alpha = clamp_d(alpha, 0.0, 1.0);
}

void arca_raster_mul_alpha(int64_t h, double alpha) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b) return;
    b->state.alpha = clamp_d(b->state.alpha * alpha, 0.0, 1.0);
}

void arca_raster_set_blend(int64_t h, int64_t mode) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b) return;
    b->state.blend_mode = (int)mode;
}

void arca_raster_clip_rect(int64_t h, double x, double y, double w, double hh) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b) return;
    double x0, y0, x1, y1;
    xform_pt(&b->state, x, y, &x0, &y0);
    xform_pt(&b->state, x + w, y + hh, &x1, &y1);
    if (x0 > x1) { double t = x0; x0 = x1; x1 = t; }
    if (y0 > y1) { double t = y0; y0 = y1; y1 = t; }
    int ix0 = clamp_i((int)floor(x0), 0, b->width);
    int iy0 = clamp_i((int)floor(y0), 0, b->height);
    int ix1 = clamp_i((int)ceil(x1), 0, b->width);
    int iy1 = clamp_i((int)ceil(y1), 0, b->height);
    if (ix0 > b->state.clip_x0) b->state.clip_x0 = ix0;
    if (iy0 > b->state.clip_y0) b->state.clip_y0 = iy0;
    if (ix1 < b->state.clip_x1) b->state.clip_x1 = ix1;
    if (iy1 < b->state.clip_y1) b->state.clip_y1 = iy1;
}

/* Vector Path Builder */
static void path_push_pt(double x, double y) {
    if (g_pts_len + 1 > g_pts_cap) {
        g_pts_cap = g_pts_cap ? g_pts_cap * 2 : 256;
        g_pts = (PathPt *)realloc(g_pts, (size_t)g_pts_cap * sizeof(PathPt));
    }
    g_pts[g_pts_len].x = x;
    g_pts[g_pts_len].y = y;
    g_pts_len++;
    if (g_subs_len > 0) g_subs[g_subs_len - 1].count++;
}

void arca_raster_path_begin(int64_t h) {
    (void)h;
    g_pts_len = 0;
    g_subs_len = 0;
}

void arca_raster_path_move(int64_t h, double x, double y) {
    (void)h;
    if (g_subs_len + 1 > g_subs_cap) {
        g_subs_cap = g_subs_cap ? g_subs_cap * 2 : 32;
        g_subs = (SubPath *)realloc(g_subs, (size_t)g_subs_cap * sizeof(SubPath));
    }
    g_subs[g_subs_len].start = g_pts_len;
    g_subs[g_subs_len].count = 0;
    g_subs[g_subs_len].closed = 0;
    g_subs_len++;
    path_push_pt(x, y);
}

void arca_raster_path_line(int64_t h, double x, double y) {
    if (g_subs_len == 0) { arca_raster_path_move(h, x, y); return; }
    path_push_pt(x, y);
}

void arca_raster_path_quad(int64_t h, double cx, double cy, double x, double y) {
    if (g_pts_len == 0) { arca_raster_path_move(h, x, y); return; }
    double x0 = g_pts[g_pts_len - 1].x, y0 = g_pts[g_pts_len - 1].y;
    int steps = 16;
    for (int i = 1; i <= steps; i++) {
        double t = (double)i / (double)steps, mt = 1.0 - t;
        double px = mt * mt * x0 + 2.0 * mt * t * cx + t * t * x;
        double py = mt * mt * y0 + 2.0 * mt * t * cy + t * t * y;
        path_push_pt(px, py);
    }
}

void arca_raster_path_cubic(int64_t h, double c1x, double c1y, double c2x, double c2y, double x, double y) {
    if (g_pts_len == 0) { arca_raster_path_move(h, x, y); return; }
    double x0 = g_pts[g_pts_len - 1].x, y0 = g_pts[g_pts_len - 1].y;
    int steps = 20;
    for (int i = 1; i <= steps; i++) {
        double t = (double)i / (double)steps, mt = 1.0 - t;
        double px = mt*mt*mt*x0 + 3.0*mt*mt*t*c1x + 3.0*mt*t*t*c2x + t*t*t*x;
        double py = mt*mt*mt*y0 + 3.0*mt*mt*t*c1y + 3.0*mt*t*t*c2y + t*t*t*y;
        path_push_pt(px, py);
    }
}

void arca_raster_path_arc(int64_t h, double cx, double cy, double r, double a0, double a1, int64_t ccw) {
    double diff = a1 - a0;
    if (ccw) {
        while (diff > 0) diff -= 2.0 * M_PI;
        if (fabs(diff) < 1e-9 && fabs(a1 - a0) > 1e-9) diff = -2.0 * M_PI;
    } else {
        while (diff < 0) diff += 2.0 * M_PI;
        if (fabs(diff) < 1e-9 && fabs(a1 - a0) > 1e-9) diff = 2.0 * M_PI;
    }
    int steps = clamp_i((int)ceil(fabs(diff) * fmax(r, 8.0) / 3.0), 8, 96);
    for (int i = 0; i <= steps; i++) {
        double a = a0 + diff * ((double)i / (double)steps);
        double px = cx + cos(a) * r;
        double py = cy + sin(a) * r;
        if (i == 0 && g_subs_len == 0) arca_raster_path_move(h, px, py);
        else path_push_pt(px, py);
    }
}

void arca_raster_path_close(int64_t h) {
    (void)h;
    if (g_subs_len > 0) g_subs[g_subs_len - 1].closed = 1;
}

/* Full SVG path d="" parser */
static double svg_next_num(const char **p) {
    while (**p && (isspace((unsigned char)**p) || **p == ',')) (*p)++;
    char *end = NULL;
    double v = strtod(*p, &end);
    if (end == *p) return 0.0;
    *p = end;
    return v;
}

static int svg_has_num(const char *p) {
    while (*p && (isspace((unsigned char)*p) || *p == ',')) p++;
    return (*p == '-' || *p == '+' || *p == '.' || isdigit((unsigned char)*p));
}

void arca_raster_path_svg_d(int64_t h, const char *d) {
    if (!d) return;
    const char *p = d;
    char cmd = 0;
    double cx = 0, cy = 0, sx = 0, sy = 0, lcx = 0, lcy = 0;
    char prev_cmd = 0;
    while (*p) {
        while (*p && (isspace((unsigned char)*p) || *p == ',')) p++;
        if (!*p) break;
        if (isalpha((unsigned char)*p)) { cmd = *p++; }
        if (!cmd) break;
        int rel = islower((unsigned char)cmd);
        char up = (char)toupper((unsigned char)cmd);
        if (up == 'Z') {
            arca_raster_path_close(h);
            cx = sx; cy = sy;
            prev_cmd = up; cmd = 0;
            continue;
        }
        int first = 1;
        while (first || svg_has_num(p)) {
            first = 0;
            if (up == 'M') {
                double x = svg_next_num(&p), y = svg_next_num(&p);
                if (rel) { x += cx; y += cy; }
                arca_raster_path_move(h, x, y);
                cx = sx = x; cy = sy = y;
                cmd = rel ? 'l' : 'L';
                up = 'L';
            } else if (up == 'L') {
                double x = svg_next_num(&p), y = svg_next_num(&p);
                if (rel) { x += cx; y += cy; }
                arca_raster_path_line(h, x, y);
                cx = x; cy = y;
            } else if (up == 'H') {
                double x = svg_next_num(&p);
                if (rel) x += cx;
                arca_raster_path_line(h, x, cy);
                cx = x;
            } else if (up == 'V') {
                double y = svg_next_num(&p);
                if (rel) y += cy;
                arca_raster_path_line(h, cx, y);
                cy = y;
            } else if (up == 'C') {
                double x1 = svg_next_num(&p), y1 = svg_next_num(&p);
                double x2 = svg_next_num(&p), y2 = svg_next_num(&p);
                double x = svg_next_num(&p), y = svg_next_num(&p);
                if (rel) { x1 += cx; y1 += cy; x2 += cx; y2 += cy; x += cx; y += cy; }
                arca_raster_path_cubic(h, x1, y1, x2, y2, x, y);
                lcx = x2; lcy = y2; cx = x; cy = y;
            } else if (up == 'S') {
                double x1 = (prev_cmd == 'C' || prev_cmd == 'S') ? (2 * cx - lcx) : cx;
                double y1 = (prev_cmd == 'C' || prev_cmd == 'S') ? (2 * cy - lcy) : cy;
                double x2 = svg_next_num(&p), y2 = svg_next_num(&p);
                double x = svg_next_num(&p), y = svg_next_num(&p);
                if (rel) { x2 += cx; y2 += cy; x += cx; y += cy; }
                arca_raster_path_cubic(h, x1, y1, x2, y2, x, y);
                lcx = x2; lcy = y2; cx = x; cy = y;
            } else if (up == 'Q') {
                double x1 = svg_next_num(&p), y1 = svg_next_num(&p);
                double x = svg_next_num(&p), y = svg_next_num(&p);
                if (rel) { x1 += cx; y1 += cy; x += cx; y += cy; }
                arca_raster_path_quad(h, x1, y1, x, y);
                lcx = x1; lcy = y1; cx = x; cy = y;
            } else if (up == 'T') {
                double x1 = (prev_cmd == 'Q' || prev_cmd == 'T') ? (2 * cx - lcx) : cx;
                double y1 = (prev_cmd == 'Q' || prev_cmd == 'T') ? (2 * cy - lcy) : cy;
                double x = svg_next_num(&p), y = svg_next_num(&p);
                if (rel) { x += cx; y += cy; }
                arca_raster_path_quad(h, x1, y1, x, y);
                lcx = x1; lcy = y1; cx = x; cy = y;
            } else if (up == 'A') {
                double rx = fabs(svg_next_num(&p)), ry = fabs(svg_next_num(&p));
                double rot = svg_next_num(&p) * M_PI / 180.0;
                double laf = svg_next_num(&p), sf = svg_next_num(&p);
                double x = svg_next_num(&p), y = svg_next_num(&p);
                if (rel) { x += cx; y += cy; }
                if (rx < 1e-6 || ry < 1e-6) {
                    arca_raster_path_line(h, x, y);
                } else {
                    double dx2 = (cx - x) * 0.5, dy2 = (cy - y) * 0.5;
                    double cr = cos(rot), sr = sin(rot);
                    double x1p = cr * dx2 + sr * dy2, y1p = -sr * dx2 + cr * dy2;
                    double lam = (x1p*x1p)/(rx*rx) + (y1p*y1p)/(ry*ry);
                    if (lam > 1.0) { double s = sqrt(lam); rx *= s; ry *= s; }
                    double num = rx*rx*ry*ry - rx*rx*y1p*y1p - ry*ry*x1p*x1p;
                    double den = rx*rx*y1p*y1p + ry*ry*x1p*x1p;
                    double coef = (den > 1e-9 && num > 0) ? sqrt(num / den) : 0.0;
                    if ((laf != 0) == (sf != 0)) coef = -coef;
                    double cxp = coef * (rx * y1p / ry), cyp = -coef * (ry * x1p / rx);
                    double ccx = cr * cxp - sr * cyp + (cx + x) * 0.5;
                    double ccy = sr * cxp + cr * cyp + (cy + y) * 0.5;
                    double a0 = atan2((y1p - cyp) / ry, (x1p - cxp) / rx);
                    double a1 = atan2((-y1p - cyp) / ry, (-x1p - cxp) / rx);
                    double da = a1 - a0;
                    if (sf == 0 && da > 0) da -= 2.0 * M_PI;
                    if (sf != 0 && da < 0) da += 2.0 * M_PI;
                    int segs = 20;
                    for (int k = 1; k <= segs; k++) {
                        double ang = a0 + da * ((double)k / (double)segs);
                        double ex = cos(ang) * rx, ey = sin(ang) * ry;
                        path_push_pt(ccx + cr * ex - sr * ey, ccy + sr * ex + cr * ey);
                    }
                }
                cx = x; cy = y;
            } else {
                break;
            }
            prev_cmd = up;
            if (!svg_has_num(p)) break;
        }
    }
}

/* Scanline 4x supersampled analytical AA polygon rasterizer */
typedef struct { double x; int dir; } EdgeHit;

static int cmp_hit(const void *a, const void *b) {
    double da = ((const EdgeHit *)a)->x, db = ((const EdgeHit *)b)->x;
    return da < db ? -1 : (da > db ? 1 : 0);
}

void arca_raster_path_fill(int64_t h, int64_t rgba, int64_t even_odd) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || g_pts_len < 3) return;
    uint8_t sr, sg, sb, sa0;
    unpack_rgba(rgba, &sr, &sg, &sb, &sa0);
    uint8_t sa = (uint8_t)clamp_i((int)round((double)sa0 * b->state.alpha), 0, 255);
    if (sa == 0) return;

    PathPt *xpts = (PathPt *)malloc((size_t)g_pts_len * sizeof(PathPt));
    if (!xpts) return;
    double min_y = 1e9, max_y = -1e9, min_x = 1e9, max_x = -1e9;
    for (int i = 0; i < g_pts_len; i++) {
        xform_pt(&b->state, g_pts[i].x, g_pts[i].y, &xpts[i].x, &xpts[i].y);
        if (xpts[i].x < min_x) min_x = xpts[i].x;
        if (xpts[i].x > max_x) max_x = xpts[i].x;
        if (xpts[i].y < min_y) min_y = xpts[i].y;
        if (xpts[i].y > max_y) max_y = xpts[i].y;
    }
    int iy0 = clamp_i((int)floor(min_y), b->state.clip_y0, b->state.clip_y1);
    int iy1 = clamp_i((int)ceil(max_y), b->state.clip_y0, b->state.clip_y1);
    int ix0 = clamp_i((int)floor(min_x), b->state.clip_x0, b->state.clip_x1);
    int ix1 = clamp_i((int)ceil(max_x), b->state.clip_x0, b->state.clip_x1);
    if (iy0 >= iy1 || ix0 >= ix1) { free(xpts); return; }

    int span_w = ix1 - ix0;
    uint8_t *cov = (uint8_t *)malloc((size_t)span_w);
    EdgeHit hits[512];
    if (!cov) { free(xpts); return; }

    for (int y = iy0; y < iy1; y++) {
        memset(cov, 0, (size_t)span_w);
        for (int ss = 0; ss < 4; ss++) {
            double sy = (double)y + (ss + 0.5) * 0.25;
            int nh = 0;
            for (int si = 0; si < g_subs_len; si++) {
                int st = g_subs[si].start, cnt = g_subs[si].count;
                if (cnt < 2) continue;
                for (int k = 0; k < cnt; k++) {
                    int n = (k + 1) % cnt;
                    double y0 = xpts[st + k].y, y1 = xpts[st + n].y;
                    double x0 = xpts[st + k].x, x1 = xpts[st + n].x;
                    if ((y0 <= sy && y1 > sy) || (y1 <= sy && y0 > sy)) {
                        double t = (sy - y0) / (y1 - y0);
                        if (nh < 512) {
                            hits[nh].x = x0 + t * (x1 - x0);
                            hits[nh].dir = y1 > y0 ? 1 : -1;
                            nh++;
                        }
                    }
                }
            }
            if (nh < 2) continue;
            qsort(hits, (size_t)nh, sizeof(EdgeHit), cmp_hit);
            int wind = 0;
            for (int i = 0; i + 1 < nh; i++) {
                wind += hits[i].dir;
                int inside = even_odd ? (wind & 1) : (wind != 0);
                if (inside) {
                    int px0 = clamp_i((int)floor(hits[i].x + 0.5), ix0, ix1);
                    int px1 = clamp_i((int)floor(hits[i + 1].x + 0.5), ix0, ix1);
                    for (int x = px0; x < px1; x++) cov[x - ix0] += 63;
                }
            }
        }
        uint8_t *row = b->pixels + (size_t)y * (size_t)b->width * 4;
        for (int x = ix0; x < ix1; x++) {
            uint8_t c = cov[x - ix0];
            if (c == 0) continue;
            uint8_t ea = (c >= 252) ? sa : (uint8_t)((sa * (uint32_t)c + 127) / 255);
            blend_pixel_mode(row + (size_t)x * 4, sr, sg, sb, ea, b->state.blend_mode);
        }
    }
    free(cov);
    free(xpts);
}

/* Fast anti-aliased capsule/line segment (zero hypot, inv_len2, squared-distance early reject) */
void arca_raster_draw_line(int64_t h, double x0, double y0, double x1, double y1, double sw, int64_t rgba) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || sw <= 0.0) return;
    uint8_t sr, sg, sb, sa0;
    unpack_rgba(rgba, &sr, &sg, &sb, &sa0);
    uint8_t sa = (uint8_t)clamp_i((int)round((double)sa0 * b->state.alpha), 0, 255);
    if (sa == 0) return;

    double px0, py0, px1, py1;
    xform_pt(&b->state, x0, y0, &px0, &py0);
    xform_pt(&b->state, x1, y1, &px1, &py1);
    double det = fabs(b->state.a * b->state.d - b->state.b * b->state.c);
    double scale = (fabs(det - 1.0) < 1e-6) ? 1.0 : sqrt(det);
    double r = fmax(0.5, sw * scale * 0.5);
    double r_outer = r + 0.5;
    double r_outer2 = r_outer * r_outer;
    int clip_x0 = b->state.clip_x0, clip_y0 = b->state.clip_y0;
    int clip_x1 = b->state.clip_x1, clip_y1 = b->state.clip_y1;

    int ix0 = clamp_i((int)floor(fmin(px0, px1) - r_outer - 1.0), clip_x0, clip_x1);
    int iy0 = clamp_i((int)floor(fmin(py0, py1) - r_outer - 1.0), clip_y0, clip_y1);
    int ix1 = clamp_i((int)ceil(fmax(px0, px1) + r_outer + 1.0), clip_x0, clip_x1);
    int iy1 = clamp_i((int)ceil(fmax(py0, py1) + r_outer + 1.0), clip_y0, clip_y1);
    if (ix0 >= ix1 || iy0 >= iy1) return;

    double dx = px1 - px0, dy = py1 - py0;
    double len2 = dx * dx + dy * dy;
    if (len2 < 1e-10) {
        return;
    }
    double inv_len2 = 1.0 / len2;
    double abs_dy = fabs(dy);
    double len = sqrt(len2);
    double inv_dy = (abs_dy > 1.0) ? (1.0 / dy) : 0.0;
    double xpad = (abs_dy > 1.0) ? ((r + 1.5) * (len / abs_dy) + 1.5) : 0.0;
    int mode = b->state.blend_mode;
    int stride = b->width * 4;
    double dx_il = dx * inv_len2;
    double dy_il = dy * inv_len2;

    for (int y = iy0; y < iy1; y++) {
        uint8_t *row = b->pixels + (size_t)y * (size_t)stride;
        double cy = y + 0.5;
        int rx0 = ix0, rx1 = ix1;
        if (abs_dy > 1.0) {
            double tmid = (cy - py0) * inv_dy;
            if (tmid < 0.0) tmid = 0.0; else if (tmid > 1.0) tmid = 1.0;
            double xmid = px0 + tmid * dx;
            rx0 = clamp_i((int)floor(xmid - xpad), ix0, ix1);
            rx1 = clamp_i((int)ceil(xmid + xpad), ix0, ix1);
        }
        double dpy = cy - py0;
        double base_t = dpy * dy_il;
        for (int x = rx0; x < rx1; x++) {
            double cx = x + 0.5;
            double dpx = cx - px0;
            double t = dpx * dx_il + base_t;
            if (t < 0.0) t = 0.0; else if (t > 1.0) t = 1.0;
            double ddx = dpx - t * dx;
            double ddy = dpy - t * dy;
            double dist2 = ddx * ddx + ddy * ddy;
            if (dist2 >= r_outer2) continue;
            double dist = sqrt(dist2) - r;
            double cov = 0.5 - dist;
            if (cov <= 0.0) continue;
            if (cov > 1.0) cov = 1.0;
            uint8_t ea = (cov >= 0.999) ? sa : (uint8_t)((double)sa * cov + 0.5);
            if (ea > 0) blend_pixel_mode(row + (size_t)x * 4, sr, sg, sb, ea, mode);
        }
    }
}

void arca_raster_path_stroke(int64_t h, double sw, int64_t rgba) {
    for (int si = 0; si < g_subs_len; si++) {
        int st = g_subs[si].start, cnt = g_subs[si].count;
        if (cnt < 2) continue;
        for (int k = 0; k < cnt - 1; k++) {
            double ax = g_pts[st + k].x, ay = g_pts[st + k].y;
            double bx = g_pts[st + k + 1].x, by = g_pts[st + k + 1].y;
            if ((bx - ax) * (bx - ax) + (by - ay) * (by - ay) < 1e-6) continue;
            arca_raster_draw_line(h, ax, ay, bx, by, sw, rgba);
        }
        if (g_subs[si].closed && cnt >= 3) {
            double ax = g_pts[st + cnt - 1].x, ay = g_pts[st + cnt - 1].y;
            double bx = g_pts[st].x, by = g_pts[st].y;
            if ((bx - ax) * (bx - ax) + (by - ay) * (by - ay) >= 1e-6) {
                arca_raster_draw_line(h, ax, ay, bx, by, sw, rgba);
            }
        }
    }
}

/* Fast axis-aligned & transformed rectangle fill */
void arca_raster_fill_rect(int64_t h, double x, double y, double w, double hh, int64_t rgba) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || w <= 0.0 || hh <= 0.0) return;
    if (!is_axis_aligned(&b->state)) {
        arca_raster_path_begin(h);
        arca_raster_path_move(h, x, y);
        arca_raster_path_line(h, x + w, y);
        arca_raster_path_line(h, x + w, y + hh);
        arca_raster_path_line(h, x, y + hh);
        arca_raster_path_close(h);
        arca_raster_path_fill(h, rgba, 0);
        return;
    }
    uint8_t sr, sg, sb, sa0;
    unpack_rgba(rgba, &sr, &sg, &sb, &sa0);
    uint8_t sa = (uint8_t)clamp_i((int)round((double)sa0 * b->state.alpha), 0, 255);
    if (sa == 0) return;

    double x0, y0, x1, y1;
    xform_pt(&b->state, x, y, &x0, &y0);
    xform_pt(&b->state, x + w, y + hh, &x1, &y1);
    if (x0 > x1) { double t = x0; x0 = x1; x1 = t; }
    if (y0 > y1) { double t = y0; y0 = y1; y1 = t; }
    int ix0 = clamp_i((int)round(x0), b->state.clip_x0, b->state.clip_x1);
    int iy0 = clamp_i((int)round(y0), b->state.clip_y0, b->state.clip_y1);
    int ix1 = clamp_i((int)round(x1), b->state.clip_x0, b->state.clip_x1);
    int iy1 = clamp_i((int)round(y1), b->state.clip_y0, b->state.clip_y1);
    if (ix0 >= ix1 || iy0 >= iy1) return;

    for (int row_y = iy0; row_y < iy1; row_y++) {
        uint8_t *row = b->pixels + (size_t)row_y * (size_t)b->width * 4;
        fill_span_rgba(row, ix0, ix1, sr, sg, sb, sa, b->state.blend_mode);
    }
}

/* Signed distance to rounded rectangle (sqrt instead of slower hypot) */
static inline double sdf_rrect(double px, double py, double cx, double cy, double hw, double hh, double r) {
    double qx = fabs(px - cx) - (hw - r);
    double qy = fabs(py - cy) - (hh - r);
    double ox = qx > 0 ? qx : 0;
    double oy = qy > 0 ? qy : 0;
    double inside = qx > qy ? qx : qy;
    if (inside > 0.0) inside = 0.0;
    return sqrt(ox * ox + oy * oy) + inside - r;
}

void arca_raster_fill_rrect(int64_t h, double x, double y, double w, double hh, double radius, int64_t rgba) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || w <= 0.0 || hh <= 0.0) return;
    if (radius <= 0.5 && is_axis_aligned(&b->state)) {
        arca_raster_fill_rect(h, x, y, w, hh, rgba);
        return;
    }
    uint8_t sr, sg, sb, sa0;
    unpack_rgba(rgba, &sr, &sg, &sb, &sa0);
    uint8_t sa = (uint8_t)clamp_i((int)round((double)sa0 * b->state.alpha), 0, 255);
    if (sa == 0) return;

    double r = fmin(fmax(radius, 0.0), fmin(w, hh) * 0.5);
    if (is_axis_aligned(&b->state)) {
        double x0, y0, x1, y1;
        xform_pt(&b->state, x, y, &x0, &y0);
        xform_pt(&b->state, x + w, y + hh, &x1, &y1);
        if (x0 > x1) { double t = x0; x0 = x1; x1 = t; }
        if (y0 > y1) { double t = y0; y0 = y1; y1 = t; }
        double sw = x1 - x0, sh = y1 - y0;
        double rs = fmin(r * fabs(b->state.a), fmin(sw, sh) * 0.5);
        double cx = (x0 + x1) * 0.5, cy = (y0 + y1) * 0.5, hw = sw * 0.5, hhh = sh * 0.5;
        int ix0 = clamp_i((int)floor(x0) - 1, b->state.clip_x0, b->state.clip_x1);
        int iy0 = clamp_i((int)floor(y0) - 1, b->state.clip_y0, b->state.clip_y1);
        int ix1 = clamp_i((int)ceil(x1) + 1, b->state.clip_x0, b->state.clip_x1);
        int iy1 = clamp_i((int)ceil(y1) + 1, b->state.clip_y0, b->state.clip_y1);
        int inner_y0 = clamp_i((int)ceil(y0 + rs), iy0, iy1);
        int inner_y1 = clamp_i((int)floor(y1 - rs), iy0, iy1);
        int inner_x0 = clamp_i((int)ceil(x0), ix0, ix1);
        int inner_x1 = clamp_i((int)floor(x1), ix0, ix1);

        for (int py = iy0; py < iy1; py++) {
            uint8_t *row = b->pixels + (size_t)py * (size_t)b->width * 4;
            if (py >= inner_y0 && py < inner_y1 && inner_x0 < inner_x1) {
                fill_span_rgba(row, inner_x0, inner_x1, sr, sg, sb, sa, b->state.blend_mode);
                for (int px = ix0; px < inner_x0; px++) {
                    double d = sdf_rrect(px + 0.5, py + 0.5, cx, cy, hw, hhh, rs);
                    if (d < 0.5) {
                        uint8_t ea = (uint8_t)round((double)sa * clamp_d(0.5 - d, 0.0, 1.0));
                        if (ea) blend_pixel_mode(row + (size_t)px * 4, sr, sg, sb, ea, b->state.blend_mode);
                    }
                }
                for (int px = inner_x1; px < ix1; px++) {
                    double d = sdf_rrect(px + 0.5, py + 0.5, cx, cy, hw, hhh, rs);
                    if (d < 0.5) {
                        uint8_t ea = (uint8_t)round((double)sa * clamp_d(0.5 - d, 0.0, 1.0));
                        if (ea) blend_pixel_mode(row + (size_t)px * 4, sr, sg, sb, ea, b->state.blend_mode);
                    }
                }
                continue;
            }
            for (int px = ix0; px < ix1; px++) {
                double d = sdf_rrect(px + 0.5, py + 0.5, cx, cy, hw, hhh, rs);
                if (d >= 0.5) continue;
                uint8_t ea = (d <= -0.5) ? sa : (uint8_t)round((double)sa * (0.5 - d));
                if (ea) blend_pixel_mode(row + (size_t)px * 4, sr, sg, sb, ea, b->state.blend_mode);
            }
        }
        return;
    }

    /* Transformed rounded rect via path */
    arca_raster_path_begin(h);
    arca_raster_path_move(h, x + r, y);
    arca_raster_path_line(h, x + w - r, y);
    if (r > 0) arca_raster_path_arc(h, x + w - r, y + r, r, -M_PI * 0.5, 0.0, 0);
    arca_raster_path_line(h, x + w, y + hh - r);
    if (r > 0) arca_raster_path_arc(h, x + w - r, y + hh - r, r, 0.0, M_PI * 0.5, 0);
    arca_raster_path_line(h, x + r, y + hh);
    if (r > 0) arca_raster_path_arc(h, x + r, y + hh - r, r, M_PI * 0.5, M_PI, 0);
    arca_raster_path_line(h, x, y + r);
    if (r > 0) arca_raster_path_arc(h, x + r, y + r, r, M_PI, M_PI * 1.5, 0);
    arca_raster_path_close(h);
    arca_raster_path_fill(h, rgba, 0);
}

void arca_raster_stroke_rrect(int64_t h, double x, double y, double w, double hh, double radius, double bw, int64_t rgba) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || w <= 0.0 || hh <= 0.0 || bw <= 0.0) return;
    if (!is_axis_aligned(&b->state)) {
        uint8_t sr, sg, sb, sa0;
        unpack_rgba(rgba, &sr, &sg, &sb, &sa0);
        uint8_t sa = (uint8_t)clamp_i((int)round((double)sa0 * b->state.alpha), 0, 255);
        if (sa == 0) return;
        double pad = bw + 2.0;
        double p0x, p0y, p1x, p1y, p2x, p2y, p3x, p3y;
        xform_pt(&b->state, x - pad, y - pad, &p0x, &p0y);
        xform_pt(&b->state, x + w + pad, y - pad, &p1x, &p1y);
        xform_pt(&b->state, x + w + pad, y + hh + pad, &p2x, &p2y);
        xform_pt(&b->state, x - pad, y + hh + pad, &p3x, &p3y);
        double minx = fmin(fmin(p0x, p1x), fmin(p2x, p3x));
        double maxx = fmax(fmax(p0x, p1x), fmax(p2x, p3x));
        double miny = fmin(fmin(p0y, p1y), fmin(p2y, p3y));
        double maxy = fmax(fmax(p0y, p1y), fmax(p2y, p3y));
        int rix0 = clamp_i((int)floor(minx), b->state.clip_x0, b->state.clip_x1);
        int riy0 = clamp_i((int)floor(miny), b->state.clip_y0, b->state.clip_y1);
        int rix1 = clamp_i((int)ceil(maxx), b->state.clip_x0, b->state.clip_x1);
        int riy1 = clamp_i((int)ceil(maxy), b->state.clip_y0, b->state.clip_y1);
        double det = b->state.a * b->state.d - b->state.b * b->state.c;
        if (fabs(det) < 1e-8) return;
        double inv_det = 1.0 / det;
        double ia = b->state.d * inv_det, ib = -b->state.b * inv_det;
        double ic = -b->state.c * inv_det, id = b->state.a * inv_det;
        double lcx = x + w * 0.5, lcy = y + hh * 0.5, lhw = w * 0.5, lhh = hh * 0.5;
        double lrs = fmin(fmax(radius, 0.0), fmin(w, hh) * 0.5);
        double sc = sqrt(fabs(det));
        double half_bw = 0.5 * bw;
        double outer_lim = half_bw + 0.6 / sc;
        for (int py = riy0; py < riy1; py++) {
            uint8_t *row = b->pixels + (size_t)py * (size_t)b->width * 4;
            double sy = py + 0.5 - b->state.ty;
            for (int px = rix0; px < rix1; px++) {
                double sx = px + 0.5 - b->state.tx;
                double lx = ia * sx + ic * sy;
                double ly = ib * sx + id * sy;
                /* Fast interior/exterior skip without sqrt for pixels far from border */
                double qx = fabs(lx - lcx) - lhw;
                double qy = fabs(ly - lcy) - lhh;
                if (qx < -lrs - outer_lim && qy < -lrs - outer_lim) continue;
                double d = sdf_rrect(lx, ly, lcx, lcy, lhw, lhh, lrs);
                double ad = fabs(d + half_bw) - half_bw;
                if (ad >= 0.6 / sc) continue;
                double cov = clamp_d(0.5 - ad * sc, 0.0, 1.0);
                uint8_t ea = (uint8_t)round((double)sa * cov);
                if (ea) blend_pixel_mode(row + (size_t)px * 4, sr, sg, sb, ea, b->state.blend_mode);
            }
        }
        return;
    }
    uint8_t sr, sg, sb, sa0;
    unpack_rgba(rgba, &sr, &sg, &sb, &sa0);
    uint8_t sa = (uint8_t)clamp_i((int)round((double)sa0 * b->state.alpha), 0, 255);
    if (sa == 0) return;

    double x0, y0, x1, y1;
    xform_pt(&b->state, x, y, &x0, &y0);
    xform_pt(&b->state, x + w, y + hh, &x1, &y1);
    if (x0 > x1) { double t = x0; x0 = x1; x1 = t; }
    if (y0 > y1) { double t = y0; y0 = y1; y1 = t; }
    double sw = x1 - x0, sh = y1 - y0;
    double sc = fabs(b->state.a);
    double rs = fmin(fmax(radius, 0.0) * sc, fmin(sw, sh) * 0.5);
    double bws = fmax(1.0, bw * sc);
    double cx = (x0 + x1) * 0.5, cy = (y0 + y1) * 0.5, hw = sw * 0.5, hhh = sh * 0.5;
    int ix0 = clamp_i((int)floor(x0) - 2, b->state.clip_x0, b->state.clip_x1);
    int iy0 = clamp_i((int)floor(y0) - 2, b->state.clip_y0, b->state.clip_y1);
    int ix1 = clamp_i((int)ceil(x1) + 2, b->state.clip_x0, b->state.clip_x1);
    int iy1 = clamp_i((int)ceil(y1) + 2, b->state.clip_y0, b->state.clip_y1);

    int in_x0 = clamp_i((int)ceil(x0 + rs + bws + 2.0), ix0, ix1);
    int in_x1 = clamp_i((int)floor(x1 - rs - bws - 2.0), ix0, ix1);
    int in_y0 = clamp_i((int)ceil(y0 + rs + bws + 2.0), iy0, iy1);
    int in_y1 = clamp_i((int)floor(y1 - rs - bws - 2.0), iy0, iy1);

    for (int py = iy0; py < iy1; py++) {
        uint8_t *row = b->pixels + (size_t)py * (size_t)b->width * 4;
        int skip_mid = (py >= in_y0 && py < in_y1 && in_x0 < in_x1);
        for (int px = ix0; px < ix1; px++) {
            if (skip_mid && px == in_x0) { px = in_x1 - 1; continue; }
            double d = sdf_rrect(px + 0.5, py + 0.5, cx, cy, hw, hhh, rs);
            if (d >= 0.5 || d <= -bws - 0.5) continue;
            double outer_cov = clamp_d(0.5 - d, 0.0, 1.0);
            double inner_cov = clamp_d(d + bws + 0.5, 0.0, 1.0);
            double cov = fmin(outer_cov, inner_cov);
            uint8_t ea = (uint8_t)round((double)sa * cov);
            if (ea) blend_pixel_mode(row + (size_t)px * 4, sr, sg, sb, ea, b->state.blend_mode);
        }
    }
}

void arca_raster_fill_circle(int64_t h, double cx, double cy, double r, int64_t rgba) {
    arca_raster_fill_rrect(h, cx - r, cy - r, r * 2.0, r * 2.0, r, rgba);
}

void arca_raster_stroke_circle(int64_t h, double cx, double cy, double r, double bw, int64_t rgba) {
    arca_raster_stroke_rrect(h, cx - r, cy - r, r * 2.0, r * 2.0, r, bw, rgba);
}

/* Multi-stop gradient parser: "0:0xff0000ff;0.5:0x00ff00ff;1:0x0000ffff" or "0:#rrggbbaa;..." */
typedef struct { double pos; uint8_t r, g, b, a; } GradStop;

static int parse_stops(const char *s, GradStop *out, int max_n) {
    if (!s || !s[0]) return 0;
    int n = 0;
    const char *p = s;
    while (*p && n < max_n) {
        while (*p == ';' || *p == ' ') p++;
        if (!*p) break;
        char *end = NULL;
        double pos = strtod(p, &end);
        if (end == p) break;
        p = end;
        if (*p == ':') p++;
        if (*p == '#') p++;
        else if (p[0] == '0' && (p[1] == 'x' || p[1] == 'X')) p += 2;
        uint64_t col = strtoull(p, &end, 16);
        size_t digits = (size_t)(end - p);
        p = end;
        uint8_t r, g, b, a = 255;
        if (digits <= 6) {
            r = (uint8_t)((col >> 16) & 0xFF);
            g = (uint8_t)((col >> 8) & 0xFF);
            b = (uint8_t)(col & 0xFF);
        } else {
            r = (uint8_t)((col >> 24) & 0xFF);
            g = (uint8_t)((col >> 16) & 0xFF);
            b = (uint8_t)((col >> 8) & 0xFF);
            a = (uint8_t)(col & 0xFF);
        }
        out[n].pos = clamp_d(pos, 0.0, 1.0);
        out[n].r = r; out[n].g = g; out[n].b = b; out[n].a = a;
        n++;
        while (*p && *p != ';') p++;
    }
    return n;
}

static inline void eval_gradient(const GradStop *st, int n, double t, uint8_t *r, uint8_t *g, uint8_t *b, uint8_t *a) {
    if (n <= 0) { *r = *g = *b = *a = 0; return; }
    if (t <= st[0].pos || n == 1) { *r = st[0].r; *g = st[0].g; *b = st[0].b; *a = st[0].a; return; }
    if (t >= st[n - 1].pos) { *r = st[n-1].r; *g = st[n-1].g; *b = st[n-1].b; *a = st[n-1].a; return; }
    for (int i = 0; i + 1 < n; i++) {
        if (t >= st[i].pos && t <= st[i + 1].pos) {
            double span = st[i + 1].pos - st[i].pos;
            double f = span > 1e-6 ? (t - st[i].pos) / span : 0.0;
            *r = (uint8_t)round(st[i].r + (st[i+1].r - st[i].r) * f);
            *g = (uint8_t)round(st[i].g + (st[i+1].g - st[i].g) * f);
            *b = (uint8_t)round(st[i].b + (st[i+1].b - st[i].b) * f);
            *a = (uint8_t)round(st[i].a + (st[i+1].a - st[i].a) * f);
            return;
        }
    }
    *r = st[n-1].r; *g = st[n-1].g; *b = st[n-1].b; *a = st[n-1].a;
}

void arca_raster_fill_gradient_linear(int64_t h, double x, double y, double w, double hh, double radius,
                                      double angle_deg, const char *stops_str) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || w <= 0.0 || hh <= 0.0) return;
    GradStop stops[16];
    int nstops = parse_stops(stops_str, stops, 16);
    if (nstops == 0) return;

    double x0, y0, x1, y1;
    xform_pt(&b->state, x, y, &x0, &y0);
    xform_pt(&b->state, x + w, y + hh, &x1, &y1);
    if (x0 > x1) { double t = x0; x0 = x1; x1 = t; }
    if (y0 > y1) { double t = y0; y0 = y1; y1 = t; }
    double sw = x1 - x0, sh = y1 - y0;
    double rs = fmin(fmax(radius, 0.0) * fabs(b->state.a), fmin(sw, sh) * 0.5);
    double cx = (x0 + x1) * 0.5, cy = (y0 + y1) * 0.5, hw = sw * 0.5, hhh = sh * 0.5;
    int ix0 = clamp_i((int)floor(x0), b->state.clip_x0, b->state.clip_x1);
    int iy0 = clamp_i((int)floor(y0), b->state.clip_y0, b->state.clip_y1);
    int ix1 = clamp_i((int)ceil(x1), b->state.clip_x0, b->state.clip_x1);
    int iy1 = clamp_i((int)ceil(y1), b->state.clip_y0, b->state.clip_y1);

    /* Precompute 256-entry RGBA gradient LUT once per call (eliminates 2M stop-searches/frame!) */
    uint32_t lut[256];
    int all_opaque = (b->state.alpha >= 0.999 && b->state.blend_mode == ARCA_BLEND_NORMAL);
    for (int i = 0; i < 256; i++) {
        uint8_t cr, cg, cb, ca;
        eval_gradient(stops, nstops, (double)i / 255.0, &cr, &cg, &cb, &ca);
        uint8_t ea = (uint8_t)round((double)ca * b->state.alpha);
        if (ea < 255) all_opaque = 0;
        lut[i] = (uint32_t)cr | ((uint32_t)cg << 8) | ((uint32_t)cb << 16) | ((uint32_t)ea << 24);
    }

    /* CSS gradient angle: 0deg = to top, 90deg = to right, 180deg = to bottom */
    double rad = (angle_deg - 90.0) * M_PI / 180.0;
    double dx = cos(rad), dy = sin(rad);

    /* Rotated/skewed transform path: map screen pixels back into local box coordinates */
    if (!is_axis_aligned(&b->state)) {
        double p0x, p0y, p1x, p1y, p2x, p2y, p3x, p3y;
        xform_pt(&b->state, x, y, &p0x, &p0y);
        xform_pt(&b->state, x + w, y, &p1x, &p1y);
        xform_pt(&b->state, x + w, y + hh, &p2x, &p2y);
        xform_pt(&b->state, x, y + hh, &p3x, &p3y);
        double minx = fmin(fmin(p0x, p1x), fmin(p2x, p3x));
        double maxx = fmax(fmax(p0x, p1x), fmax(p2x, p3x));
        double miny = fmin(fmin(p0y, p1y), fmin(p2y, p3y));
        double maxy = fmax(fmax(p0y, p1y), fmax(p2y, p3y));
        int rix0 = clamp_i((int)floor(minx) - 1, b->state.clip_x0, b->state.clip_x1);
        int riy0 = clamp_i((int)floor(miny) - 1, b->state.clip_y0, b->state.clip_y1);
        int rix1 = clamp_i((int)ceil(maxx) + 1, b->state.clip_x0, b->state.clip_x1);
        int riy1 = clamp_i((int)ceil(maxy) + 1, b->state.clip_y0, b->state.clip_y1);
        double det = b->state.a * b->state.d - b->state.b * b->state.c;
        if (fabs(det) < 1e-8) return;
        double inv_det = 1.0 / det;
        double ia = b->state.d * inv_det, ib = -b->state.b * inv_det;
        double ic = -b->state.c * inv_det, id = b->state.a * inv_det;
        double lcx = x + w * 0.5, lcy = y + hh * 0.5, lhw = w * 0.5, lhh = hh * 0.5;
        double lrs = fmin(fmax(radius, 0.0), fmin(w, hh) * 0.5);
        double l_hp = fabs(dx) * lhw + fabs(dy) * lhh;
        if (l_hp < 1e-6) l_hp = 1.0;
        double inv_lhp = 0.5 * 255.0 / l_hp;
        for (int py = riy0; py < riy1; py++) {
            uint8_t *row = b->pixels + (size_t)py * (size_t)b->width * 4;
            double sy = py + 0.5 - b->state.ty;
            for (int px = rix0; px < rix1; px++) {
                double sx = px + 0.5 - b->state.tx;
                double lx = ia * sx + ic * sy;
                double ly = ib * sx + id * sy;
                double d = sdf_rrect(lx, ly, lcx, lcy, lhw, lhh, lrs);
                if (d >= 0.5) continue;
                double cov = (d <= -0.5) ? 1.0 : (0.5 - d);
                int idx = clamp_i((int)(127.5 + ((lx - lcx) * dx + (ly - lcy) * dy) * inv_lhp), 0, 255);
                uint32_t c = lut[idx];
                uint8_t cr = (uint8_t)(c & 0xFF);
                uint8_t cg = (uint8_t)((c >> 8) & 0xFF);
                uint8_t cb = (uint8_t)((c >> 16) & 0xFF);
                uint8_t ca = (uint8_t)((c >> 24) & 0xFF);
                uint8_t ea = (cov >= 0.999) ? ca : (uint8_t)((ca * (uint32_t)(cov * 255.0) + 127) / 255);
                if (ea) blend_pixel_mode(row + (size_t)px * 4, cr, cg, cb, ea, b->state.blend_mode);
            }
        }
        return;
    }

    double half_proj = fabs(dx) * hw + fabs(dy) * hhh;
    if (half_proj < 1e-6) half_proj = 1.0;
    double step_x = (dx / half_proj) * 0.5 * 255.0;
    double scale_y = (dy / half_proj) * 0.5 * 255.0;

    if (rs <= 0.5 && all_opaque) {
        for (int py = iy0; py < iy1; py++) {
            uint32_t *row32 = (uint32_t *)(b->pixels + (size_t)py * (size_t)b->width * 4);
            double t = (((ix0 + 0.5 - cx) * dx + (py + 0.5 - cy) * dy) / half_proj * 0.5 + 0.5) * 255.0;
            for (int px = ix0; px < ix1; px++, t += step_x) {
                int idx = (int)t;
                if (idx < 0) idx = 0; else if (idx > 255) idx = 255;
                row32[px] = lut[idx];
            }
        }
        return;
    }

    for (int py = iy0; py < iy1; py++) {
        uint8_t *row = b->pixels + (size_t)py * (size_t)b->width * 4;
        double base_t = 127.5 + ((py + 0.5) - cy) * scale_y + ((ix0 + 0.5) - cx) * step_x;
        double t = base_t;
        for (int px = ix0; px < ix1; px++, t += step_x) {
            double cov = 1.0;
            if (rs > 0.5) {
                double d = sdf_rrect(px + 0.5, py + 0.5, cx, cy, hw, hhh, rs);
                if (d >= 0.5) continue;
                if (d > -0.5) cov = 0.5 - d;
            }
            int idx = (int)t;
            if (idx < 0) idx = 0; else if (idx > 255) idx = 255;
            uint32_t c = lut[idx];
            uint8_t cr = (uint8_t)(c & 0xFF);
            uint8_t cg = (uint8_t)((c >> 8) & 0xFF);
            uint8_t cb = (uint8_t)((c >> 16) & 0xFF);
            uint8_t ca = (uint8_t)((c >> 24) & 0xFF);
            uint8_t ea = (cov >= 0.999) ? ca : (uint8_t)((ca * (uint32_t)(cov * 255.0) + 127) / 255);
            if (ea) blend_pixel_mode(row + (size_t)px * 4, cr, cg, cb, ea, b->state.blend_mode);
        }
    }
}

void arca_raster_fill_gradient_radial(int64_t h, double x, double y, double w, double hh, double radius,
                                      double gcx_rel, double gcy_rel, double gr_rel, const char *stops_str) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || w <= 0.0 || hh <= 0.0) return;
    GradStop stops[16];
    int nstops = parse_stops(stops_str, stops, 16);
    if (nstops == 0) return;

    double x0, y0, x1, y1;
    xform_pt(&b->state, x, y, &x0, &y0);
    xform_pt(&b->state, x + w, y + hh, &x1, &y1);
    if (x0 > x1) { double t = x0; x0 = x1; x1 = t; }
    if (y0 > y1) { double t = y0; y0 = y1; y1 = t; }
    double sw = x1 - x0, sh = y1 - y0;
    double rs = fmin(fmax(radius, 0.0) * fabs(b->state.a), fmin(sw, sh) * 0.5);
    double cx = (x0 + x1) * 0.5, cy = (y0 + y1) * 0.5, hw = sw * 0.5, hhh = sh * 0.5;
    double gcx = x0 + sw * gcx_rel, gcy = y0 + sh * gcy_rel;
    double grx = fmax(1.0, sw * gr_rel), gry = fmax(1.0, sh * gr_rel);

    int ix0 = clamp_i((int)floor(x0), b->state.clip_x0, b->state.clip_x1);
    int iy0 = clamp_i((int)floor(y0), b->state.clip_y0, b->state.clip_y1);
    int ix1 = clamp_i((int)ceil(x1), b->state.clip_x0, b->state.clip_x1);
    int iy1 = clamp_i((int)ceil(y1), b->state.clip_y0, b->state.clip_y1);

    for (int py = iy0; py < iy1; py++) {
        uint8_t *row = b->pixels + (size_t)py * (size_t)b->width * 4;
        double dy = (py + 0.5 - gcy) / gry;
        for (int px = ix0; px < ix1; px++) {
            double cov = 1.0;
            if (rs > 0.5) {
                double d = sdf_rrect(px + 0.5, py + 0.5, cx, cy, hw, hhh, rs);
                if (d >= 0.5) continue;
                cov = clamp_d(0.5 - d, 0.0, 1.0);
            }
            double dx = (px + 0.5 - gcx) / grx;
            double t = clamp_d(hypot(dx, dy), 0.0, 1.0);
            uint8_t cr, cg, cb, ca;
            eval_gradient(stops, nstops, t, &cr, &cg, &cb, &ca);
            uint8_t ea = (uint8_t)round((double)ca * b->state.alpha * cov);
            if (ea) blend_pixel_mode(row + (size_t)px * 4, cr, cg, cb, ea, b->state.blend_mode);
        }
    }
}

/* Soft box-shadow using analytical Gaussian falloff on SDF (zero extra temp buffer!) */
void arca_raster_box_shadow(int64_t h, double x, double y, double w, double hh, double radius,
                            double ox, double oy, double blur, double spread, int64_t rgba) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || w <= 0.0 || hh <= 0.0) return;
    uint8_t sr, sg, sb, sa0;
    unpack_rgba(rgba, &sr, &sg, &sb, &sa0);
    uint8_t sa = (uint8_t)clamp_i((int)round((double)sa0 * b->state.alpha), 0, 255);
    if (sa == 0) return;

    double sx0, sy0, sx1, sy1;
    xform_pt(&b->state, x + ox - spread, y + oy - spread, &sx0, &sy0);
    xform_pt(&b->state, x + w + ox + spread, y + hh + oy + spread, &sx1, &sy1);
    if (sx0 > sx1) { double t = sx0; sx0 = sx1; sx1 = t; }
    if (sy0 > sy1) { double t = sy0; sy0 = sy1; sy1 = t; }
    double sc = fabs(b->state.a);
    double sig = fmax(0.5, blur * sc * 0.5);
    double pad = ceil(sig * 3.0);
    double sw = sx1 - sx0, sh = sy1 - sy0;
    double rs = fmin(fmax(radius + spread, 0.0) * sc, fmin(sw, sh) * 0.5);
    double cx = (sx0 + sx1) * 0.5, cy = (sy0 + sy1) * 0.5, hw = sw * 0.5, hhh = sh * 0.5;

    int ix0 = clamp_i((int)floor(sx0 - pad), b->state.clip_x0, b->state.clip_x1);
    int iy0 = clamp_i((int)floor(sy0 - pad), b->state.clip_y0, b->state.clip_y1);
    int ix1 = clamp_i((int)ceil(sx1 + pad), b->state.clip_x0, b->state.clip_x1);
    int iy1 = clamp_i((int)ceil(sy1 + pad), b->state.clip_y0, b->state.clip_y1);

    /* Precompute 512-entry Gaussian erfc LUT for d in [-pad, +pad] + NEON fast-path for interior spans! */
    static uint8_t erfc_lut[512];
    static int erfc_init = 0;
    if (!erfc_init) {
        for (int i = 0; i < 512; i++) {
            double z = -3.0 + 6.0 * ((double)i / 511.0);
            double v = 0.5 * erfc(z * 0.70710678);
            erfc_lut[i] = clamp_u8((int)round(v * 255.0));
        }
        erfc_init = 1;
    }
    double inv_span = 511.0 / (2.0 * pad);

    /* Compute card border-box bounds so outer shadow is clipped out of element interior (CSS spec) */
    double cx0, cy0, cx1, cy1;
    xform_pt(&b->state, x, y, &cx0, &cy0);
    xform_pt(&b->state, x + w, y + hh, &cx1, &cy1);
    if (cx0 > cx1) { double t = cx0; cx0 = cx1; cx1 = t; }
    if (cy0 > cy1) { double t = cy0; cy0 = cy1; cy1 = t; }
    double card_cx = (cx0 + cx1) * 0.5, card_cy = (cy0 + cy1) * 0.5;
    double card_hw = (cx1 - cx0) * 0.5, card_hh = (cy1 - cy0) * 0.5;
    double card_rs = fmin(fmax(radius, 0.0) * sc, fmin(card_hw, card_hh));

    int step = (blur * sc >= 24.0) ? 4 : ((blur * sc >= 8.0) ? 2 : 1);
    int mode = b->state.blend_mode;
    /* Fast skip bounds strictly inside card border-box (zero SDF calls for interior blocks!) */
    int skip_y0 = (int)ceil(cy0 + card_rs + step);
    int skip_y1 = (int)floor(cy1 - card_rs - step);
    int skip_x0 = (int)ceil(cx0 + step);
    int skip_x1 = (int)floor(cx1 - step);
    int stride = b->width * 4;
    for (int py = iy0; py < iy1; py += step) {
        int rows_left = iy1 - py;
        int rh = (step < rows_left) ? step : rows_left;
        int skip_row = (py >= skip_y0 && py + rh <= skip_y1 && skip_x0 < skip_x1);
        for (int px = ix0; px < ix1; px += step) {
            if (skip_row && px >= skip_x0 && px + step <= skip_x1) {
                /* Jump right to skip_x1 aligned to step */
                int jump = skip_x1 - ((skip_x1 - ix0) % step);
                if (jump > px) { px = jump - step; continue; }
            }
            double sample_x = px + 0.5 * step;
            double sample_y = py + 0.5 * step;
            double dc = sdf_rrect(sample_x, sample_y, card_cx, card_cy, card_hw, card_hh, card_rs);
            if (dc <= -0.5 * step) continue;
            double d = sdf_rrect(sample_x, sample_y, cx, cy, hw, hhh, rs);
            if (d >= pad) continue;
            uint8_t ea;
            if (d <= -pad) {
                ea = sa;
            } else {
                int idx = clamp_i((int)((d + pad) * inv_span), 0, 511);
                ea = (uint8_t)(((uint32_t)sa * erfc_lut[idx] + 127) / 255);
            }
            if (dc < 0.5 * step) {
                double clip_cov = clamp_d((dc + 0.5 * step) / (double)step, 0.0, 1.0);
                ea = (uint8_t)round((double)ea * clip_cov);
            }
            if (!ea) continue;
            int px_end = (px + step < ix1) ? (px + step) : ix1;
            for (int ry = 0; ry < rh; ry++) {
                uint8_t *row = b->pixels + (size_t)(py + ry) * (size_t)stride;
                fill_span_rgba(row, px, px_end, sr, sg, sb, ea, mode);
            }
        }
    }
}

/* 3-pass separable box blur (O(1) per pixel, Gaussian approximation) */
static void box_blur_h(const uint8_t *src, uint8_t *dst, int w, int h, int rad) {
    if (rad <= 0 || w <= 0 || h <= 0) {
        if (src != dst && w > 0 && h > 0) memcpy(dst, src, (size_t)w * (size_t)h * 4);
        return;
    }
    const uint64_t inv_fp = (1ULL << 20) / (uint64_t)(2 * rad + 1);
    const uint64_t half_fp = 1ULL << 19;
    for (int y = 0; y < h; y++) {
        const uint8_t *srow = src + (size_t)y * (size_t)w * 4;
        uint8_t *drow = dst + (size_t)y * (size_t)w * 4;
        int acc0 = 0, acc1 = 0, acc2 = 0, acc3 = 0;
        for (int k = -rad; k <= rad; k++) {
            int cx = k < 0 ? 0 : (k >= w ? w - 1 : k);
            const uint8_t *sp = srow + (size_t)cx * 4;
            acc0 += sp[0]; acc1 += sp[1]; acc2 += sp[2]; acc3 += sp[3];
        }
        for (int x = 0; x < w; x++) {
            uint8_t *dp = drow + (size_t)x * 4;
            dp[0] = (uint8_t)(((uint64_t)acc0 * inv_fp + half_fp) >> 20);
            dp[1] = (uint8_t)(((uint64_t)acc1 * inv_fp + half_fp) >> 20);
            dp[2] = (uint8_t)(((uint64_t)acc2 * inv_fp + half_fp) >> 20);
            dp[3] = (uint8_t)(((uint64_t)acc3 * inv_fp + half_fp) >> 20);
            int l = x - rad; if (l < 0) l = 0;
            int r = x + rad + 1; if (r >= w) r = w - 1;
            const uint8_t *pl = srow + (size_t)l * 4;
            const uint8_t *pr = srow + (size_t)r * 4;
            acc0 += pr[0] - pl[0]; acc1 += pr[1] - pl[1];
            acc2 += pr[2] - pl[2]; acc3 += pr[3] - pl[3];
        }
    }
}

static void box_blur_v(const uint8_t *src, uint8_t *dst, int w, int h, int rad) {
    if (rad <= 0 || w <= 0 || h <= 0) {
        if (src != dst && w > 0 && h > 0) memcpy(dst, src, (size_t)w * (size_t)h * 4);
        return;
    }
    const uint64_t inv_fp = (1ULL << 20) / (uint64_t)(2 * rad + 1);
    const uint64_t half_fp = 1ULL << 19;
    const size_t stride = (size_t)w * 4;
    for (int x = 0; x < w; x++) {
        const size_t xoff = (size_t)x * 4;
        int acc0 = 0, acc1 = 0, acc2 = 0, acc3 = 0;
        for (int k = -rad; k <= rad; k++) {
            int cy = k < 0 ? 0 : (k >= h ? h - 1 : k);
            const uint8_t *p = src + (size_t)cy * stride + xoff;
            acc0 += p[0]; acc1 += p[1]; acc2 += p[2]; acc3 += p[3];
        }
        for (int y = 0; y < h; y++) {
            uint8_t *dp = dst + (size_t)y * stride + xoff;
            dp[0] = (uint8_t)(((uint64_t)acc0 * inv_fp + half_fp) >> 20);
            dp[1] = (uint8_t)(((uint64_t)acc1 * inv_fp + half_fp) >> 20);
            dp[2] = (uint8_t)(((uint64_t)acc2 * inv_fp + half_fp) >> 20);
            dp[3] = (uint8_t)(((uint64_t)acc3 * inv_fp + half_fp) >> 20);
            int t = y - rad; if (t < 0) t = 0;
            int bt = y + rad + 1; if (bt >= h) bt = h - 1;
            const uint8_t *pt = src + (size_t)t * stride + xoff;
            const uint8_t *pb = src + (size_t)bt * stride + xoff;
            acc0 += pb[0] - pt[0]; acc1 += pb[1] - pt[1];
            acc2 += pb[2] - pt[2]; acc3 += pb[3] - pt[3];
        }
    }
}

/* Reusable scratch buffers for zero-churn downsampled Gaussian blur */
static uint8_t *g_blur_s0 = NULL;
static size_t g_blur_s0_cap = 0;
static uint8_t *g_blur_s1 = NULL;
static size_t g_blur_s1_cap = 0;

static int ensure_blur_scratch(size_t bytes) {
    if (bytes > g_blur_s0_cap) {
        uint8_t *n = (uint8_t *)realloc(g_blur_s0, bytes);
        if (!n) return 0;
        g_blur_s0 = n;
        g_blur_s0_cap = bytes;
    }
    if (bytes > g_blur_s1_cap) {
        uint8_t *n = (uint8_t *)realloc(g_blur_s1, bytes);
        if (!n) return 0;
        g_blur_s1 = n;
        g_blur_s1_cap = bytes;
    }
    return 1;
}

/* Kovesi 3-pass separable box blur approximating true Gaussian sigma */
static void gaussian_blur_3pass(uint8_t *buf, uint8_t *tmp, int w, int h, double sigma) {
    if (sigma < 0.35 || w <= 0 || h <= 0) return;
    double w_ideal = sqrt(4.0 * sigma * sigma + 1.0);
    int wl = (int)floor(w_ideal);
    if ((wl & 1) == 0) wl--;
    if (wl < 1) wl = 1;
    int wu = wl + 2;
    double m_ideal = (12.0 * sigma * sigma - 3.0 * (double)wl * wl - 12.0 * wl - 9.0) / (-4.0 * wl - 4.0);
    int m = clamp_i((int)round(m_ideal), 0, 3);
    for (int pass = 0; pass < 3; pass++) {
        int box_w = (pass < m) ? wl : wu;
        int rad = clamp_i((box_w - 1) / 2, 1, 160);
        box_blur_h(buf, tmp, w, h, rad);
        box_blur_v(tmp, buf, w, h, rad);
    }
}

static inline void sample_bilinear_rgba(const uint8_t *buf, int w, int h, double u, double v,
                                        int *out_r, int *out_g, int *out_b, int *out_a) {
    if (u < 0.0) u = 0.0; else if (u > (double)(w - 1)) u = (double)(w - 1);
    if (v < 0.0) v = 0.0; else if (v > (double)(h - 1)) v = (double)(h - 1);
    int x0 = (int)u, y0 = (int)v;
    int x1 = (x0 + 1 < w) ? (x0 + 1) : x0;
    int y1 = (y0 + 1 < h) ? (y0 + 1) : y0;
    int fx = (int)((u - (double)x0) * 256.0 + 0.5);
    int fy = (int)((v - (double)y0) * 256.0 + 0.5);
    int ifx = 256 - fx, ify = 256 - fy;
    int w00 = ifx * ify, w10 = fx * ify, w01 = ifx * fy, w11 = fx * fy;
    const size_t stride = (size_t)w * 4;
    const uint8_t *p00 = buf + (size_t)y0 * stride + (size_t)x0 * 4;
    const uint8_t *p10 = buf + (size_t)y0 * stride + (size_t)x1 * 4;
    const uint8_t *p01 = buf + (size_t)y1 * stride + (size_t)x0 * 4;
    const uint8_t *p11 = buf + (size_t)y1 * stride + (size_t)x1 * 4;
    *out_r = (p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11 + 32768) >> 16;
    *out_g = (p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11 + 32768) >> 16;
    *out_b = (p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11 + 32768) >> 16;
    *out_a = (p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11 + 32768) >> 16;
}

void arca_raster_blur(int64_t h, double radius) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || radius < 0.5) return;
    size_t sz = (size_t)b->width * (size_t)b->height * 4;
    if (!ensure_blur_scratch(sz)) return;
    gaussian_blur_3pass(b->pixels, g_blur_s1, b->width, b->height, radius);
}

/* Real CSS backdrop-filter: blur(R) clipped to transformed rounded rectangle SDF. */
void arca_raster_backdrop_blur_rrect(int64_t h, double x, double y, double w, double hh, double radius, double blur_r) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || w <= 0.0 || hh <= 0.0 || blur_r < 0.5) return;
    double alpha = clamp_d(b->state.alpha, 0.0, 1.0);
    if (alpha <= 0.002) return;

    double a = b->state.a, bb = b->state.b, c = b->state.c, d = b->state.d;
    double det = a * d - bb * c;
    if (fabs(det) < 1e-12) return;
    double inv_det = 1.0 / det;
    double sc = sqrt(fabs(det));
    double sigma = blur_r * sc;

    double p0x, p0y, p1x, p1y, p2x, p2y, p3x, p3y;
    xform_pt(&b->state, x, y, &p0x, &p0y);
    xform_pt(&b->state, x + w, y, &p1x, &p1y);
    xform_pt(&b->state, x + w, y + hh, &p2x, &p2y);
    xform_pt(&b->state, x, y + hh, &p3x, &p3y);
    double minx = fmin(fmin(p0x, p1x), fmin(p2x, p3x));
    double maxx = fmax(fmax(p0x, p1x), fmax(p2x, p3x));
    double miny = fmin(fmin(p0y, p1y), fmin(p2y, p3y));
    double maxy = fmax(fmax(p0y, p1y), fmax(p2y, p3y));

    int dx0 = clamp_i((int)floor(minx) - 1, b->state.clip_x0, b->state.clip_x1);
    int dy0 = clamp_i((int)floor(miny) - 1, b->state.clip_y0, b->state.clip_y1);
    int dx1 = clamp_i((int)ceil(maxx) + 1, b->state.clip_x0, b->state.clip_x1);
    int dy1 = clamp_i((int)ceil(maxy) + 1, b->state.clip_y0, b->state.clip_y1);
    if (dx0 >= dx1 || dy0 >= dy1) return;

    int pad = (int)ceil(sigma * 2.0);
    int sx0 = clamp_i(dx0 - pad, 0, b->width);
    int sy0 = clamp_i(dy0 - pad, 0, b->height);
    int sx1 = clamp_i(dx1 + pad, 0, b->width);
    int sy1 = clamp_i(dy1 + pad, 0, b->height);
    int sw = sx1 - sx0, sh = sy1 - sy0;
    if (sw <= 0 || sh <= 0) return;

    int ds = (sigma >= 40.0) ? 8 : ((sigma >= 14.0) ? 4 : ((sigma >= 5.0) ? 2 : 1));
    int dw = (sw + ds - 1) / ds;
    int dh = (sh + ds - 1) / ds;
    if (dw <= 0 || dh <= 0) return;

    size_t dbytes = (size_t)dw * (size_t)dh * 4;
    if (!ensure_blur_scratch(dbytes)) return;

    /* Downsample source region (box average for crisp alias-free blur input) */
    const size_t src_stride = (size_t)b->width * 4;
    if (ds == 1) {
        for (int row = 0; row < dh; row++) {
            memcpy(g_blur_s0 + (size_t)row * (size_t)dw * 4,
                   b->pixels + (size_t)(sy0 + row) * src_stride + (size_t)sx0 * 4,
                   (size_t)dw * 4);
        }
    } else {
        for (int gy = 0; gy < dh; gy++) {
            int y_start = sy0 + gy * ds;
            int y_end = y_start + ds; if (y_end > sy1) y_end = sy1;
            uint8_t *drow = g_blur_s0 + (size_t)gy * (size_t)dw * 4;
            for (int gx = 0; gx < dw; gx++) {
                int x_start = sx0 + gx * ds;
                int x_end = x_start + ds; if (x_end > sx1) x_end = sx1;
                uint32_t ar = 0, ag = 0, ab = 0, aa = 0, cnt = 0;
                for (int sy = y_start; sy < y_end; sy++) {
                    const uint8_t *srow = b->pixels + (size_t)sy * src_stride;
                    for (int sx = x_start; sx < x_end; sx++) {
                        const uint8_t *sp = srow + (size_t)sx * 4;
                        ar += sp[0]; ag += sp[1]; ab += sp[2]; aa += sp[3];
                        cnt++;
                    }
                }
                uint8_t *dp = drow + (size_t)gx * 4;
                if (cnt > 0) {
                    dp[0] = (uint8_t)(ar / cnt);
                    dp[1] = (uint8_t)(ag / cnt);
                    dp[2] = (uint8_t)(ab / cnt);
                    dp[3] = (uint8_t)(aa / cnt);
                }
            }
        }
    }

    gaussian_blur_3pass(g_blur_s0, g_blur_s1, dw, dh, sigma / (double)ds);

    /* Composite blurred backdrop inside transformed rounded rect SDF */
    double r = fmin(fmax(radius, 0.0), fmin(w, hh) * 0.5);
    double hw = w * 0.5, hhh = hh * 0.5;
    double lcx = x + hw, lcy = y + hhh;
    double tx = b->state.tx, ty = b->state.ty;
    double ia = d * inv_det, ib = -bb * inv_det, ic = -c * inv_det, id = a * inv_det;
    double inv_ds = 1.0 / (double)ds;
    uint8_t base_a = (uint8_t)clamp_i((int)round(alpha * 255.0), 0, 255);

    for (int py = dy0; py < dy1; py++) {
        uint8_t *drow = b->pixels + (size_t)py * src_stride;
        double qy = (double)py + 0.5 - ty;
        double v = ((double)py + 0.5 - (double)sy0) * inv_ds - 0.5;
        for (int px = dx0; px < dx1; px++) {
            double qx = (double)px + 0.5 - tx;
            double lx = ia * qx + ic * qy;
            double ly = ib * qx + id * qy;
            double dist = sdf_rrect(lx, ly, lcx, lcy, hw, hhh, r) * sc;
            if (dist >= 0.5) continue;
            double u = ((double)px + 0.5 - (double)sx0) * inv_ds - 0.5;
            int sr, sg, sb, sa_s;
            sample_bilinear_rgba(g_blur_s0, dw, dh, u, v, &sr, &sg, &sb, &sa_s);
            uint8_t ea = (dist <= -0.5) ? base_a : (uint8_t)round((double)base_a * (0.5 - dist));
            if (ea == 255) {
                uint8_t *dp = drow + (size_t)px * 4;
                dp[0] = (uint8_t)sr; dp[1] = (uint8_t)sg; dp[2] = (uint8_t)sb; dp[3] = 255;
            } else if (ea > 0) {
                blend_pixel_mode(drow + (size_t)px * 4, (uint8_t)sr, (uint8_t)sg, (uint8_t)sb, ea, ARCA_BLEND_NORMAL);
            }
        }
    }
}

/* Offscreen downsampled blur layer for CSS filter: blur(R) + mix-blend-mode */
#define ARCA_MAX_BLUR_LAYERS 8
typedef struct {
    int active;
    int64_t dst_h;
    int64_t layer_h;
    int lx0, ly0, lx1, ly1;
    int ds;
    double sigma;
    double saved_alpha;
    int saved_blend;
    int clip_x0, clip_y0, clip_x1, clip_y1;
} ArcaBlurLayer;

static ArcaBlurLayer g_blur_layers[ARCA_MAX_BLUR_LAYERS];

int64_t arca_raster_blur_layer_begin(int64_t dst_h, double x, double y, double w, double hh, double blur_r) {
    ArcaPixelBuf *dst = arca_raster_get_buf(dst_h);
    if (!dst || w <= 0.0 || hh <= 0.0 || blur_r < 0.5) return 0;
    int slot = -1;
    for (int i = 0; i < ARCA_MAX_BLUR_LAYERS; i++) {
        if (!g_blur_layers[i].active) { slot = i; break; }
    }
    if (slot < 0) return 0;

    double det = dst->state.a * dst->state.d - dst->state.b * dst->state.c;
    double sc = (fabs(det) > 1e-12) ? sqrt(fabs(det)) : 1.0;
    double sigma = blur_r * sc;

    double p0x, p0y, p1x, p1y, p2x, p2y, p3x, p3y;
    xform_pt(&dst->state, x, y, &p0x, &p0y);
    xform_pt(&dst->state, x + w, y, &p1x, &p1y);
    xform_pt(&dst->state, x + w, y + hh, &p2x, &p2y);
    xform_pt(&dst->state, x, y + hh, &p3x, &p3y);
    int pad = (int)ceil(sigma * 2.5);
    int lx0 = (int)floor(fmin(fmin(p0x, p1x), fmin(p2x, p3x))) - pad;
    int ly0 = (int)floor(fmin(fmin(p0y, p1y), fmin(p2y, p3y))) - pad;
    int lx1 = (int)ceil(fmax(fmax(p0x, p1x), fmax(p2x, p3x))) + pad;
    int ly1 = (int)ceil(fmax(fmax(p0y, p1y), fmax(p2y, p3y))) + pad;

    int ds = (sigma >= 40.0) ? 8 : ((sigma >= 14.0) ? 4 : ((sigma >= 5.0) ? 2 : 1));
    int lw = (lx1 - lx0 + ds - 1) / ds;
    int lh = (ly1 - ly0 + ds - 1) / ds;
    if (lw <= 0 || lh <= 0 || lw > 4096 || lh > 4096) return 0;

    int64_t layer_h = arca_raster_alloc_buf(lw, lh);
    if (layer_h <= 0) return 0;
    ArcaPixelBuf *lb = arca_raster_get_buf(layer_h);
    double inv_ds = 1.0 / (double)ds;
    lb->state.a = dst->state.a * inv_ds;
    lb->state.b = dst->state.b * inv_ds;
    lb->state.c = dst->state.c * inv_ds;
    lb->state.d = dst->state.d * inv_ds;
    lb->state.tx = (dst->state.tx - (double)lx0) * inv_ds;
    lb->state.ty = (dst->state.ty - (double)ly0) * inv_ds;
    lb->state.alpha = 1.0;
    lb->state.blend_mode = ARCA_BLEND_NORMAL;
    lb->state.clip_x0 = 0; lb->state.clip_y0 = 0;
    lb->state.clip_x1 = lw; lb->state.clip_y1 = lh;

    ArcaBlurLayer *L = &g_blur_layers[slot];
    L->active = 1;
    L->dst_h = dst_h;
    L->layer_h = layer_h;
    L->lx0 = lx0; L->ly0 = ly0; L->lx1 = lx1; L->ly1 = ly1;
    L->ds = ds;
    L->sigma = sigma;
    L->saved_alpha = dst->state.alpha;
    L->saved_blend = dst->state.blend_mode;
    L->clip_x0 = dst->state.clip_x0;
    L->clip_y0 = dst->state.clip_y0;
    L->clip_x1 = dst->state.clip_x1;
    L->clip_y1 = dst->state.clip_y1;
    return layer_h;
}

int64_t arca_raster_blur_layer_end(int64_t layer_h) {
    int slot = -1;
    for (int i = 0; i < ARCA_MAX_BLUR_LAYERS; i++) {
        if (g_blur_layers[i].active && g_blur_layers[i].layer_h == layer_h) { slot = i; break; }
    }
    if (slot < 0) return 0;
    ArcaBlurLayer L = g_blur_layers[slot];
    g_blur_layers[slot].active = 0;

    ArcaPixelBuf *lb = arca_raster_get_buf(layer_h);
    ArcaPixelBuf *dst = arca_raster_get_buf(L.dst_h);
    if (!lb || !dst) {
        if (lb) arca_raster_destroy(layer_h);
        return L.dst_h;
    }

    int lw = lb->width, lh = lb->height;
    size_t bytes = (size_t)lw * (size_t)lh * 4;
    if (ensure_blur_scratch(bytes)) {
        /* Layer pixels are ALREADY premultiplied RGBA (blend_pixel_mode over transparent 0,0,0,0).
         * Multiplying by alpha again would double-premultiply and halve glow brightness! */
        memcpy(g_blur_s0, lb->pixels, bytes);
        gaussian_blur_3pass(g_blur_s0, g_blur_s1, lw, lh, L.sigma / (double)L.ds);

        int dx0 = clamp_i(L.lx0, L.clip_x0, L.clip_x1);
        int dy0 = clamp_i(L.ly0, L.clip_y0, L.clip_y1);
        int dx1 = clamp_i(L.lx1, L.clip_x0, L.clip_x1);
        int dy1 = clamp_i(L.ly1, L.clip_y0, L.clip_y1);
        double inv_ds = 1.0 / (double)L.ds;
        double eff_a = clamp_d(L.saved_alpha, 0.0, 1.0);
        int bm = L.saved_blend;
        const size_t dst_stride = (size_t)dst->width * 4;

        for (int py = dy0; py < dy1; py++) {
            double v = ((double)py + 0.5 - (double)L.ly0) * inv_ds - 0.5;
            uint8_t *drow = dst->pixels + (size_t)py * dst_stride;
            for (int px = dx0; px < dx1; px++) {
                double u = ((double)px + 0.5 - (double)L.lx0) * inv_ds - 0.5;
                int pr, pg, pb, pa;
                sample_bilinear_rgba(g_blur_s0, lw, lh, u, v, &pr, &pg, &pb, &pa);
                if (pa <= 0) continue;
                int r = (pr * 255 + (pa >> 1)) / pa;
                int g = (pg * 255 + (pa >> 1)) / pa;
                int b = (pb * 255 + (pa >> 1)) / pa;
                if (r > 255) r = 255;
                if (g > 255) g = 255;
                if (b > 255) b = 255;
                uint8_t ea = (eff_a >= 0.999) ? (uint8_t)pa : (uint8_t)round((double)pa * eff_a);
                if (ea > 0) blend_pixel_mode(drow + (size_t)px * 4, (uint8_t)r, (uint8_t)g, (uint8_t)b, ea, bm);
            }
        }
    }

    arca_raster_destroy(layer_h);
    return L.dst_h;
}

/* CSS filter / SVG feColorMatrix */
void arca_raster_color_filter(int64_t h, double brightness, double contrast, double saturate, double grayscale, double invert) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b) return;
    size_t n = (size_t)b->width * (size_t)b->height;
    uint8_t *p = b->pixels;
    for (size_t i = 0; i < n; i++, p += 4) {
        if (p[3] == 0) continue;
        double r = p[0] / 255.0, g = p[1] / 255.0, bl = p[2] / 255.0;
        r *= brightness; g *= brightness; bl *= brightness;
        r = (r - 0.5) * contrast + 0.5;
        g = (g - 0.5) * contrast + 0.5;
        bl = (bl - 0.5) * contrast + 0.5;
        double lum = 0.2126 * r + 0.7152 * g + 0.0722 * bl;
        if (saturate != 1.0) {
            r = lum + (r - lum) * saturate;
            g = lum + (g - lum) * saturate;
            bl = lum + (bl - lum) * saturate;
        }
        if (grayscale > 0.0) {
            r = r * (1.0 - grayscale) + lum * grayscale;
            g = g * (1.0 - grayscale) + lum * grayscale;
            bl = bl * (1.0 - grayscale) + lum * grayscale;
        }
        if (invert > 0.0) {
            r = r * (1.0 - invert) + (1.0 - r) * invert;
            g = g * (1.0 - invert) + (1.0 - g) * invert;
            bl = bl * (1.0 - invert) + (1.0 - bl) * invert;
        }
        p[0] = clamp_u8((int)round(r * 255.0));
        p[1] = clamp_u8((int)round(g * 255.0));
        p[2] = clamp_u8((int)round(bl * 255.0));
    }
}

/* Fast film-grain / turbulence overlay (SVG feTurbulence parity) */
void arca_raster_grain(int64_t h, int64_t seed, double intensity) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || intensity <= 0.0) return;
    uint64_t s = (uint64_t)seed * 6364136223846793005ULL + 1442695040888963407ULL;
    int amp = clamp_i((int)round(intensity * 64.0), 1, 64);
    size_t n = (size_t)b->width * (size_t)b->height;
    uint8_t *p = b->pixels;
    for (size_t i = 0; i < n; i++, p += 4) {
        s ^= s << 13; s ^= s >> 7; s ^= s << 17;
        int d = (int)(s & 0xFF) * amp / 128 - amp;
        p[0] = clamp_u8((int)p[0] + d);
        p[1] = clamp_u8((int)p[1] + d);
        p[2] = clamp_u8((int)p[2] + d);
    }
}

/* Buffer-to-buffer blit with bilinear scaling and blend modes */
void arca_raster_blit(int64_t dst_h, int64_t src_h, double dx, double dy, double dw, double dh, double alpha, int64_t blend_mode) {
    ArcaPixelBuf *dst = arca_raster_get_buf(dst_h);
    ArcaPixelBuf *src = arca_raster_get_buf(src_h);
    if (!dst || !src || dw <= 0.0 || dh <= 0.0) return;
    double eff_a = clamp_d(alpha * dst->state.alpha, 0.0, 1.0);
    if (eff_a <= 0.001) return;

    double x0, y0, x1, y1;
    xform_pt(&dst->state, dx, dy, &x0, &y0);
    xform_pt(&dst->state, dx + dw, dy + dh, &x1, &y1);
    if (x0 > x1) { double t = x0; x0 = x1; x1 = t; }
    if (y0 > y1) { double t = y0; y0 = y1; y1 = t; }
    int ix0 = clamp_i((int)round(x0), dst->state.clip_x0, dst->state.clip_x1);
    int iy0 = clamp_i((int)round(y0), dst->state.clip_y0, dst->state.clip_y1);
    int ix1 = clamp_i((int)round(x1), dst->state.clip_x0, dst->state.clip_x1);
    int iy1 = clamp_i((int)round(y1), dst->state.clip_y0, dst->state.clip_y1);
    if (ix0 >= ix1 || iy0 >= iy1) return;

    double sw = x1 - x0, sh = y1 - y0;
    int bm = (int)blend_mode;
    for (int py = iy0; py < iy1; py++) {
        double v = ((double)py + 0.5 - y0) / sh;
        int sy = clamp_i((int)(v * src->height), 0, src->height - 1);
        uint8_t *drow = dst->pixels + (size_t)py * (size_t)dst->width * 4;
        uint8_t *srow = src->pixels + (size_t)sy * (size_t)src->width * 4;
        for (int px = ix0; px < ix1; px++) {
            double u = ((double)px + 0.5 - x0) / sw;
            int sx = clamp_i((int)(u * src->width), 0, src->width - 1);
            uint8_t *sp = srow + (size_t)sx * 4;
            if (sp[3] == 0) continue;
            uint8_t ea = (eff_a >= 0.999) ? sp[3] : (uint8_t)round((double)sp[3] * eff_a);
            blend_pixel_mode(drow + (size_t)px * 4, sp[0], sp[1], sp[2], ea, bm);
        }
    }
}

/* Fast Canvas 2D batch command executor (eliminates per-draw-call FFI overhead!)
 * Format: newline-delimited commands:
 *   F <rgba_hex>   -> fillStyle
 *   S <rgba_hex>   -> strokeStyle
 *   W <width>      -> lineWidth
 *   A <alpha>      -> globalAlpha
 *   R <x> <y> <w> <h> -> fillRect
 *   K <x> <y> <w> <h> -> strokeRect
 *   C <x> <y> <w> <h> -> clearRect (transparent or bg)
 *   B              -> beginPath
 *   M <x> <y>      -> moveTo
 *   L <x> <y>      -> lineTo
 *   Q <cx> <cy> <x> <y> -> quadraticCurveTo
 *   U <c1x> <c1y> <c2x> <c2y> <x> <y> -> bezierCurveTo
 *   O <cx> <cy> <r> <a0> <a1> <ccw> -> arc
 *   Z              -> closePath
 *   P              -> fill path
 *   D              -> stroke path
 *   V              -> save
 *   E              -> restore
 *   T <tx> <ty>    -> translate
 *   G <sx> <sy>    -> scale
 *   H <rad>        -> rotate
 *   X <x> <y> <size> <text> -> fillText
 */
/* Zero-locale inline fast parsers (replaces sscanf/strtod in 60fps canvas command loop) */
static inline int hex_nibble(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static inline int64_t parse_hex_rgba_adv(const char **pp) {
    const char *p = *pp;
    while (*p == ' ') p++;
    if (*p == '#') p++;
    else if (p[0] == '0' && (p[1] == 'x' || p[1] == 'X')) p += 2;
    uint64_t v = 0;
    int digits = 0;
    while (digits < 8) {
        int d = hex_nibble(*p);
        if (d < 0) break;
        v = (v << 4) | (uint64_t)d;
        digits++;
        p++;
    }
    if (digits <= 6) v = (v << 8) | 0xFF;
    *pp = p;
    return (int64_t)v;
}

static inline double fast_f64(const char **pp) {
    const char *p = *pp;
    while (*p == ' ' || *p == '\t') p++;
    int neg = 0;
    if (*p == '-') { neg = 1; p++; }
    else if (*p == '+') { p++; }
    double val = 0.0;
    while ((unsigned)(*p - '0') < 10u) {
        val = val * 10.0 + (double)(*p - '0');
        p++;
    }
    if (*p == '.') {
        p++;
        double frac = 0.0, div = 1.0;
        while ((unsigned)(*p - '0') < 10u) {
            frac = frac * 10.0 + (double)(*p - '0');
            div *= 10.0;
            p++;
        }
        val += frac / div;
    }
    if (*p == 'e' || *p == 'E') {
        /* Rare scientific notation fallback */
        char *end = NULL;
        val = strtod(*pp, &end);
        if (end) { *pp = end; return val; }
    }
    *pp = p;
    return neg ? -val : val;
}

static inline int fast_int(const char **pp) {
    const char *p = *pp;
    while (*p == ' ' || *p == '\t') p++;
    int neg = 0;
    if (*p == '-') { neg = 1; p++; }
    int v = 0;
    while ((unsigned)(*p - '0') < 10u) {
        v = v * 10 + (*p - '0');
        p++;
    }
    *pp = p;
    return neg ? -v : v;
}

static inline void skip_cmd_end(const char **pp) {
    const char *p = *pp;
    while (*p && *p != '\n' && *p != ';') p++;
    *pp = p;
}

void arca_raster_exec_canvas_cmds(int64_t h, const char *cmds, double ox, double oy, double sx, double sy) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || !cmds || !cmds[0]) return;
    arca_raster_save(h);
    arca_raster_translate(h, ox, oy);
    arca_raster_scale(h, sx, sy);

    int64_t fill_rgba = 0xFFFFFFFFLL;
    int64_t stroke_rgba = 0xFFFFFFFFLL;
    double line_w = 1.0;
    double base_alpha = b->state.alpha;

    int has_circle = 0;
    double circ_x = 0, circ_y = 0, circ_r = 0;
    const char *p = cmds;
    while (*p) {
        while (*p == '\n' || *p == '\r' || *p == ' ' || *p == ';') p++;
        if (!*p) break;
        char op = *p++;
        while (*p == ' ') p++;
        if (op == 'F') {
            fill_rgba = parse_hex_rgba_adv(&p);
        } else if (op == 'S') {
            stroke_rgba = parse_hex_rgba_adv(&p);
        } else if (op == 'W') {
            line_w = fast_f64(&p);
        } else if (op == 'A') {
            double a = fast_f64(&p);
            b->state.alpha = clamp_d(base_alpha * a, 0.0, 1.0);
        } else if (op == 'R') {
            double x = fast_f64(&p), y = fast_f64(&p), w = fast_f64(&p), hh = fast_f64(&p);
            arca_raster_fill_rect(h, x, y, w, hh, fill_rgba);
        } else if (op == 'K') {
            double x = fast_f64(&p), y = fast_f64(&p), w = fast_f64(&p), hh = fast_f64(&p);
            arca_raster_stroke_rrect(h, x, y, w, hh, 0.0, line_w, stroke_rgba);
        } else if (op == 'B') {
            has_circle = 0;
            arca_raster_path_begin(h);
        } else if (op == 'M') {
            has_circle = 0;
            double x = fast_f64(&p), y = fast_f64(&p);
            arca_raster_path_move(h, x, y);
        } else if (op == 'L') {
            has_circle = 0;
            double x = fast_f64(&p), y = fast_f64(&p);
            arca_raster_path_line(h, x, y);
        } else if (op == 'Q') {
            has_circle = 0;
            double cx = fast_f64(&p), cy = fast_f64(&p), x = fast_f64(&p), y = fast_f64(&p);
            arca_raster_path_quad(h, cx, cy, x, y);
        } else if (op == 'U') {
            has_circle = 0;
            double c1x = fast_f64(&p), c1y = fast_f64(&p), c2x = fast_f64(&p), c2y = fast_f64(&p);
            double x = fast_f64(&p), y = fast_f64(&p);
            arca_raster_path_cubic(h, c1x, c1y, c2x, c2y, x, y);
        } else if (op == 'O') {
            double cx = fast_f64(&p), cy = fast_f64(&p), r = fast_f64(&p);
            double a0 = fast_f64(&p), a1 = fast_f64(&p);
            int ccw = fast_int(&p);
            if (g_pts_len == 0 && fabs(fabs(a1 - a0) - 2.0 * M_PI) < 0.05) {
                has_circle = 1; circ_x = cx; circ_y = cy; circ_r = r;
            } else {
                has_circle = 0;
                arca_raster_path_arc(h, cx, cy, r, a0, a1, ccw);
            }
        } else if (op == 'Z') {
            if (!has_circle) arca_raster_path_close(h);
        } else if (op == 'P') {
            if (has_circle) arca_raster_fill_circle(h, circ_x, circ_y, circ_r, fill_rgba);
            else arca_raster_path_fill(h, fill_rgba, 0);
        } else if (op == 'D') {
            if (has_circle) arca_raster_stroke_circle(h, circ_x, circ_y, circ_r, line_w, stroke_rgba);
            else if (g_subs_len == 1 && g_subs[0].count == 2 && !g_subs[0].closed) {
                arca_raster_draw_line(h, g_pts[0].x, g_pts[0].y, g_pts[1].x, g_pts[1].y, line_w, stroke_rgba);
            } else {
                arca_raster_path_stroke(h, line_w, stroke_rgba);
            }
        } else if (op == 'V') {
            arca_raster_save(h);
        } else if (op == 'E') {
            arca_raster_restore(h);
        } else if (op == 'T') {
            double tx = fast_f64(&p), ty = fast_f64(&p);
            arca_raster_translate(h, tx, ty);
        } else if (op == 'G') {
            double gsx = fast_f64(&p), gsy = fast_f64(&p);
            arca_raster_scale(h, gsx, gsy);
        } else if (op == 'H') {
            double rad = fast_f64(&p);
            arca_raster_rotate(h, rad);
        } else if (op == 'X') {
            double x = fast_f64(&p), y = fast_f64(&p), sz = fast_f64(&p);
            while (*p == ' ') p++;
            const char *ts = p;
            const char *end = ts;
            while (*end && *end != '\n' && *end != ';') end++;
            size_t tlen = (size_t)(end - ts);
            char txt[512];
            if (tlen >= sizeof(txt)) tlen = sizeof(txt) - 1;
            memcpy(txt, ts, tlen); txt[tlen] = '\0';
            arca_font_draw(h, txt, x, y, "sans-serif", sz, 400, fill_rgba, 0.0, 0.0, 0);
            p = end;
            continue;
        }
        skip_cmd_end(&p);
    }
    arca_raster_restore(h);
}

/* Tile cache & frame hashing (FNV-1a 64-bit) */
int64_t arca_raster_frame_hash(int64_t h) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || !b->pixels) return 0;
    uint64_t hash = 14695981039346656037ULL;
    const uint64_t *q = (const uint64_t *)b->pixels;
    size_t n = ((size_t)b->width * (size_t)b->height * 4) / 8;
    for (size_t i = 0; i < n; i++) {
        hash ^= q[i];
        hash *= 1099511628211ULL;
    }
    return (int64_t)hash;
}

int64_t arca_raster_tile_hash(int64_t h, int64_t tx, int64_t ty, int64_t tw, int64_t th) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || !b->pixels) return 0;
    int x0 = clamp_i((int)tx, 0, b->width);
    int y0 = clamp_i((int)ty, 0, b->height);
    int x1 = clamp_i((int)(tx + tw), 0, b->width);
    int y1 = clamp_i((int)(ty + th), 0, b->height);
    uint64_t hash = 14695981039346656037ULL;
    for (int y = y0; y < y1; y++) {
        const uint32_t *row = (const uint32_t *)(b->pixels + ((size_t)y * (size_t)b->width + (size_t)x0) * 4);
        int cnt = x1 - x0;
        for (int i = 0; i < cnt; i++) {
            hash ^= row[i];
            hash *= 1099511628211ULL;
        }
    }
    return (int64_t)hash;
}

void arca_raster_copy_buf(int64_t dst_h, int64_t src_h) {
    ArcaPixelBuf *d = arca_raster_get_buf(dst_h);
    ArcaPixelBuf *s = arca_raster_get_buf(src_h);
    if (!d || !s || d->width != s->width || d->height != s->height) return;
    memcpy(d->pixels, s->pixels, (size_t)d->width * (size_t)d->height * 4);
}

void arca_raster_copy_tile(int64_t dst_h, int64_t src_h, int64_t tx, int64_t ty, int64_t tw, int64_t th) {
    ArcaPixelBuf *d = arca_raster_get_buf(dst_h);
    ArcaPixelBuf *s = arca_raster_get_buf(src_h);
    if (!d || !s || d->width != s->width || d->height != s->height) return;
    int x0 = clamp_i((int)tx, 0, d->width);
    int y0 = clamp_i((int)ty, 0, d->height);
    int x1 = clamp_i((int)(tx + tw), 0, d->width);
    int y1 = clamp_i((int)(ty + th), 0, d->height);
    size_t row_bytes = (size_t)(x1 - x0) * 4;
    for (int y = y0; y < y1; y++) {
        size_t off = ((size_t)y * (size_t)d->width + (size_t)x0) * 4;
        memcpy(d->pixels + off, s->pixels + off, row_bytes);
    }
}

int64_t arca_raster_pixel_at(int64_t h, int64_t x, int64_t y) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || x < 0 || y < 0 || x >= b->width || y >= b->height) return 0;
    const uint8_t *p = b->pixels + ((size_t)y * (size_t)b->width + (size_t)x) * 4;
    return ((int64_t)p[0] << 24) | ((int64_t)p[1] << 16) | ((int64_t)p[2] << 8) | (int64_t)p[3];
}

void arca_raster_set_pixel(int64_t h, int64_t x, int64_t y, int64_t rgba) {
    ArcaPixelBuf *b = arca_raster_get_buf(h);
    if (!b || x < 0 || y < 0 || x >= b->width || y >= b->height) return;
    uint8_t *p = b->pixels + ((size_t)y * (size_t)b->width + (size_t)x) * 4;
    unpack_rgba(rgba, &p[0], &p[1], &p[2], &p[3]);
}

/* ARM64 NEON BT.709 limited-range RGBA8 -> YUV420p converter
 * Y = (( 47*R + 157*G +  16*B + 128) >> 8) + 16
 * U = ((-26*R -  87*G + 112*B + 128) >> 8) + 128
 * V = ((112*R - 102*G -  10*B + 128) >> 8) + 128
 */
void arca_raster_rgba_to_yuv420(const uint8_t *rgba, int w, int h, uint8_t *yuv_out) {
    int ew = w & ~1, eh = h & ~1;
    uint8_t *Y = yuv_out;
    uint8_t *U = Y + (size_t)ew * (size_t)eh;
    uint8_t *V = U + (size_t)(ew / 2) * (size_t)(eh / 2);

#if ARCA_HAS_NEON
    uint8x8_t cy_r = vdup_n_u8(47), cy_g = vdup_n_u8(157), cy_b = vdup_n_u8(16);
    uint16x8_t c128 = vdupq_n_u16(128);
    uint8x8_t c16 = vdup_n_u8(16);
    for (int y = 0; y < eh; y++) {
        const uint8_t *row = rgba + (size_t)y * (size_t)w * 4;
        uint8_t *yrow = Y + (size_t)y * (size_t)ew;
        int x = 0;
        for (; x + 8 <= ew; x += 8) {
            uint8x8x4_t p = vld4_u8(row + (size_t)x * 4);
            uint16x8_t acc = vmull_u8(p.val[0], cy_r);
            acc = vmlal_u8(acc, p.val[1], cy_g);
            acc = vmlal_u8(acc, p.val[2], cy_b);
            acc = vaddq_u16(acc, c128);
            vst1_u8(yrow + x, vadd_u8(vshrn_n_u16(acc, 8), c16));
        }
        for (; x < ew; x++) {
            const uint8_t *p = row + (size_t)x * 4;
            yrow[x] = (uint8_t)(((47 * p[0] + 157 * p[1] + 16 * p[2] + 128) >> 8) + 16);
        }
    }
#else
    for (int y = 0; y < eh; y++) {
        const uint8_t *row = rgba + (size_t)y * (size_t)w * 4;
        uint8_t *yrow = Y + (size_t)y * (size_t)ew;
        for (int x = 0; x < ew; x++) {
            const uint8_t *p = row + (size_t)x * 4;
            yrow[x] = (uint8_t)(((47 * p[0] + 157 * p[1] + 16 * p[2] + 128) >> 8) + 16);
        }
    }
#endif

#if ARCA_HAS_NEON
    int16x4_t cu_r = vdup_n_s16(-26), cu_g = vdup_n_s16(-87), cu_b = vdup_n_s16(112);
    int16x4_t cv_r = vdup_n_s16(112), cv_g = vdup_n_s16(-102), cv_b = vdup_n_s16(-10);
    int32x4_t c128_32 = vdupq_n_s32(128);
    for (int y = 0; y < eh; y += 2) {
        const uint8_t *r0 = rgba + (size_t)y * (size_t)w * 4;
        const uint8_t *r1 = rgba + (size_t)(y + 1) * (size_t)w * 4;
        uint8_t *urow = U + (size_t)(y / 2) * (size_t)(ew / 2);
        uint8_t *vrow = V + (size_t)(y / 2) * (size_t)(ew / 2);
        int x = 0;
        for (; x + 8 <= ew; x += 8) {
            uint8x8x4_t p0 = vld4_u8(r0 + (size_t)x * 4);
            uint8x8x4_t p1 = vld4_u8(r1 + (size_t)x * 4);
            int16x4_t R = vreinterpret_s16_u16(vrshr_n_u16(vadd_u16(vpaddl_u8(p0.val[0]), vpaddl_u8(p1.val[0])), 2));
            int16x4_t G = vreinterpret_s16_u16(vrshr_n_u16(vadd_u16(vpaddl_u8(p0.val[1]), vpaddl_u8(p1.val[1])), 2));
            int16x4_t B = vreinterpret_s16_u16(vrshr_n_u16(vadd_u16(vpaddl_u8(p0.val[2]), vpaddl_u8(p1.val[2])), 2));

            int32x4_t u32 = vmlal_s16(c128_32, R, cu_r);
            u32 = vmlal_s16(u32, G, cu_g);
            u32 = vmlal_s16(u32, B, cu_b);
            u32 = vaddq_s32(vshrq_n_s32(u32, 8), c128_32);
            uint16x4_t u16 = vqmovun_s32(u32);
            uint8x8_t u8 = vqmovn_u16(vcombine_u16(u16, u16));
            uint32_t uv_packed;
            vst1_lane_u32(&uv_packed, vreinterpret_u32_u8(u8), 0);
            memcpy(urow + (x >> 1), &uv_packed, 4);

            int32x4_t v32 = vmlal_s16(c128_32, R, cv_r);
            v32 = vmlal_s16(v32, G, cv_g);
            v32 = vmlal_s16(v32, B, cv_b);
            v32 = vaddq_s32(vshrq_n_s32(v32, 8), c128_32);
            uint16x4_t v16 = vqmovun_s32(v32);
            uint8x8_t v8 = vqmovn_u16(vcombine_u16(v16, v16));
            vst1_lane_u32(&uv_packed, vreinterpret_u32_u8(v8), 0);
            memcpy(vrow + (x >> 1), &uv_packed, 4);
        }
        for (; x < ew; x += 2) {
            const uint8_t *p00 = r0 + (size_t)x * 4, *p01 = p00 + 4;
            const uint8_t *p10 = r1 + (size_t)x * 4, *p11 = p10 + 4;
            int R = (p00[0] + p01[0] + p10[0] + p11[0] + 2) >> 2;
            int G = (p00[1] + p01[1] + p10[1] + p11[1] + 2) >> 2;
            int B = (p00[2] + p01[2] + p10[2] + p11[2] + 2) >> 2;
            urow[x >> 1] = clamp_u8(((-26 * R - 87 * G + 112 * B + 128) >> 8) + 128);
            vrow[x >> 1] = clamp_u8(((112 * R - 102 * G - 10 * B + 128) >> 8) + 128);
        }
    }
#else
    for (int y = 0; y < eh; y += 2) {
        const uint8_t *r0 = rgba + (size_t)y * (size_t)w * 4;
        const uint8_t *r1 = rgba + (size_t)(y + 1) * (size_t)w * 4;
        uint8_t *urow = U + (size_t)(y / 2) * (size_t)(ew / 2);
        uint8_t *vrow = V + (size_t)(y / 2) * (size_t)(ew / 2);
        for (int x = 0; x < ew; x += 2) {
            const uint8_t *p00 = r0 + (size_t)x * 4, *p01 = p00 + 4;
            const uint8_t *p10 = r1 + (size_t)x * 4, *p11 = p10 + 4;
            int R = (p00[0] + p01[0] + p10[0] + p11[0] + 2) >> 2;
            int G = (p00[1] + p01[1] + p10[1] + p11[1] + 2) >> 2;
            int B = (p00[2] + p01[2] + p10[2] + p11[2] + 2) >> 2;
            urow[x >> 1] = clamp_u8(((-26 * R - 87 * G + 112 * B + 128) >> 8) + 128);
            vrow[x >> 1] = clamp_u8(((112 * R - 102 * G - 10 * B + 128) >> 8) + 128);
        }
    }
#endif
}
