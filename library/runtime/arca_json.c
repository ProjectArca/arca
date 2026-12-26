/* JSON and URL-encoding helpers of the standard library.
 *
 * `arca_json_get` reads one member of a JSON object. It is a reader for the
 * flat JSON that services exchange (a string, number, literal, or a nested
 * value returned as its original text), not a validator: on malformed input
 * it returns "". Results are memory of their own and never a shared buffer.
 */
#include <ctype.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "arca_runtime.h"

static const char* own(const char* s) {
    char* out = (char*)arca_scratch_alloc(strlen(s) + 1);
    if (!out) return "";
    strcpy(out, s);
    return out;
}

static const char* raw(const char* start, const char* end) {
    size_t n = (size_t)(end - start);
    char* out = (char*)arca_scratch_alloc(n + 1);
    if (!out) return "";
    memcpy(out, start, n);
    out[n] = '\0';
    return out;
}

static void skip_ws(const char** p) {
    while (**p == ' ' || **p == '\t' || **p == '\n' || **p == '\r') (*p)++;
}

static int hex4(const char* p, unsigned* cp) {
    if (!isxdigit((unsigned char)p[0]) || !isxdigit((unsigned char)p[1])
        || !isxdigit((unsigned char)p[2]) || !isxdigit((unsigned char)p[3])) return 0;
    char hex[5] = { p[0], p[1], p[2], p[3], '\0' };
    *cp = (unsigned)strtoul(hex, NULL, 16);
    return 1;
}

static void emit_json_byte(char* out, size_t cap, size_t* i, char b) {
    if (out && cap > 0 && *i + 1 < cap) out[(*i)++] = b;
}

/* Decodes the JSON string that starts at `"`. `out` receives up to `cap - 1`
 * bytes. Returns 1 when the string is well formed. `*key_end` is set to the
 * byte after the closing quote. */
static int read_string(const char** p, char* out, size_t cap, const char** key_end) {
    const char* s = *p;
    if (*s != '"') return 0;
    s++;
    size_t i = 0;
    while (*s && *s != '"') {
        if (*s == '\\') {
            s++;
            char c = *s++;
            if (c == '\0') return 0;
            if (c == 'n') emit_json_byte(out, cap, &i, '\n');
            else if (c == 'r') emit_json_byte(out, cap, &i, '\r');
            else if (c == 't') emit_json_byte(out, cap, &i, '\t');
            else if (c == 'b') emit_json_byte(out, cap, &i, '\b');
            else if (c == 'f') emit_json_byte(out, cap, &i, '\f');
            else if (c == 'u') {
                unsigned cp = 0;
                if (!hex4(s, &cp)) return 0;
                s += 4;
                /* A surrogate pair is one code point outside the Basic Multilingual Plane. */
                if (cp >= 0xD800 && cp <= 0xDBFF && s[0] == '\\' && s[1] == 'u') {
                    unsigned lo = 0;
                    if (!hex4(s + 2, &lo) || lo < 0xDC00 || lo > 0xDFFF) return 0;
                    cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                    s += 6;
                }
                if (cp == 0) return 0; /* Reject embedded \u0000 NUL-byte injection */
                if (cp < 0x80) {
                    emit_json_byte(out, cap, &i, (char)cp);
                } else if (cp < 0x800) {
                    emit_json_byte(out, cap, &i, (char)(0xC0 | (cp >> 6)));
                    emit_json_byte(out, cap, &i, (char)(0x80 | (cp & 0x3F)));
                } else if (cp < 0x10000) {
                    emit_json_byte(out, cap, &i, (char)(0xE0 | (cp >> 12)));
                    emit_json_byte(out, cap, &i, (char)(0x80 | ((cp >> 6) & 0x3F)));
                    emit_json_byte(out, cap, &i, (char)(0x80 | (cp & 0x3F)));
                } else {
                    emit_json_byte(out, cap, &i, (char)(0xF0 | (cp >> 18)));
                    emit_json_byte(out, cap, &i, (char)(0x80 | ((cp >> 12) & 0x3F)));
                    emit_json_byte(out, cap, &i, (char)(0x80 | ((cp >> 6) & 0x3F)));
                    emit_json_byte(out, cap, &i, (char)(0x80 | (cp & 0x3F)));
                }
            } else {
                emit_json_byte(out, cap, &i, c); /* \" \\ \/ and any other escaped byte */
            }
        } else {
            emit_json_byte(out, cap, &i, *s++);
        }
    }
    if (*s != '"') return 0;
    s++;
    if (out && cap > 0) {
        if (i >= cap) i = cap - 1;
        out[i] = '\0';
    }
    *p = s;
    if (key_end) *key_end = s;
    return 1;
}

