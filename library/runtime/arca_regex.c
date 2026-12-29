/* Linear-time regular expressions via POSIX ERE (`regcomp`/`regexec`) with
 * common shorthand class normalization (`\d`, `\w`, `\s`).
 */
#include <ctype.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifndef _WIN32
#include <regex.h>
#endif
#include "arca_runtime.h"

static _Thread_local char g_regex_err[256] = "";

typedef struct {
#ifndef _WIN32
    regex_t re;
#endif
    int valid;
} ArcaRegex;

static char* normalize_pattern(const char* pat) {
    if (!pat) return NULL;
    size_t len = strlen(pat);
    if (len > (SIZE_MAX - 32) / 16) return NULL;
    size_t cap = len * 16 + 32;
    char* out = (char*)malloc(cap);
    if (!out) return NULL;

    size_t o = 0;
    int in_class = 0;
    for (size_t i = 0; i < len; i++) {
        char c = pat[i];
        if (c == '[' && !in_class) {
            in_class = 1;
            out[o++] = c;
            if (i + 1 < len && pat[i + 1] == '^') {
                out[o++] = pat[++i];
            }
            if (i + 1 < len && pat[i + 1] == ']') {
                out[o++] = pat[++i];
            }
            continue;
        }
        if (c == ']' && in_class) {
            in_class = 0;
            out[o++] = c;
            continue;
        }
        if (c == '\\' && i + 1 < len) {
            char nxt = pat[i + 1];
            const char* repl = NULL;
            if (nxt == 'd') repl = in_class ? "0-9" : "[0-9]";
            else if (nxt == 'w') repl = in_class ? "A-Za-z0-9_" : "[A-Za-z0-9_]";
            else if (nxt == 's') repl = in_class ? " \t\n\r" : "[ \t\n\r]";
            else if (nxt == 'D' && !in_class) repl = "[^0-9]";
            else if (nxt == 'W' && !in_class) repl = "[^A-Za-z0-9_]";
            else if (nxt == 'S' && !in_class) repl = "[^ \t\n\r]";
            else if (nxt == 'b' && !in_class) {
                /* POSIX ERE has no \b; Apple/BSD spells word boundaries with
                 * [[:<:]] / [[:>:]], while GNU ERE accepts \b natively. */
#if defined(__APPLE__) || defined(__FreeBSD__) || defined(__OpenBSD__) || defined(__NetBSD__)
                repl = "([[:<:]]|[[:>:]])";
#else
                repl = "\\b";
#endif
            }
            if (repl) {
                size_t rlen = strlen(repl);
                memcpy(out + o, repl, rlen);
                o += rlen;
                i++;
                continue;
            }
            out[o++] = '\\';
            out[o++] = nxt;
            i++;
            continue;
        }
        out[o++] = c;
    }
    out[o] = '\0';
    return out;
}

const char* arca_regex_last_error(void) {
    return g_regex_err;
}

int64_t arca_regex_compile(const char* pattern) {
#ifdef _WIN32
    snprintf(g_regex_err, sizeof(g_regex_err), "POSIX regex unavailable on Windows");
    (void)pattern;
    return 0;
#else
    g_regex_err[0] = '\0';
    if (!pattern) {
        snprintf(g_regex_err, sizeof(g_regex_err), "regex pattern is null");
        return 0;
    }
    char* norm = normalize_pattern(pattern);
    if (!norm) {
        snprintf(g_regex_err, sizeof(g_regex_err), "out of memory compiling regex");
        return 0;
    }
    ArcaRegex* r = (ArcaRegex*)calloc(1, sizeof(ArcaRegex));
    if (!r) {
        free(norm);
        snprintf(g_regex_err, sizeof(g_regex_err), "out of memory");
        return 0;
    }
    int rc = regcomp(&r->re, norm, REG_EXTENDED);
    free(norm);
    if (rc != 0) {
        regerror(rc, &r->re, g_regex_err, sizeof(g_regex_err));
        free(r);
        return 0;
    }
    r->valid = 1;
    return (int64_t)(uintptr_t)r;
#endif
}

