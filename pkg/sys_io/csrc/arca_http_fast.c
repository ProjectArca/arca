/* Zero-allocation, zero-leak HTTP/1.1 hot-path parser, RFC 3629 path validator,
 * response head parser, and sanitized upstream request builder for `pkg/sys_io`.
 * Uses fixed per-slot tables (256 concurrent clients) so RSS stays flat across
 * millions of requests with zero heap fragmentation.
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif

#include <ctype.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern int64_t arca_sys_buf_len(int64_t h);
extern const uint8_t *arca_sys_buf_data(int64_t h);
extern int64_t arca_sys_buf_append_bytes(int64_t h, const uint8_t *src, int64_t len);
extern void arca_sys_buf_clear(int64_t h);

#define AH_MAX_SLOTS 256
#define AH_MAX_REQ_HEAD 16384
#define AH_MAX_REQ_FIELDS 128
#define AH_MAX_UPLOAD_BODY 1048576
#define AH_MAX_RESP_HEAD 65536

typedef struct {
    int32_t status;       /* 0=need_more, 1=ok, 2=bad, 3=too_large */
    int64_t head_len;
    int32_t is_http10;
    int32_t keep_alive;
    int32_t is_chunked;
    int64_t content_length;
    int32_t accept_gzip;
    int32_t has_private_hdr;
    int32_t has_no_cache;
    char method[16];
    char target[4096];
    char raw_path[4096];
    char query[2048];
    char fwd_hdrs[AH_MAX_REQ_HEAD];
    size_t fwd_hdrs_len;
    char accept_hdr[512];
    char if_none_match[512];
    char if_match[512];
    char range_hdr[256];
    char if_range[256];
} AhReq;

typedef struct {
    int32_t status; /* 0=need_more, 1=ok, 2=bad */
    int64_t head_len;
    int32_t http_status;
    int32_t is_chunked;
    int64_t content_length;
    int32_t close_upstream;
} AhReply;

static AhReq g_ah_reqs[AH_MAX_SLOTS];
static AhReply g_ah_reps[AH_MAX_SLOTS];
static char g_ah_norm_path[8192];

static int ah_hex_val(uint8_t c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    return -1;
}

static int ah_ci_eq(const char *a, size_t alen, const char *lit) {
    size_t llen = strlen(lit);
    if (alen != llen) return 0;
    for (size_t i = 0; i < alen; i++) {
        if (tolower((unsigned char)a[i]) != tolower((unsigned char)lit[i])) return 0;
    }
    return 1;
}

static int ah_ci_starts_with(const char *a, size_t alen, const char *prefix) {
    size_t plen = strlen(prefix);
    if (plen == 0 || alen < plen) return 0;
    for (size_t i = 0; i < plen; i++) {
        if (tolower((unsigned char)a[i]) != tolower((unsigned char)prefix[i])) return 0;
    }
    return 1;
}

static int ah_ci_contains(const char *a, size_t alen, const char *needle) {
    size_t nlen = strlen(needle);
    if (nlen == 0) return 1;
    if (alen < nlen) return 0;
    for (size_t i = 0; i + nlen <= alen; i++) {
        size_t j = 0;
        while (j < nlen && tolower((unsigned char)a[i + j]) == tolower((unsigned char)needle[j])) j++;
        if (j == nlen) return 1;
    }
    return 0;
}

static int ah_parse_digits_i64(const char *s, size_t n, int64_t *out) {
    if (n == 0 || n > 18) return 0;
    int64_t v = 0;
    for (size_t i = 0; i < n; i++) {
        if (s[i] < '0' || s[i] > '9') return 0;
        v = v * 10 + (s[i] - '0');
    }
    *out = v;
    return 1;
}

