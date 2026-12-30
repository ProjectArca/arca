/* Binary frame buffer, big/little-endian codecs & IoT CRCs for `std/bytes`. */
#include <ctype.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "arca_runtime.h"

typedef struct {
    uint8_t* data;
    size_t len;
    size_t cap;
    size_t pos;
    int32_t err;
} ArcaByteBuf;

static int buf_reserve(ArcaByteBuf* b, size_t add) {
    if (!b) return 0;
    if (add > SIZE_MAX - b->len) return 0;
    size_t need = b->len + add;
    if (need <= b->cap) return 1;
    size_t ncap = b->cap == 0 ? 64 : b->cap;
    while (ncap < need) {
        if (ncap > SIZE_MAX / 2) { ncap = need; break; }
        ncap *= 2;
    }
    uint8_t* nd = (uint8_t*)realloc(b->data, ncap);
    if (!nd) return 0;
    b->data = nd;
    b->cap = ncap;
    return 1;
}

int64_t arca_bytes_new(void) {
    ArcaByteBuf* b = (ArcaByteBuf*)calloc(1, sizeof(ArcaByteBuf));
    return (int64_t)(intptr_t)b;
}

int64_t arca_bytes_from_str(const char* s) {
    ArcaByteBuf* b = (ArcaByteBuf*)calloc(1, sizeof(ArcaByteBuf));
    if (!b) return 0;
    if (s && s[0]) {
        size_t n = strlen(s);
        if (!buf_reserve(b, n)) { free(b); return 0; }
        memcpy(b->data, s, n);
        b->len = n;
    }
    return (int64_t)(intptr_t)b;
}

static int hex_nibble(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

int64_t arca_bytes_from_hex(const char* hex) {
    if (!hex) return 0;
    size_t n = strlen(hex);
    if (n % 2 != 0) return 0;
    ArcaByteBuf* b = (ArcaByteBuf*)calloc(1, sizeof(ArcaByteBuf));
    if (!b) return 0;
    if (n > 0 && !buf_reserve(b, n / 2)) { free(b); return 0; }
    for (size_t i = 0; i < n; i += 2) {
        int hi = hex_nibble(hex[i]);
        int lo = hex_nibble(hex[i + 1]);
        if (hi < 0 || lo < 0) { free(b->data); free(b); return 0; }
        b->data[b->len++] = (uint8_t)((hi << 4) | lo);
    }
    return (int64_t)(intptr_t)b;
}

void arca_bytes_free(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b) return;
    free(b->data);
    free(b);
}

int64_t arca_bytes_len(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    return b ? (int64_t)b->len : 0;
}

int64_t arca_bytes_pos(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    return b ? (int64_t)b->pos : 0;
}

void arca_bytes_seek(int64_t h, int64_t pos) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b) return;
    b->pos = (pos < 0) ? 0 : ((size_t)pos > b->len ? b->len : (size_t)pos);
    b->err = 0;
}

int32_t arca_bytes_had_err(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    return b ? b->err : 1;
}

int32_t arca_bytes_at(int64_t h, int64_t idx) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || idx < 0 || (size_t)idx >= b->len) return -1;
    return (int32_t)b->data[idx];
}

void arca_bytes_write_u8(int64_t h, int32_t v) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !buf_reserve(b, 1)) return;
    b->data[b->len++] = (uint8_t)(v & 0xFF);
}

void arca_bytes_write_u16_be(int64_t h, int32_t v) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !buf_reserve(b, 2)) return;
    uint16_t u = (uint16_t)v;
    b->data[b->len++] = (uint8_t)(u >> 8);
    b->data[b->len++] = (uint8_t)(u & 0xFF);
}

void arca_bytes_write_u16_le(int64_t h, int32_t v) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !buf_reserve(b, 2)) return;
    uint16_t u = (uint16_t)v;
    b->data[b->len++] = (uint8_t)(u & 0xFF);
    b->data[b->len++] = (uint8_t)(u >> 8);
}

