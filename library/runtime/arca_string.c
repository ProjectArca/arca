/* String functions of the standard library that return a value of their own.
 *
 * Strings in Arca are immutable `const char*`. The functions here that build
 * a string return memory that stays valid for the rest of the process, like
 * `arca_strcat`; they never hand out a shared buffer, so two results can be
 * held at the same time.
 */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <ctype.h>
#include "arca_runtime.h"

static const char* copy_bytes(const char* s, size_t n) {
    char* out = (char*)arca_scratch_alloc(n + 1);
    if (!out) return "";
    if (n > 0) memcpy(out, s, n);
    out[n] = '\0';
    return out;
}

/* A private copy of `s`. */
const char* arca_str_copy(const char* s) {
    if (!s) return "";
    return copy_bytes(s, strlen(s));
}

/* Byte index of the first `needle` in `s` at or after `from`, or -1. */
int64_t arca_str_find_from(const char* s, const char* needle, int64_t from) {
    if (!s || !needle || from < 0) return -1;
    size_t nlen = strlen(needle);
    size_t slen = strlen(s);
    if ((size_t)from > slen) return -1;
    if (nlen == 0) return from;
    const char* hit = strstr(s + from, needle);
    /* `strstr` matches UTF-8 bytes exactly, which is what a byte index needs. */
    return hit ? (int64_t)(hit - s) : -1;
}

int64_t arca_str_find(const char* s, const char* needle) {
    return arca_str_find_from(s, needle, 0);
}

/* Byte index of the last `needle` in `s`, or -1. */
int64_t arca_str_rfind_str(const char* s, const char* needle) {
    if (!s || !needle) return -1;
    size_t nlen = strlen(needle);
    if (nlen == 0) return (int64_t)strlen(s);
    const char* last = NULL;
    const char* p = s;
    while ((p = strstr(p, needle)) != NULL) {
        last = p;
        p++;
    }
    return last ? (int64_t)(last - s) : -1;
}

/* The bytes of `s` from `start` inclusive to `end` exclusive. Both are
 * clamped to the string; the result is "" when nothing is left. */
const char* arca_str_sub(const char* s, int64_t start, int64_t end) {
    if (!s) return "";
    int64_t slen = (int64_t)strlen(s);
    if (start < 0) start = 0;
    if (end > slen) end = slen;
    if (start > slen) start = slen;
    if (end <= start) return "";
    return copy_bytes(s + start, (size_t)(end - start));
}

/* Number of pieces `delim` cuts `s` into: at least 1. */
int64_t arca_str_split_count(const char* s, const char* delim) {
    if (!s || !delim || !*delim) return 1;
    int64_t count = 1;
    const char* p = s;
    size_t dlen = strlen(delim);
    while ((p = strstr(p, delim)) != NULL) {
        count++;
        p += dlen;
    }
    return count;
}

/* Piece `index` of `s` cut on the whole string `delim`; "" when `index` is
 * out of range. Unlike `arca_str_split`, `delim` is a string, not a set of
 * characters. */
const char* arca_str_split_str(const char* s, const char* delim, int64_t index) {
    if (!s || index < 0) return "";
    if (!delim || !*delim) return index == 0 ? arca_str_copy(s) : "";
    size_t dlen = strlen(delim);
    const char* start = s;
    int64_t i = 0;
    for (;;) {
        const char* hit = strstr(start, delim);
        if (i == index) {
            return copy_bytes(start, hit ? (size_t)(hit - start) : strlen(start));
        }
        if (!hit) return "";
        start = hit + dlen;
        i++;
    }
}

/* `a`, `sep` and `b` joined. */
const char* arca_str_join(const char* a, const char* sep, const char* b) {
    if (!a) a = "";
    if (!sep) sep = "";
    if (!b) b = "";
    size_t alen = strlen(a), slen = strlen(sep), blen = strlen(b);
    char* out = (char*)arca_scratch_alloc(alen + slen + blen + 1);
    if (!out) return "";
    memcpy(out, a, alen);
    memcpy(out + alen, sep, slen);
    memcpy(out + alen + slen, b, blen + 1);
    return out;
}