static int ah_is_valid_utf8_no_ctrl(const uint8_t *b, size_t n) {
    size_t i = 0;
    while (i < n) {
        uint8_t c0 = b[i];
        if (c0 < 32 || c0 == 127 || c0 == 92) return 0;
        if (c0 < 128) {
            i += 1;
        } else if (c0 >= 194 && c0 <= 223) {
            if (i + 1 >= n || (b[i + 1] & 192) != 128) return 0;
            i += 2;
        } else if (c0 >= 224 && c0 <= 239) {
            if (i + 2 >= n || (b[i + 1] & 192) != 128 || (b[i + 2] & 192) != 128) return 0;
            if (c0 == 224 && b[i + 1] < 160) return 0;
            if (c0 == 237 && b[i + 1] >= 160) return 0;
            i += 3;
        } else if (c0 >= 240 && c0 <= 244) {
            if (i + 3 >= n || (b[i + 1] & 192) != 128 || (b[i + 2] & 192) != 128 || (b[i + 3] & 192) != 128) return 0;
            if (c0 == 240 && b[i + 1] < 144) return 0;
            if (c0 == 244 && b[i + 1] > 143) return 0;
            i += 4;
        } else {
            return 0;
        }
    }
    return 1;
}

static void ah_copy_clamp(char *dst, size_t dsz, const char *src, size_t n) {
    if (n >= dsz) n = dsz - 1;
    if (n > 0) memcpy(dst, src, n);
    dst[n] = '\0';
}

/* Validate and normalize a percent-encoded request path per RFC 3629 (rejects dot segments,
 * control bytes, backslashes, double slashes, and invalid UTF-8). Returns "" on rejection. */
const char *arca_http_fast_validate_path(const char *raw_path) {
    if (!raw_path || raw_path[0] != '/') return "";
    size_t n = strlen(raw_path);
    if (n == 0 || n >= sizeof(g_ah_norm_path) - 1) return "";
    int prev_slash = 0;
    for (size_t i = 0; i < n; i++) {
        uint8_t ch = (uint8_t)raw_path[i];
        if (ch < 32 || ch == 127 || ch == '#' || ch == '\\') return "";
        if (ch == '/') {
            if (prev_slash) return "";
            prev_slash = 1;
        } else {
            prev_slash = 0;
        }
    }
    size_t end = (n > 1 && raw_path[n - 1] == '/') ? n - 1 : n;
    if (end == 1) {
        g_ah_norm_path[0] = '/';
        g_ah_norm_path[1] = '\0';
        return g_ah_norm_path;
    }

    size_t out_pos = 0;
    size_t pos = 1;
    uint8_t seg[4096];
    while (pos <= end) {
        size_t seg_end = pos;
        while (seg_end < end && raw_path[seg_end] != '/') seg_end++;
        size_t seg_len = 0;
        size_t j = pos;
        while (j < seg_end) {
            uint8_t c = (uint8_t)raw_path[j];
            if (c == '%') {
                if (j + 2 >= seg_end) return "";
                int h1 = ah_hex_val((uint8_t)raw_path[j + 1]);
                int h2 = ah_hex_val((uint8_t)raw_path[j + 2]);
                if (h1 < 0 || h2 < 0) return "";
                uint8_t dec = (uint8_t)(h1 * 16 + h2);
                if (dec == '/' || dec == '\\' || dec < 32 || dec == 127) return "";
                if (seg_len >= sizeof(seg)) return "";
                seg[seg_len++] = dec;
                j += 3;
            } else {
                if (seg_len >= sizeof(seg)) return "";
                seg[seg_len++] = c;
                j += 1;
            }
        }
        if (seg_len == 0 || !ah_is_valid_utf8_no_ctrl(seg, seg_len)) return "";
        if (seg_len == 1 && seg[0] == '.') return "";
        if (seg_len == 2 && seg[0] == '.' && seg[1] == '.') return "";
        if (out_pos + 1 + seg_len >= sizeof(g_ah_norm_path)) return "";
        g_ah_norm_path[out_pos++] = '/';
        memcpy(g_ah_norm_path + out_pos, seg, seg_len);
        out_pos += seg_len;
        if (seg_end >= end) break;
        pos = seg_end + 1;
    }
    g_ah_norm_path[out_pos] = '\0';
    return g_ah_norm_path;
}

