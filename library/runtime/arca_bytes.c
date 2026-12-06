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