/* `s` with every ASCII letter changed to lower case. */
const char* arca_str_lower_copy(const char* s) {
    if (!s) return "";
    char* out = (char*)arca_scratch_alloc(strlen(s) + 1);
    if (!out) return "";
    for (size_t i = 0; s[i]; i++) out[i] = (char)tolower((unsigned char)s[i]);
    out[strlen(s)] = '\0';
    return out;
}

const char* arca_str_upper_copy(const char* s) {
    if (!s) return "";
    char* out = (char*)arca_scratch_alloc(strlen(s) + 1);
    if (!out) return "";
    for (size_t i = 0; s[i]; i++) out[i] = (char)toupper((unsigned char)s[i]);
    out[strlen(s)] = '\0';
    return out;
}

/* The first `n` bytes of `s`, or all of it when it is shorter. */
const char* arca_str_left(const char* s, int64_t n) {
    if (!s || n <= 0) return "";
    int64_t slen = (int64_t)strlen(s);
    return copy_bytes(s, (size_t)(n < slen ? n : slen));
}

/* The last `n` bytes of `s`, or all of it when it is shorter. */
const char* arca_str_right(const char* s, int64_t n) {
    if (!s || n <= 0) return "";
    int64_t slen = (int64_t)strlen(s);
    return copy_bytes(s + (n < slen ? slen - n : 0), (size_t)(n < slen ? n : slen));
}

/* A copy of `s` without leading and trailing whitespace. */
const char* arca_str_trim_copy(const char* s) {
    if (!s) return "";
    while (*s == ' ' || *s == '\t' || *s == '\n' || *s == '\r') s++;
    size_t n = strlen(s);
    while (n > 0 && (s[n - 1] == ' ' || s[n - 1] == '\t' || s[n - 1] == '\n' || s[n - 1] == '\r')) n--;
    return copy_bytes(s, n);
}

/* `s` with every occurrence of `from` replaced by `to`; `from` must not be empty. */
const char* arca_str_replace_copy(const char* s, const char* from, const char* to) {
    if (!s) return "";
    if (!from || !*from || !to) return copy_bytes(s, strlen(s));
    size_t slen = strlen(s), flen = strlen(from), tlen = strlen(to), count = 0;
    const char* p = s;
    while ((p = strstr(p, from)) != NULL) { count++; p += flen; }
    if (tlen > 0 && count > (SIZE_MAX - slen - 1) / tlen) return "";
    size_t alloc_sz = slen - count * flen + count * tlen + 1;
    char* out = (char*)arca_scratch_alloc(alloc_sz);
    if (!out) return "";
    size_t o = 0;
    p = s;
    for (;;) {
        const char* hit = strstr(p, from);
        if (!hit) { strcpy(out + o, p); break; }
        memcpy(out + o, p, (size_t)(hit - p));
        o += (size_t)(hit - p);
        memcpy(out + o, to, tlen);
        o += tlen;
        p = hit + flen;
    }
    return out;
}

/* Number of non-overlapping occurrences of `sub` in `s` (0 for an empty `sub`). */
int64_t arca_str_count(const char* s, const char* sub) {
    if (!s || !sub || !*sub) return 0;
    int64_t count = 0;
    const char* p = s;
    size_t nlen = strlen(sub);
    while ((p = strstr(p, sub)) != NULL) { count++; p += nlen; }
    return count;
}

/* `s` repeated `n` times (n <= 65536, else ""). */
const char* arca_str_repeat_copy(const char* s, int64_t n) {
    if (!s || n <= 0 || n > 65536) return "";
    size_t slen = strlen(s);
    if (slen == 0 || slen * (size_t)n > (size_t)1 << 30) return "";
    char* out = (char*)arca_scratch_alloc(slen * (size_t)n + 1);
    if (!out) return "";
    for (int64_t i = 0; i < n; i++) memcpy(out + (size_t)i * slen, s, slen);
    out[slen * (size_t)n] = '\0';
    return out;
}

/* `s` with `ins` inserted at byte offset `pos` (clamped to [0, len]). */
const char* arca_str_insert_at(const char* s, int64_t pos, const char* ins) {
    if (!s) s = "";
    if (!ins) ins = "";
    size_t slen = strlen(s);
    size_t ilen = strlen(ins);
    if (pos < 0) pos = 0;
    if ((size_t)pos > slen) pos = (int64_t)slen;
    char* out = (char*)arca_scratch_alloc(slen + ilen + 1);
    if (!out) return "";
    if (pos > 0) memcpy(out, s, (size_t)pos);
    if (ilen > 0) memcpy(out + pos, ins, ilen);
    memcpy(out + pos + ilen, s + pos, slen - (size_t)pos + 1);
    return out;
}