int32_t arca_http_fast_parse_req(int64_t slot, int64_t inbuf, const char *strip_prefix) {
    if (slot < 0 || slot >= AH_MAX_SLOTS) return 2;
    AhReq *r = &g_ah_reqs[slot];
    memset(r, 0, sizeof(*r));
    r->keep_alive = 1;

    int64_t blen = arca_sys_buf_len(inbuf);
    const uint8_t *data = arca_sys_buf_data(inbuf);
    if (!data || blen <= 0) return 0;

    const uint8_t *end_ptr = (const uint8_t *)memmem(data, (size_t)blen, "\r\n\r\n", 4);
    if (!end_ptr) {
        r->status = (blen > AH_MAX_REQ_HEAD) ? 2 : 0;
        return r->status;
    }
    size_t head_end = (size_t)(end_ptr - data);
    if (head_end > AH_MAX_REQ_HEAD) { r->status = 2; return 2; }
    r->head_len = (int64_t)(head_end + 4);

    const uint8_t *line_end = (const uint8_t *)memmem(data, head_end, "\r\n", 2);
    if (!line_end || line_end == data) { r->status = 2; return 2; }
    const char *req_line = (const char *)data;
    size_t rl_len = (size_t)(line_end - data);

    const char *sp1 = (const char *)memchr(req_line, ' ', rl_len);
    if (!sp1 || sp1 == req_line) { r->status = 2; return 2; }
    size_t mlen = (size_t)(sp1 - req_line);
    if (!(ah_ci_eq(req_line, mlen, "GET") || ah_ci_eq(req_line, mlen, "HEAD") ||
          ah_ci_eq(req_line, mlen, "POST") || ah_ci_eq(req_line, mlen, "PUT") ||
          ah_ci_eq(req_line, mlen, "PATCH") || ah_ci_eq(req_line, mlen, "DELETE") ||
          ah_ci_eq(req_line, mlen, "OPTIONS"))) {
        r->status = 2;
        return 2;
    }
    ah_copy_clamp(r->method, sizeof(r->method), req_line, mlen);

    const char *rest1 = sp1 + 1;
    size_t r1_len = rl_len - mlen - 1;
    const char *sp2 = (const char *)memchr(rest1, ' ', r1_len);
    if (!sp2 || sp2 == rest1) { r->status = 2; return 2; }
    size_t tlen = (size_t)(sp2 - rest1);
    if (tlen == 0 || rest1[0] != '/' || tlen >= sizeof(r->target)) { r->status = 2; return 2; }
    ah_copy_clamp(r->target, sizeof(r->target), rest1, tlen);

    const char *ver = sp2 + 1;
    size_t vlen = r1_len - tlen - 1;
    if (vlen == 8 && memcmp(ver, "HTTP/1.1", 8) == 0) {
        r->is_http10 = 0;
        r->keep_alive = 1;
    } else if (vlen == 8 && memcmp(ver, "HTTP/1.0", 8) == 0) {
        r->is_http10 = 1;
        r->keep_alive = 0;
    } else {
        r->status = 2;
        return 2;
    }

    const char *q = (const char *)memchr(rest1, '?', tlen);
    if (q) {
        ah_copy_clamp(r->raw_path, sizeof(r->raw_path), rest1, (size_t)(q - rest1));
        ah_copy_clamp(r->query, sizeof(r->query), q + 1, tlen - (size_t)(q - rest1) - 1);
    } else {
        ah_copy_clamp(r->raw_path, sizeof(r->raw_path), rest1, tlen);
    }

    int has_host = 0, has_cl = 0, fields = 0;
    size_t pos = rl_len + 2;
    while (pos < head_end) {
        const uint8_t *nl = (const uint8_t *)memmem(data + pos, head_end - pos, "\r\n", 2);
        size_t llen = nl ? (size_t)(nl - (data + pos)) : (head_end - pos);
        const char *line = (const char *)(data + pos);
        pos += llen + 2;

        if (++fields > AH_MAX_REQ_FIELDS) { r->status = 2; return 2; }
        const char *colon = (const char *)memchr(line, ':', llen);
        if (!colon || colon == line) { r->status = 2; return 2; }
        size_t nlen = (size_t)(colon - line);
        for (size_t k = 0; k < nlen; k++) {
            if (line[k] == ' ' || line[k] == '\t') { r->status = 2; return 2; }
        }
        const char *val = colon + 1;
        size_t v_len = llen - nlen - 1;
        while (v_len > 0 && (*val == ' ' || *val == '\t')) { val++; v_len--; }
        while (v_len > 0 && (val[v_len - 1] == ' ' || val[v_len - 1] == '\t')) { v_len--; }

        if (strip_prefix && strip_prefix[0] && ah_ci_starts_with(line, nlen, strip_prefix)) continue;

        if (ah_ci_eq(line, nlen, "host")) {
            if (has_host || v_len == 0) { r->status = 2; return 2; }
            has_host = 1;
        } else if (ah_ci_eq(line, nlen, "connection")) {
            if (ah_ci_eq(val, v_len, "close")) r->keep_alive = 0;
            else if (ah_ci_eq(val, v_len, "keep-alive") && !r->is_http10) r->keep_alive = 1;
            continue;
        } else if (ah_ci_eq(line, nlen, "content-length")) {
            int64_t cl = 0;
            if (r->is_chunked || !ah_parse_digits_i64(val, v_len, &cl)) { r->status = 2; return 2; }
            if (has_cl && cl != r->content_length) { r->status = 2; return 2; }
            if (cl > AH_MAX_UPLOAD_BODY) { r->status = 3; return 3; }
            has_cl = 1;
            r->content_length = cl;
            continue;
        } else if (ah_ci_eq(line, nlen, "transfer-encoding")) {
            if (has_cl || r->is_http10 || !ah_ci_eq(val, v_len, "chunked")) { r->status = 2; return 2; }
            r->is_chunked = 1;
            continue;
        } else if (ah_ci_eq(line, nlen, "accept-encoding")) {
            if (ah_ci_contains(val, v_len, "gzip")) r->accept_gzip = 1;
        } else if (ah_ci_eq(line, nlen, "accept")) {
            ah_copy_clamp(r->accept_hdr, sizeof(r->accept_hdr), val, v_len);
        } else if (ah_ci_eq(line, nlen, "cookie") || ah_ci_eq(line, nlen, "authorization") || ah_ci_eq(line, nlen, "proxy-authorization")) {
            r->has_private_hdr = 1;
        } else if (ah_ci_eq(line, nlen, "cache-control") || ah_ci_eq(line, nlen, "pragma")) {
            if (ah_ci_contains(val, v_len, "no-cache") || ah_ci_contains(val, v_len, "no-store") || ah_ci_contains(val, v_len, "max-age=0")) {
                r->has_no_cache = 1;
            }
        } else if (ah_ci_eq(line, nlen, "if-none-match")) {
            ah_copy_clamp(r->if_none_match, sizeof(r->if_none_match), val, v_len);
        } else if (ah_ci_eq(line, nlen, "if-match")) {
            ah_copy_clamp(r->if_match, sizeof(r->if_match), val, v_len);
        } else if (ah_ci_eq(line, nlen, "range")) {
            ah_copy_clamp(r->range_hdr, sizeof(r->range_hdr), val, v_len);
            r->has_private_hdr = 1;
        } else if (ah_ci_eq(line, nlen, "if-range")) {
            ah_copy_clamp(r->if_range, sizeof(r->if_range), val, v_len);
        }

        if (r->fwd_hdrs_len + nlen + 2 + v_len + 2 < sizeof(r->fwd_hdrs)) {
            memcpy(r->fwd_hdrs + r->fwd_hdrs_len, line, nlen); r->fwd_hdrs_len += nlen;
            r->fwd_hdrs[r->fwd_hdrs_len++] = ':';
            r->fwd_hdrs[r->fwd_hdrs_len++] = ' ';
            if (v_len > 0) { memcpy(r->fwd_hdrs + r->fwd_hdrs_len, val, v_len); r->fwd_hdrs_len += v_len; }
            r->fwd_hdrs[r->fwd_hdrs_len++] = '\r';
            r->fwd_hdrs[r->fwd_hdrs_len++] = '\n';
        }
    }

    if (!r->is_http10 && !has_host) { r->status = 2; return 2; }
    r->status = 1;
    return 1;
}