void arca_bytes_write_u32_be(int64_t h, int64_t v) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !buf_reserve(b, 4)) return;
    uint32_t u = (uint32_t)v;
    b->data[b->len++] = (uint8_t)(u >> 24);
    b->data[b->len++] = (uint8_t)((u >> 16) & 0xFF);
    b->data[b->len++] = (uint8_t)((u >> 8) & 0xFF);
    b->data[b->len++] = (uint8_t)(u & 0xFF);
}

void arca_bytes_write_f32_le(int64_t h, double dv) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !buf_reserve(b, 4)) return;
    float fv = (float)dv;
    uint32_t u = 0;
    memcpy(&u, &fv, 4);
    b->data[b->len++] = (uint8_t)(u & 0xFF);
    b->data[b->len++] = (uint8_t)((u >> 8) & 0xFF);
    b->data[b->len++] = (uint8_t)((u >> 16) & 0xFF);
    b->data[b->len++] = (uint8_t)(u >> 24);
}

void arca_bytes_write_f64_be(int64_t h, double dv) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !buf_reserve(b, 8)) return;
    uint64_t u = 0;
    memcpy(&u, &dv, 8);
    for (int i = 7; i >= 0; i--) b->data[b->len++] = (uint8_t)((u >> (i * 8)) & 0xFF);
}

void arca_bytes_write_str(int64_t h, const char* s) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !s || !s[0]) return;
    size_t n = strlen(s);
    if (!buf_reserve(b, n)) return;
    memcpy(b->data + b->len, s, n);
    b->len += n;
}

void arca_bytes_append(int64_t dst_h, int64_t src_h) {
    ArcaByteBuf* d = (ArcaByteBuf*)(intptr_t)dst_h;
    ArcaByteBuf* s = (ArcaByteBuf*)(intptr_t)src_h;
    if (!d || !s || s->len == 0) return;
    if (!buf_reserve(d, s->len)) return;
    memcpy(d->data + d->len, s->data, s->len);
    d->len += s->len;
}

int32_t arca_bytes_read_u8(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || b->pos + 1 > b->len) { if (b) b->err = 1; return 0; }
    b->err = 0;
    return (int32_t)b->data[b->pos++];
}

uint16_t arca_bytes_read_u16_be(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || b->pos + 2 > b->len) { if (b) b->err = 1; return 0; }
    b->err = 0;
    uint16_t v = (uint16_t)(((uint16_t)b->data[b->pos] << 8) | b->data[b->pos + 1]);
    b->pos += 2;
    return v;
}

uint16_t arca_bytes_read_u16_le(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || b->pos + 2 > b->len) { if (b) b->err = 1; return 0; }
    b->err = 0;
    uint16_t v = (uint16_t)((uint16_t)b->data[b->pos] | ((uint16_t)b->data[b->pos + 1] << 8));
    b->pos += 2;
    return v;
}

uint32_t arca_bytes_read_u32_be(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || b->pos + 4 > b->len) { if (b) b->err = 1; return 0; }
    b->err = 0;
    uint32_t v = ((uint32_t)b->data[b->pos] << 24) | ((uint32_t)b->data[b->pos + 1] << 16)
               | ((uint32_t)b->data[b->pos + 2] << 8) | (uint32_t)b->data[b->pos + 3];
    b->pos += 4;
    return v;
}

double arca_bytes_read_f32_le(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || b->pos + 4 > b->len) { if (b) b->err = 1; return 0.0; }
    b->err = 0;
    uint32_t u = (uint32_t)b->data[b->pos] | ((uint32_t)b->data[b->pos + 1] << 8)
               | ((uint32_t)b->data[b->pos + 2] << 16) | ((uint32_t)b->data[b->pos + 3] << 24);
    b->pos += 4;
    float fv = 0.0f;
    memcpy(&fv, &u, 4);
    return (double)fv;
}