/* `s` with bytes in `[start, end)` removed (both clamped to [0, len]). */
const char* arca_str_remove_range(const char* s, int64_t start, int64_t end) {
    if (!s) return "";
    int64_t slen = (int64_t)strlen(s);
    if (start < 0) start = 0;
    if (end < 0) end = 0;
    if (start > slen) start = slen;
    if (end > slen) end = slen;
    if (end <= start) return copy_bytes(s, (size_t)slen);
    size_t tail = (size_t)(slen - end);
    char* out = (char*)arca_scratch_alloc((size_t)start + tail + 1);
    if (!out) return "";
    if (start > 0) memcpy(out, s, (size_t)start);
    memcpy(out + start, s + end, tail + 1);
    return out;
}

/* `n` written in decimal. */
const char* arca_i64_to_str_copy(int64_t n) {
    char tmp[24];
    snprintf(tmp, sizeof(tmp), "%lld", (long long)n);
    return arca_str_copy(tmp);
}

/* Case-insensitive ASCII equality. */
int32_t arca_str_eq_ci(const char* a, const char* b) {
    if (!a || !b) return (a == b) ? 1 : 0;
    while (*a && *b) {
        if (tolower((unsigned char)*a) != tolower((unsigned char)*b)) return 0;
        a++;
        b++;
    }
    return (*a == '\0' && *b == '\0') ? 1 : 0;
}

/* True when `s` is NULL, empty, or contains only ASCII whitespace. */
int32_t arca_str_is_blank(const char* s) {
    if (!s) return 1;
    while (*s) {
        if (*s != ' ' && *s != '\t' && *s != '\n' && *s != '\r' && *s != '\v' && *s != '\f') {
            return 0;
        }
        s++;
    }
    return 1;
}

/* Strip `prefix` when present, otherwise return `s` unchanged. */
const char* arca_str_strip_prefix(const char* s, const char* prefix) {
    if (!s) return "";
    if (!prefix || !*prefix) return s;
    size_t plen = strlen(prefix);
    if (strncmp(s, prefix, plen) == 0) return s + plen;
    return s;
}

/* Strip `suffix` when present, otherwise return `s` unchanged. */
const char* arca_str_strip_suffix(const char* s, const char* suffix) {
    if (!s) return "";
    if (!suffix || !*suffix) return s;
    size_t slen = strlen(s);
    size_t xlen = strlen(suffix);
    if (xlen <= slen && memcmp(s + slen - xlen, suffix, xlen) == 0) {
        return copy_bytes(s, slen - xlen);
    }
    return s;
}

/* Left-pad `s` with the first byte of `pad` (default space) up to `width` bytes. */
const char* arca_str_pad_left(const char* s, int64_t width, const char* pad) {
    if (!s) s = "";
    size_t slen = strlen(s);
    if (width <= 0 || (size_t)width <= slen || width > 65536) return s;
    char ch = (pad && pad[0]) ? pad[0] : ' ';
    size_t extra = (size_t)width - slen;
    char* out = (char*)arca_scratch_alloc((size_t)width + 1);
    if (!out) return s;
    memset(out, (unsigned char)ch, extra);
    memcpy(out + extra, s, slen + 1);
    return out;
}

/* Right-pad `s` with the first byte of `pad` (default space) up to `width` bytes. */
const char* arca_str_pad_right(const char* s, int64_t width, const char* pad) {
    if (!s) s = "";
    size_t slen = strlen(s);
    if (width <= 0 || (size_t)width <= slen || width > 65536) return s;
    char ch = (pad && pad[0]) ? pad[0] : ' ';
    size_t extra = (size_t)width - slen;
    char* out = (char*)arca_scratch_alloc((size_t)width + 1);
    if (!out) return s;
    memcpy(out, s, slen);
    memset(out + slen, (unsigned char)ch, extra);
    out[(size_t)width] = '\0';
    return out;
}