/* Moves `*p` past the value that starts there. `start`/`end` delimit its text. */
static int skip_value(const char** p, const char** start, const char** end) {
    const char* s = *p;
    *start = s;
    if (*s == '"') {
        char sink[8];
        const char* after = NULL;
        if (!read_string(&s, sink, sizeof(sink), &after)) return 0;
        *p = after;
        *end = after;
        return 1;
    }
    if (*s == '{' || *s == '[') {
        char open = *s, close = (*s == '{') ? '}' : ']';
        int depth = 0;
        do {
            if (*s == '"') {          /* braces inside strings do not count */
                char sink[8];
                const char* after = NULL;
                if (!read_string(&s, sink, sizeof(sink), &after)) return 0;
                s = after;
                continue;
            }
            if (*s == open) depth++;
            else if (*s == close) depth--;
            s++;
        } while (*s && depth > 0);
        if (depth != 0) return 0;
        *p = s;
        *end = s;
        return 1;
    }
    while (*s && *s != ',' && *s != '}' && *s != ']' && *s != ' ' && *s != '\n'
           && *s != '\r' && *s != '\t') s++;
    *p = s;
    *end = s;
    return s != *start;
}

const char* arca_json_get(const char* json, const char* key) {
    if (!json || !key) return "";
    const char* p = json;
    skip_ws(&p);
    if (*p != '{') return "";
    p++;
    for (;;) {
        skip_ws(&p);
        if (*p == '}') return "";
        char name[1024];
        const char* after = NULL;
        if (!read_string(&p, name, sizeof(name), &after)) return "";
        skip_ws(&p);
        if (*p != ':') return "";
        p++;
        skip_ws(&p);
        const char* start = p, *end = p;
        if (!skip_value(&p, &start, &end)) return "";
        if (strcmp(name, key) == 0) {
            if (*start == '"') {
                size_t cap = (size_t)(end - start) + 1;
                char* out = (char*)arca_scratch_alloc(cap);
                if (!out) return "";
                const char* q = start;
                const char* done = NULL;
                if (!read_string(&q, out, cap, &done)) { return ""; }
                return out;
            }
            return raw(start, end);
        }
        skip_ws(&p);
        if (*p == ',') { p++; continue; }
        if (*p == '}') return "";
        return "";
    }
}

int32_t arca_json_is_array(const char* json) {
    if (!json) return 0;
    const char* p = json;
    skip_ws(&p);
    return *p == '[' ? 1 : 0;
}

int64_t arca_json_array_len(const char* json) {
    if (!json) return 0;
    const char* p = json;
    skip_ws(&p);
    if (*p != '[') return 0;
    p++;
    skip_ws(&p);
    if (*p == ']') return 0;
    int64_t count = 0;
    while (*p) {
        skip_ws(&p);
        const char* vs = NULL;
        const char* ve = NULL;
        if (!skip_value(&p, &vs, &ve)) return count;
        count++;
        skip_ws(&p);
        if (*p == ',') { p++; continue; }
        if (*p == ']') return count;
        return count;
    }
    return count;
}

typedef struct {
    const char* json;
    uint64_t gen;
    int64_t next_index;
    const char* next_ptr;
} JsonArrCursor;

static _Thread_local JsonArrCursor g_jarr_cursors[4];
static _Thread_local int g_jarr_cursor_rr = 0;