int32_t arca_regex_is_match(int64_t handle, const char* s) {
#ifdef _WIN32
    (void)handle; (void)s;
    return 0;
#else
    if (handle == 0 || !s) return 0;
    ArcaRegex* r = (ArcaRegex*)(uintptr_t)handle;
    if (!r->valid) return 0;
    return regexec(&r->re, s, 0, NULL, 0) == 0 ? 1 : 0;
#endif
}

const char* arca_regex_find(int64_t handle, const char* s) {
#ifdef _WIN32
    (void)handle; (void)s;
    return "";
#else
    if (handle == 0 || !s) return "";
    ArcaRegex* r = (ArcaRegex*)(uintptr_t)handle;
    if (!r->valid) return "";
    regmatch_t pm[1];
    if (regexec(&r->re, s, 1, pm, 0) != 0 || pm[0].rm_so < 0 || pm[0].rm_eo < pm[0].rm_so) {
        return "";
    }
    size_t len = (size_t)(pm[0].rm_eo - pm[0].rm_so);
    char* out = (char*)malloc(len + 1);
    if (!out) return "";
    memcpy(out, s + pm[0].rm_so, len);
    out[len] = '\0';
    return out;
#endif
}

const char* arca_regex_replace_all(int64_t handle, const char* s, const char* repl) {
#ifdef _WIN32
    (void)handle; (void)repl;
    return s ? s : "";
#else
    if (!s) return "";
    if (!repl) repl = "";
    if (handle == 0) return s;
    ArcaRegex* r = (ArcaRegex*)(uintptr_t)handle;
    if (!r->valid) return s;

    size_t slen = strlen(s);
    size_t rlen = strlen(repl);
    if (rlen > (SIZE_MAX - slen - 64) / 4) return s;
    size_t cap = slen + rlen * 4 + 64;
    char* out = (char*)malloc(cap);
    if (!out) return s;

    size_t out_len = 0;
    size_t pos = 0;
    int eflags = 0;

    while (pos <= slen) {
        regmatch_t pm[1];
        if (regexec(&r->re, s + pos, 1, pm, eflags) != 0 || pm[0].rm_so < 0) {
            size_t tail = slen - pos;
            if (out_len + tail + 1 > cap) {
                cap = out_len + tail + 64;
                char* grown = (char*)realloc(out, cap);
                if (!grown) { free(out); return s; }
                out = grown;
            }
            memcpy(out + out_len, s + pos, tail);
            out_len += tail;
            break;
        }
        size_t m_start = (size_t)pm[0].rm_so;
        size_t m_end = (size_t)pm[0].rm_eo;
        size_t need = out_len + m_start + rlen + 1;
        if (need > cap) {
            cap = need * 2 + 64;
            char* grown = (char*)realloc(out, cap);
            if (!grown) { free(out); return s; }
            out = grown;
        }
        if (m_start > 0) {
            memcpy(out + out_len, s + pos, m_start);
            out_len += m_start;
        }
        if (rlen > 0) {
            memcpy(out + out_len, repl, rlen);
            out_len += rlen;
        }
        if (m_end == m_start) {
            if (pos + m_end >= slen) break;
            if (out_len + 2 > cap) {
                cap += 64;
                char* grown = (char*)realloc(out, cap);
                if (!grown) { free(out); return s; }
                out = grown;
            }
            out[out_len++] = s[pos + m_end];
            pos += m_end + 1;
        } else {
            pos += m_end;
        }
        eflags = REG_NOTBOL;
    }

    out[out_len] = '\0';
    return out;
#endif
}

void arca_regex_free(int64_t handle) {
#ifndef _WIN32
    if (handle == 0) return;
    ArcaRegex* r = (ArcaRegex*)(uintptr_t)handle;
    if (r->valid) {
        regfree(&r->re);
        r->valid = 0;
    }
    free(r);
#else
    (void)handle;
#endif
}