int64_t arca_http_fast_req_head_len(int64_t slot) { return g_ah_reqs[slot].head_len; }
const char *arca_http_fast_req_method(int64_t slot) { return g_ah_reqs[slot].method; }
const char *arca_http_fast_req_target(int64_t slot) { return g_ah_reqs[slot].target; }
const char *arca_http_fast_req_path(int64_t slot) { return g_ah_reqs[slot].raw_path; }
const char *arca_http_fast_req_query(int64_t slot) { return g_ah_reqs[slot].query; }
int32_t arca_http_fast_req_keep_alive(int64_t slot) { return g_ah_reqs[slot].keep_alive; }
int32_t arca_http_fast_req_is_chunked(int64_t slot) { return g_ah_reqs[slot].is_chunked; }
int64_t arca_http_fast_req_content_length(int64_t slot) { return g_ah_reqs[slot].content_length; }
int32_t arca_http_fast_req_accept_gzip(int64_t slot) { return g_ah_reqs[slot].accept_gzip; }
const char *arca_http_fast_req_accept(int64_t slot) { return g_ah_reqs[slot].accept_hdr; }
int32_t arca_http_fast_req_has_private(int64_t slot) { return g_ah_reqs[slot].has_private_hdr; }
int32_t arca_http_fast_req_has_no_cache(int64_t slot) { return g_ah_reqs[slot].has_no_cache; }
const char *arca_http_fast_req_if_none_match(int64_t slot) { return g_ah_reqs[slot].if_none_match; }
const char *arca_http_fast_req_if_match(int64_t slot) { return g_ah_reqs[slot].if_match; }
const char *arca_http_fast_req_range(int64_t slot) { return g_ah_reqs[slot].range_hdr; }
const char *arca_http_fast_req_if_range(int64_t slot) { return g_ah_reqs[slot].if_range; }