double arca_bytes_read_f64_be(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || b->pos + 8 > b->len) { if (b) b->err = 1; return 0.0; }
    b->err = 0;
    uint64_t u = 0;
    for (int i = 0; i < 8; i++) u = (u << 8) | (uint64_t)b->data[b->pos + i];
    b->pos += 8;
    double dv = 0.0;
    memcpy(&dv, &u, 8);
    return dv;
}

const char* arca_bytes_read_str(int64_t h, int64_t n) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || n < 0 || (size_t)n > b->len - b->pos) {
        if (b) b->err = 1;
        return "";
    }
    b->err = 0;
    char* out = (char*)malloc((size_t)n + 1);
    if (!out) return "";
    if (n > 0) memcpy(out, b->data + b->pos, (size_t)n);
    out[n] = '\0';
    b->pos += (size_t)n;
    return out;
}

int64_t arca_bytes_slice(int64_t h, int64_t start, int64_t end) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    ArcaByteBuf* s = (ArcaByteBuf*)calloc(1, sizeof(ArcaByteBuf));
    if (!s || !b) return (int64_t)(intptr_t)s;
    size_t st = (start < 0) ? 0 : ((size_t)start > b->len ? b->len : (size_t)start);
    size_t en = (end < 0) ? 0 : ((size_t)end > b->len ? b->len : (size_t)end);
    if (en > st && buf_reserve(s, en - st)) {
        memcpy(s->data, b->data + st, en - st);
        s->len = en - st;
    }
    return (int64_t)(intptr_t)s;
}

const char* arca_bytes_to_hex(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || b->len == 0) return "";
    static const char H[] = "0123456789abcdef";
    char* out = (char*)malloc(b->len * 2 + 1);
    if (!out) return "";
    for (size_t i = 0; i < b->len; i++) {
        out[i * 2] = H[(b->data[i] >> 4) & 0xF];
        out[i * 2 + 1] = H[b->data[i] & 0xF];
    }
    out[b->len * 2] = '\0';
    return out;
}

const char* arca_bytes_to_str(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || b->len == 0) return "";
    char* out = (char*)malloc(b->len + 1);
    if (!out) return "";
    memcpy(out, b->data, b->len);
    out[b->len] = '\0';
    return out;
}

uint16_t arca_crc16_modbus(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    uint16_t crc = 0xFFFFu;
    if (!b) return crc;
    for (size_t i = 0; i < b->len; i++) {
        crc ^= (uint16_t)b->data[i];
        for (int bit = 0; bit < 8; bit++) {
            crc = (crc & 1u) ? (uint16_t)((crc >> 1) ^ 0xA001u) : (uint16_t)(crc >> 1);
        }
    }
    return crc;
}

uint32_t arca_crc32_ieee(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    uint32_t crc = 0xFFFFFFFFu;
    if (!b) return crc ^ 0xFFFFFFFFu;
    for (size_t i = 0; i < b->len; i++) {
        crc ^= (uint32_t)b->data[i];
        for (int bit = 0; bit < 8; bit++) {
            crc = (crc & 1u) ? ((crc >> 1) ^ 0xEDB88320u) : (crc >> 1);
        }
    }
    return crc ^ 0xFFFFFFFFu;
}

/* ─── High-performance RGBA8 Pixel & Buffer Operations (Studio Paint) ─── */

int64_t arca_bytes_alloc_zero(int64_t n) {
    if (n < 0) n = 0;
    ArcaByteBuf* b = (ArcaByteBuf*)calloc(1, sizeof(ArcaByteBuf));
    if (!b) return 0;
    if (n > 0) {
        b->data = (uint8_t*)calloc((size_t)n, 1);
        if (!b->data) { free(b); return 0; }
        b->len = (size_t)n;
        b->cap = (size_t)n;
    }
    return (int64_t)(intptr_t)b;
}

int64_t arca_bytes_raw_ptr(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !b->data) return 0;
    return (int64_t)(intptr_t)b->data;
}