const char* arca_json_array_get(const char* json, int64_t index) {
    if (!json || index < 0) return own("");
    uint64_t gen = arca_scratch_gen();
    const char* p = NULL;
    int64_t i = 0;
    int hit_slot = -1;

    for (int s = 0; s < 4; s++) {
        if (g_jarr_cursors[s].json == json && g_jarr_cursors[s].gen == gen &&
            g_jarr_cursors[s].next_ptr != NULL && g_jarr_cursors[s].next_index <= index) {
            if (hit_slot < 0 || g_jarr_cursors[s].next_index > i) {
                hit_slot = s;
                i = g_jarr_cursors[s].next_index;
                p = g_jarr_cursors[s].next_ptr;
            }
        }
    }

    if (!p) {
        p = json;
        skip_ws(&p);
        if (*p != '[') return own("");
        p++;
        skip_ws(&p);
        if (*p == ']') return own("");
        i = 0;
    }

    while (*p) {
        skip_ws(&p);
        const char* vs = NULL;
        const char* ve = NULL;
        if (!skip_value(&p, &vs, &ve)) return own("");
        if (i == index) {
            skip_ws(&p);
            const char* np = (*p == ',') ? (p + 1) : NULL;
            int slot = (hit_slot >= 0) ? hit_slot : ((g_jarr_cursor_rr++) & 3);
            g_jarr_cursors[slot].json = json;
            g_jarr_cursors[slot].gen = gen;
            g_jarr_cursors[slot].next_index = index + 1;
            g_jarr_cursors[slot].next_ptr = np;

            if (*vs == '"') {
                size_t cap = (size_t)(ve - vs) + 1;
                char* decoded = (char*)arca_scratch_alloc(cap);
                if (!decoded) return own("");
                const char* s = vs;
                if (!read_string(&s, decoded, cap, NULL)) return own("");
                return decoded;
            }
            return raw(vs, ve);
        }
        i++;
        skip_ws(&p);
        if (*p == ',') { p++; continue; }
        if (*p == ']') return own("");
        return own("");
    }
    return own("");
}

/* `s` as the inside of a JSON string: `"` and `\` are escaped, control
 * characters become `\u00XX`. */
const char* arca_json_escape(const char* s) {
    if (!s) return own("");
    size_t n = strlen(s);
    char* out = (char*)arca_scratch_alloc(n * 6 + 1);
    if (!out) return "";
    size_t j = 0;
    for (size_t i = 0; i < n; i++) {
        unsigned char c = (unsigned char)s[i];
        if (c == '"' || c == '\\') { out[j++] = '\\'; out[j++] = (char)c; }
        else if (c == '\n') { out[j++] = '\\'; out[j++] = 'n'; }
        else if (c == '\r') { out[j++] = '\\'; out[j++] = 'r'; }
        else if (c == '\t') { out[j++] = '\\'; out[j++] = 't'; }
        else if (c < 0x20) j += (size_t)snprintf(out + j, 7, "\\u%04x", c);
        else out[j++] = (char)c;
    }
    out[j] = '\0';
    return out;
}

/* `s` as a complete JSON string, quotes included. */
const char* arca_json_quote(const char* s) {
    const char* body = arca_json_escape(s);
    size_t blen = strlen(body);
    char* out = (char*)arca_scratch_alloc(blen + 3);
    if (!out) return "\"\"";
    out[0] = '"';
    memcpy(out + 1, body, blen);
    out[blen + 1] = '"';
    out[blen + 2] = '\0';
    return out;
}

static int is_unreserved(unsigned char c) {
    return isalnum(c) || c == '-' || c == '_' || c == '.' || c == '~';
}

/* `s` for a query string: bytes outside the unreserved set become `%XX`
 * and a space becomes `+`. */
const char* arca_url_encode(const char* s) {
    if (!s) return own("");
    char* out = (char*)arca_scratch_alloc(strlen(s) * 3 + 1);
    if (!out) return "";
    size_t j = 0;
    for (size_t i = 0; s[i]; i++) {
        unsigned char c = (unsigned char)s[i];
        if (is_unreserved(c)) out[j++] = (char)c;
        else if (c == ' ') out[j++] = '+';
        else j += (size_t)snprintf(out + j, 4, "%%%02X", c);
    }
    out[j] = '\0';
    return out;
}

/* The inverse of `arca_url_encode`. A malformed escape is copied as it is. */
const char* arca_url_decode(const char* s) {
    if (!s) return own("");
    char* out = (char*)arca_scratch_alloc(strlen(s) + 1);
    if (!out) return "";
    size_t j = 0;
    for (size_t i = 0; s[i]; i++) {
        if (s[i] == '%' && isxdigit((unsigned char)s[i + 1]) && isxdigit((unsigned char)s[i + 2])) {
            char hex[3] = { s[i + 1], s[i + 2], '\0' };
            unsigned long val = strtoul(hex, NULL, 16);
            if (val == 0) { return own(""); }
            out[j++] = (char)val;
            i += 2;
        } else if (s[i] == '+') {
            out[j++] = ' ';
        } else {
            out[j++] = s[i];
        }
    }
    out[j] = '\0';
    return out;
}