void arca_http_fast_build_upstream(int64_t slot, int64_t to_up, const char *extra_hdrs, int64_t bodybuf) {
    AhReq *r = &g_ah_reqs[slot];
    arca_sys_buf_clear(to_up);
    int64_t body_len = arca_sys_buf_len(bodybuf);
    char tmp[1024];
    int n = snprintf(tmp, sizeof(tmp), "%s %s HTTP/1.1\r\n", r->method, r->target);
    if (n > 0) arca_sys_buf_append_bytes(to_up, (const uint8_t *)tmp, n);
    if (r->fwd_hdrs_len > 0) {
        arca_sys_buf_append_bytes(to_up, (const uint8_t *)r->fwd_hdrs, (int64_t)r->fwd_hdrs_len);
    }
    if (extra_hdrs && extra_hdrs[0]) {
        arca_sys_buf_append_bytes(to_up, (const uint8_t *)extra_hdrs, (int64_t)strlen(extra_hdrs));
    }
    int need_cl = (body_len > 0 || strcmp(r->method, "POST") == 0 || strcmp(r->method, "PUT") == 0 || strcmp(r->method, "PATCH") == 0);
    if (need_cl) {
        n = snprintf(tmp, sizeof(tmp), "Connection: keep-alive\r\nContent-Length: %lld\r\n\r\n", (long long)body_len);
    } else {
        n = snprintf(tmp, sizeof(tmp), "Connection: keep-alive\r\n\r\n");
    }
    if (n > 0) arca_sys_buf_append_bytes(to_up, (const uint8_t *)tmp, n);
    if (body_len > 0) {
        arca_sys_buf_append_bytes(to_up, arca_sys_buf_data(bodybuf), body_len);
    }
}