int64_t arca_bytes_clone(int64_t h) {
    ArcaByteBuf* s = (ArcaByteBuf*)(intptr_t)h;
    ArcaByteBuf* d = (ArcaByteBuf*)calloc(1, sizeof(ArcaByteBuf));
    if (!d) return 0;
    if (s && s->len > 0 && s->data) {
        d->data = (uint8_t*)malloc(s->len);
        if (!d->data) { free(d); return 0; }
        memcpy(d->data, s->data, s->len);
        d->len = s->len;
        d->cap = s->len;
    }
    return (int64_t)(intptr_t)d;
}

void arca_bytes_copy_from(int64_t dst_h, int64_t src_h) {
    ArcaByteBuf* d = (ArcaByteBuf*)(intptr_t)dst_h;
    ArcaByteBuf* s = (ArcaByteBuf*)(intptr_t)src_h;
    if (!d || !s) return;
    if (s->len == 0) { d->len = 0; return; }
    if (d->cap < s->len) {
        uint8_t* nd = (uint8_t*)realloc(d->data, s->len);
        if (!nd) return;
        d->data = nd;
        d->cap = s->len;
    }
    memcpy(d->data, s->data, s->len);
    d->len = s->len;
}

void arca_bytes_set_u8(int64_t h, int64_t idx, int32_t v) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || idx < 0 || (size_t)idx >= b->len) return;
    b->data[idx] = (uint8_t)(v & 0xFF);
}

void arca_bytes_fill_rgba(int64_t h, int64_t w, int64_t hh, int64_t rgba) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !b->data || w <= 0 || hh <= 0) return;
    size_t px = (size_t)w * (size_t)hh;
    if (px * 4 > b->len) px = b->len / 4;
    uint8_t r = (uint8_t)((rgba >> 24) & 0xFF);
    uint8_t g = (uint8_t)((rgba >> 16) & 0xFF);
    uint8_t bl = (uint8_t)((rgba >> 8) & 0xFF);
    uint8_t a = (uint8_t)(rgba & 0xFF);
    uint8_t* p = b->data;
    for (size_t i = 0; i < px; i++) {
        p[0] = r; p[1] = g; p[2] = bl; p[3] = a;
        p += 4;
    }
}