int32_t arca_http_fast_parse_reply(int64_t slot, int64_t upbuf) {
    if (slot < 0 || slot >= AH_MAX_SLOTS) return 2;
    AhReply *r = &g_ah_reps[slot];
    r->status = 0;
    r->head_len = 0;
    r->http_status = 0;
    r->is_chunked = 0;
    r->content_length = -1;
    r->close_upstream = 0;

    int64_t blen = arca_sys_buf_len(upbuf);
    const uint8_t *data = arca_sys_buf_data(upbuf);
    if (!data || blen <= 0) return 0;

    const uint8_t *end_ptr = (const uint8_t *)memmem(data, (size_t)blen, "\r\n\r\n", 4);
    if (!end_ptr) {
        r->status = (blen > AH_MAX_RESP_HEAD) ? 2 : 0;
        return r->status;
    }
    size_t head_end = (size_t)(end_ptr - data);
    const uint8_t *nl = (const uint8_t *)memmem(data, head_end, "\r\n", 2);
    if (!nl || (size_t)(nl - data) < 12) { r->status = 2; return 2; }
    const char *sl = (const char *)data;
    size_t sl_len = (size_t)(nl - data);
    const char *sp1 = (const char *)memchr(sl, ' ', sl_len);
    if (!sp1 || (size_t)(sp1 - sl) + 4 > sl_len) { r->status = 2; return 2; }
    int64_t code = 0;
    if (!ah_parse_digits_i64(sp1 + 1, 3, &code)) { r->status = 2; return 2; }
    r->http_status = (int32_t)code;
    r->head_len = (int64_t)(head_end + 4);

    size_t pos = sl_len + 2;
    while (pos < head_end) {
        const uint8_t *l_end = (const uint8_t *)memmem(data + pos, head_end - pos, "\r\n", 2);
        size_t llen = l_end ? (size_t)(l_end - (data + pos)) : (head_end - pos);
        const char *line = (const char *)(data + pos);
        pos += llen + 2;
        const char *colon = (const char *)memchr(line, ':', llen);
        if (!colon) continue;
        size_t nlen = (size_t)(colon - line);
        const char *val = colon + 1;
        size_t vlen = llen - nlen - 1;
        while (vlen > 0 && (*val == ' ' || *val == '\t')) { val++; vlen--; }
        while (vlen > 0 && (val[vlen - 1] == ' ' || val[vlen - 1] == '\t')) { vlen--; }
        if (ah_ci_eq(line, nlen, "transfer-encoding") && ah_ci_contains(val, vlen, "chunked")) {
            r->is_chunked = 1;
        } else if (ah_ci_eq(line, nlen, "content-length")) {
            int64_t cl = -1;
            if (ah_parse_digits_i64(val, vlen, &cl)) r->content_length = cl;
        } else if (ah_ci_eq(line, nlen, "connection") && ah_ci_eq(val, vlen, "close")) {
            r->close_upstream = 1;
        }
    }
    r->status = 1;
    return 1;
}

int64_t arca_http_fast_rep_head_len(int64_t slot) { return g_ah_reps[slot].head_len; }
int32_t arca_http_fast_rep_http_status(int64_t slot) { return g_ah_reps[slot].http_status; }
int32_t arca_http_fast_rep_is_chunked(int64_t slot) { return g_ah_reps[slot].is_chunked; }
int64_t arca_http_fast_rep_content_length(int64_t slot) { return g_ah_reps[slot].content_length; }
int32_t arca_http_fast_rep_close_upstream(int64_t slot) { return g_ah_reps[slot].close_upstream; }