void arca_bytes_stamp_circle(int64_t h, int64_t w, int64_t hh, double cx, double cy,
                             double radius, int64_t rgba, double hardness, int64_t mode) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !b->data || w <= 0 || hh <= 0 || radius <= 0.1) return;
    if ((size_t)w * (size_t)hh * 4 > b->len) return;
    if (hardness < 0.0) hardness = 0.0;
    if (hardness > 1.0) hardness = 1.0;

    float sr = (float)((rgba >> 24) & 0xFF) / 255.0f;
    float sg = (float)((rgba >> 16) & 0xFF) / 255.0f;
    float sb = (float)((rgba >> 8) & 0xFF) / 255.0f;
    float sa_base = (float)(rgba & 0xFF) / 255.0f;
    if (mode == 2) sa_base *= 0.25f; // airbrush soft buildup

    int64_t x0 = (int64_t)floor(cx - radius - 1.0);
    int64_t y0 = (int64_t)floor(cy - radius - 1.0);
    int64_t x1 = (int64_t)ceil(cx + radius + 1.0);
    int64_t y1 = (int64_t)ceil(cy + radius + 1.0);
    if (x0 < 0) x0 = 0;
    if (y0 < 0) y0 = 0;
    if (x1 >= w) x1 = w - 1;
    if (y1 >= hh) y1 = hh - 1;

    double r2 = radius * radius;
    double inner_r = radius * hardness;
    double feather = radius - inner_r;
    if (feather < 0.5) feather = 0.5;

    for (int64_t py = y0; py <= y1; py++) {
        double dy = ((double)py + 0.5) - cy;
        double dy2 = dy * dy;
        uint8_t* row = b->data + (size_t)py * (size_t)w * 4;
        for (int64_t px = x0; px <= x1; px++) {
            double dx = ((double)px + 0.5) - cx;
            double d2 = dx * dx + dy2;
            if (d2 > r2) continue;
            double dist = sqrt(d2);
            float cov = 1.0f;
            if (mode == 2) {
                float t = (float)(1.0 - dist / radius);
                cov = t * t;
            } else if (dist > inner_r) {
                cov = (float)(1.0 - (dist - inner_r) / feather);
                if (cov < 0.0f) cov = 0.0f;
                if (cov > 1.0f) cov = 1.0f;
            }
            float a = sa_base * cov;
            if (a <= 0.001f) continue;

            uint8_t* p = row + (size_t)px * 4;
            if (mode == 1) {
                // Eraser: reduce alpha proportionally
                float da = (float)p[3] / 255.0f;
                float na = da * (1.0f - a);
                p[3] = (uint8_t)(na * 255.0f + 0.5f);
                if (p[3] == 0) { p[0] = 0; p[1] = 0; p[2] = 0; }
            } else {
                // Straight-alpha Porter-Duff Source-Over
                float dr = (float)p[0] / 255.0f;
                float dg = (float)p[1] / 255.0f;
                float db = (float)p[2] / 255.0f;
                float da = (float)p[3] / 255.0f;
                float oa = a + da * (1.0f - a);
                if (oa > 0.0001f) {
                    float nr = (sr * a + dr * da * (1.0f - a)) / oa;
                    float ng = (sg * a + dg * da * (1.0f - a)) / oa;
                    float nb = (sb * a + db * da * (1.0f - a)) / oa;
                    p[0] = (uint8_t)(nr * 255.0f + 0.5f);
                    p[1] = (uint8_t)(ng * 255.0f + 0.5f);
                    p[2] = (uint8_t)(nb * 255.0f + 0.5f);
                    p[3] = (uint8_t)(oa * 255.0f + 0.5f);
                }
            }
        }
    }
}

void arca_bytes_flood_fill(int64_t h, int64_t w, int64_t hh, int64_t sx, int64_t sy,
                           int64_t rgba, int64_t tol) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !b->data || w <= 0 || hh <= 0) return;
    if (sx < 0 || sy < 0 || sx >= w || sy >= hh) return;
    size_t total = (size_t)w * (size_t)hh;
    if (total * 4 > b->len || total > 16777216) return;

    uint8_t nr = (uint8_t)((rgba >> 24) & 0xFF);
    uint8_t ng = (uint8_t)((rgba >> 16) & 0xFF);
    uint8_t nb = (uint8_t)((rgba >> 8) & 0xFF);
    uint8_t na = (uint8_t)(rgba & 0xFF);

    size_t start_idx = (size_t)sy * (size_t)w + (size_t)sx;
    uint8_t* sp = b->data + start_idx * 4;
    int tr = sp[0], tg = sp[1], tb = sp[2], ta = sp[3];
    if (tr == nr && tg == ng && tb == nb && ta == na) return;
    if (tol < 0) tol = 0;

    uint8_t* visited = (uint8_t*)calloc(total, 1);
    int32_t* stack = (int32_t*)malloc(total * sizeof(int32_t));
    if (!visited || !stack) { free(visited); free(stack); return; }

    size_t top = 0;
    stack[top++] = (int32_t)start_idx;
    visited[start_idx] = 1;

    while (top > 0) {
        int32_t idx = stack[--top];
        uint8_t* p = b->data + (size_t)idx * 4;
        int dr = abs((int)p[0] - tr);
        int dg = abs((int)p[1] - tg);
        int db = abs((int)p[2] - tb);
        int da = abs((int)p[3] - ta);
        if (dr > tol || dg > tol || db > tol || da > tol) continue;

        p[0] = nr; p[1] = ng; p[2] = nb; p[3] = na;
        int64_t x = idx % w;
        int64_t y = idx / w;
        if (x > 0) {
            int32_t n = idx - 1;
            if (!visited[n]) { visited[n] = 1; stack[top++] = n; }
        }
        if (x + 1 < w) {
            int32_t n = idx + 1;
            if (!visited[n]) { visited[n] = 1; stack[top++] = n; }
        }
        if (y > 0) {
            int32_t n = idx - (int32_t)w;
            if (!visited[n]) { visited[n] = 1; stack[top++] = n; }
        }
        if (y + 1 < hh) {
            int32_t n = idx + (int32_t)w;
            if (!visited[n]) { visited[n] = 1; stack[top++] = n; }
        }
    }
    free(visited);
    free(stack);
}

int64_t arca_bytes_get_pixel_rgba(int64_t h, int64_t w, int64_t hh, int64_t x, int64_t y) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !b->data || w <= 0 || hh <= 0 || x < 0 || y < 0 || x >= w || y >= hh) return 0;
    size_t off = ((size_t)y * (size_t)w + (size_t)x) * 4;
    if (off + 4 > b->len) return 0;
    const uint8_t* p = b->data + off;
    return ((int64_t)p[0] << 24) | ((int64_t)p[1] << 16) | ((int64_t)p[2] << 8) | (int64_t)p[3];
}

void arca_bytes_blend_layer(int64_t dst_h, int64_t src_h, int64_t w, int64_t hh,
                            double opacity, int64_t blend_mode) {
    ArcaByteBuf* d = (ArcaByteBuf*)(intptr_t)dst_h;
    ArcaByteBuf* s = (ArcaByteBuf*)(intptr_t)src_h;
    if (!d || !s || !d->data || !s->data || w <= 0 || hh <= 0) return;
    if (opacity <= 0.001) return;
    if (opacity > 1.0) opacity = 1.0;
    size_t px = (size_t)w * (size_t)hh;
    if (px * 4 > d->len || px * 4 > s->len) return;
    float op = (float)opacity;
    uint8_t* dp = d->data;
    const uint8_t* sp = s->data;
    for (size_t i = 0; i < px; i++) {
        uint8_t sa_u8 = sp[3];
        if (sa_u8 > 0) {
            float sa = ((float)sa_u8 / 255.0f) * op;
            float sr = (float)sp[0] / 255.0f;
            float sg = (float)sp[1] / 255.0f;
            float sb = (float)sp[2] / 255.0f;
            float dr = (float)dp[0] / 255.0f;
            float dg = (float)dp[1] / 255.0f;
            float db = (float)dp[2] / 255.0f;
            float da = (float)dp[3] / 255.0f;
            if (blend_mode == 1) { // multiply
                sr = sr * dr; sg = sg * dg; sb = sb * db;
            } else if (blend_mode == 2) { // screen
                sr = 1.0f - (1.0f - sr) * (1.0f - dr);
                sg = 1.0f - (1.0f - sg) * (1.0f - dg);
                sb = 1.0f - (1.0f - sb) * (1.0f - db);
            }
            float oa = sa + da * (1.0f - sa);
            if (oa > 0.0001f) {
                float nr = (sr * sa + dr * da * (1.0f - sa)) / oa;
                float ng = (sg * sa + dg * da * (1.0f - sa)) / oa;
                float nb = (sb * sa + db * da * (1.0f - sa)) / oa;
                dp[0] = (uint8_t)(nr * 255.0f + 0.5f);
                dp[1] = (uint8_t)(ng * 255.0f + 0.5f);
                dp[2] = (uint8_t)(nb * 255.0f + 0.5f);
                dp[3] = (uint8_t)(oa * 255.0f + 0.5f);
            }
        }
        dp += 4;
        sp += 4;
    }
}

void arca_bytes_clear(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b) return;
    b->len = 0;
    b->pos = 0;
    b->err = 0;
}

int32_t arca_bytes_is_empty(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    return (!b || b->len == 0) ? 1 : 0;
}

int64_t arca_bytes_cap(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    return b ? (int64_t)b->cap : 0;
}

int32_t arca_bytes_reserve(int64_t h, int64_t extra) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || extra < 0) return 0;
    return buf_reserve(b, (size_t)extra) ? 1 : 0;
}

void arca_bytes_write_u32_le(int64_t h, int64_t v) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !buf_reserve(b, 4)) return;
    uint32_t u = (uint32_t)v;
    b->data[b->len++] = (uint8_t)(u & 0xFF);
    b->data[b->len++] = (uint8_t)((u >> 8) & 0xFF);
    b->data[b->len++] = (uint8_t)((u >> 16) & 0xFF);
    b->data[b->len++] = (uint8_t)((u >> 24) & 0xFF);
}

uint32_t arca_bytes_read_u32_le(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || b->pos + 4 > b->len) { if (b) b->err = 1; return 0; }
    uint32_t u = (uint32_t)b->data[b->pos]
        | ((uint32_t)b->data[b->pos + 1] << 8)
        | ((uint32_t)b->data[b->pos + 2] << 16)
        | ((uint32_t)b->data[b->pos + 3] << 24);
    b->pos += 4;
    return u;
}

void arca_bytes_write_i64_le(int64_t h, int64_t v) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !buf_reserve(b, 8)) return;
    uint64_t u = (uint64_t)v;
    for (int i = 0; i < 8; i++) b->data[b->len++] = (uint8_t)((u >> (i * 8)) & 0xFF);
}

int64_t arca_bytes_read_i64_le(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || b->pos + 8 > b->len) { if (b) b->err = 1; return 0; }
    uint64_t u = 0;
    for (int i = 0; i < 8; i++) u |= ((uint64_t)b->data[b->pos + (size_t)i]) << (i * 8);
    b->pos += 8;
    return (int64_t)u;
}

void arca_bytes_write_i64_be(int64_t h, int64_t v) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !buf_reserve(b, 8)) return;
    uint64_t u = (uint64_t)v;
    for (int i = 7; i >= 0; i--) b->data[b->len++] = (uint8_t)((u >> (i * 8)) & 0xFF);
}

int64_t arca_bytes_read_i64_be(int64_t h) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || b->pos + 8 > b->len) { if (b) b->err = 1; return 0; }
    uint64_t u = 0;
    for (int i = 0; i < 8; i++) u = (u << 8) | (uint64_t)b->data[b->pos + (size_t)i];
    b->pos += 8;
    return (int64_t)u;
}

int64_t arca_bytes_find(int64_t h, int64_t start, const char* needle) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b || !needle) return -1;
    size_t nlen = strlen(needle);
    if (start < 0 || (size_t)start > b->len) return -1;
    if (nlen == 0) return start;
    if (nlen > b->len - (size_t)start) return -1;
    const uint8_t* hay = b->data + (size_t)start;
    size_t hlen = b->len - (size_t)start;
    for (size_t i = 0; i + nlen <= hlen; i++) {
        if (hay[i] == (uint8_t)needle[0] && memcmp(hay + i, needle, nlen) == 0) {
            return start + (int64_t)i;
        }
    }
    return -1;
}

const char* arca_bytes_slice_str(int64_t h, int64_t start, int64_t end) {
    ArcaByteBuf* b = (ArcaByteBuf*)(intptr_t)h;
    if (!b) return "";
    if (start < 0) start = 0;
    if (end < 0) end = 0;
    if ((size_t)start > b->len) start = (int64_t)b->len;
    if ((size_t)end > b->len) end = (int64_t)b->len;
    if (end <= start) return "";
    size_t n = (size_t)(end - start);
    char* out = (char*)arca_scratch_alloc(n + 1);
    if (!out) return "";
    memcpy(out, b->data + (size_t)start, n);
    out[n] = '\0';
    return out;
}
