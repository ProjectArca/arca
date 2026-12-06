/* Standard library extensions: `.env` parser & UTC ISO-8601 date/time codecs. */
#include <ctype.h>
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "arca_runtime.h"

static _Thread_local char g_env_err[256] = "";
static _Thread_local char g_iso_err[256] = "";
static _Thread_local int32_t g_iso_ok = 1;

const char* arca_env_last_error(void) { return g_env_err; }
int32_t arca_time_iso_ok(void) { return g_iso_ok; }
const char* arca_time_iso_err(void) { return g_iso_err; }

static char* trim_span(char* s) {
    while (*s && (*s == ' ' || *s == '\t' || *s == '\r' || *s == '\n')) s++;
    size_t len = strlen(s);
    while (len > 0 && (s[len - 1] == ' ' || s[len - 1] == '\t' || s[len - 1] == '\r' || s[len - 1] == '\n')) {
        s[--len] = '\0';
    }
    return s;
}

static void unescape_dq(char* s) {
    char* r = s;
    char* w = s;
    while (*r) {
        if (*r == '\\' && r[1]) {
            if (r[1] == 'n') { *w++ = '\n'; r += 2; continue; }
            if (r[1] == 'r') { *w++ = '\r'; r += 2; continue; }
            if (r[1] == 't') { *w++ = '\t'; r += 2; continue; }
            if (r[1] == '"' || r[1] == '\\') { *w++ = r[1]; r += 2; continue; }
        }
        *w++ = *r++;
    }
    *w = '\0';
}

int32_t arca_env_load_dotenv(const char* path) {
    g_env_err[0] = '\0';
    if (!path || path[0] == '\0') {
        snprintf(g_env_err, sizeof(g_env_err), "dotenv path is empty");
        return -1;
    }
    FILE* fp = fopen(path, "rb");
    if (!fp) {
        snprintf(g_env_err, sizeof(g_env_err), "cannot open '%s': %s", path, strerror(errno));
        return -1;
    }

    char line[8192];
    while (fgets(line, sizeof(line), fp) != NULL) {
        char* p = trim_span(line);
        if (*p == '\0' || *p == '#') continue;
        if (strncmp(p, "export ", 7) == 0 || strncmp(p, "export\t", 7) == 0) {
            p = trim_span(p + 7);
        }
        char* eq = strchr(p, '=');
        if (!eq) continue;
        *eq = '\0';
        char* key = trim_span(p);
        if (*key == '\0') continue;

        char* val = trim_span(eq + 1);
        size_t vlen = strlen(val);
        if (vlen >= 2 && val[0] == '"' && val[vlen - 1] == '"') {
            val[vlen - 1] = '\0';
            val++;
            unescape_dq(val);
        } else if (vlen >= 2 && val[0] == '\'' && val[vlen - 1] == '\'') {
            val[vlen - 1] = '\0';
            val++;
        } else {
            char* hash = strstr(val, " #");
            if (hash) {
                *hash = '\0';
                val = trim_span(val);
            }
        }
        if (arca_env_set(key, val) != 0) {
            fclose(fp);
            snprintf(g_env_err, sizeof(g_env_err), "failed setting env key '%s'", key);
            return -1;
        }
    }
    fclose(fp);
    return 0;
}

static void civil_from_days(int64_t z, int64_t* y_out, int* m_out, int* d_out) {
    z += 719468;
    int64_t era = (z >= 0 ? z : z - 146096) / 146097;
    uint64_t doe = (uint64_t)(z - era * 146097);
    uint64_t yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    int64_t y = (int64_t)yoe + era * 400;
    uint64_t doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    uint64_t mp = (5 * doy + 2) / 153;
    int d = (int)(doy - (153 * mp + 2) / 5 + 1);
    int m = (int)(mp + (mp < 10 ? 3 : -9));
    y += (m <= 2);
    *y_out = y;
    *m_out = m;
    *d_out = d;
}

static int64_t days_from_civil(int64_t y, int m, int d) {
    y -= (m <= 2);
    int64_t era = (y >= 0 ? y : y - 399) / 400;
    uint64_t yoe = (uint64_t)(y - era * 400);
    uint64_t doy = (153 * (uint64_t)(m + (m > 2 ? -3 : 9)) + 2) / 5 + (uint64_t)d - 1;
    uint64_t doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    return era * 146097 + (int64_t)doe - 719468;
}

static int days_in_month(int64_t year, int month) {
    static const int dim[12] = { 31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31 };
    if (month == 2) {
        int leap = (year % 4 == 0 && (year % 100 != 0 || year % 400 == 0));
        return leap ? 29 : 28;
    }
    return dim[month - 1];
}

const char* arca_time_format_iso8601(int64_t ms) {
    int64_t sec = ms / 1000;
    int64_t rem_ms = ms % 1000;
    if (rem_ms < 0) {
        rem_ms += 1000;
        sec -= 1;
    }
    int64_t days = sec / 86400;
    int64_t day_sec = sec % 86400;
    if (day_sec < 0) {
        day_sec += 86400;
        days -= 1;
    }
    int64_t y = 1970;
    int m = 1, d = 1;
    civil_from_days(days, &y, &m, &d);
    int hh = (int)(day_sec / 3600);
    int mm = (int)((day_sec % 3600) / 60);
    int ss = (int)(day_sec % 60);

    char* out = (char*)malloc(40);
    if (!out) return "";
    snprintf(out, 40, "%04lld-%02d-%02dT%02d:%02d:%02d.%03lldZ",
             (long long)y, m, d, hh, mm, ss, (long long)rem_ms);
    return out;
}

static int parse_digits(const char* p, int count, int* out) {
    int val = 0;
    for (int i = 0; i < count; i++) {
        if (!isdigit((unsigned char)p[i])) return 0;
        val = val * 10 + (p[i] - '0');
    }
    *out = val;
    return 1;
}

int64_t arca_time_parse_iso8601(const char* s) {
    g_iso_ok = 0;
    g_iso_err[0] = '\0';
    if (!s || strlen(s) < 19) {
        snprintf(g_iso_err, sizeof(g_iso_err), "invalid ISO-8601 timestamp: '%s'", s ? s : "");
        return 0;
    }
    int y = 0, m = 0, d = 0, hh = 0, mm = 0, ss = 0;
    if (!parse_digits(s, 4, &y) || s[4] != '-' ||
        !parse_digits(s + 5, 2, &m) || s[7] != '-' ||
        !parse_digits(s + 8, 2, &d) ||
        (s[10] != 'T' && s[10] != 't' && s[10] != ' ') ||
        !parse_digits(s + 11, 2, &hh) || s[13] != ':' ||
        !parse_digits(s + 14, 2, &mm) || s[16] != ':' ||
        !parse_digits(s + 17, 2, &ss)) {
        snprintf(g_iso_err, sizeof(g_iso_err), "malformed ISO-8601 timestamp: '%s'", s);
        return 0;
    }
    if (m < 1 || m > 12 || d < 1 || d > days_in_month(y, m) || hh > 23 || mm > 59 || ss > 59) {
        snprintf(g_iso_err, sizeof(g_iso_err), "out-of-range ISO-8601 date/time: '%s'", s);
        return 0;
    }
    const char* p = s + 19;
    int64_t frac_ms = 0;
    if (*p == '.') {
        p++;
        int digits = 0;
        int64_t scale = 100;
        while (isdigit((unsigned char)*p)) {
            if (digits < 3) {
                frac_ms += (int64_t)(*p - '0') * scale;
                scale /= 10;
            }
            digits++;
            p++;
        }
        if (digits == 0) {
            snprintf(g_iso_err, sizeof(g_iso_err), "trailing dot in ISO-8601 timestamp: '%s'", s);
            return 0;
        }
    }
    int64_t tz_offset_ms = 0;
    if (*p == 'Z' || *p == 'z') {
        p++;
    } else if (*p == '+' || *p == '-') {
        int sign = (*p == '+') ? 1 : -1;
        p++;
        int tzh = 0, tzm = 0;
        if (!parse_digits(p, 2, &tzh) || p[2] != ':' || !parse_digits(p + 3, 2, &tzm) || tzh > 23 || tzm > 59) {
            snprintf(g_iso_err, sizeof(g_iso_err), "invalid ISO-8601 timezone offset: '%s'", s);
            return 0;
        }
        p += 5;
        tz_offset_ms = (int64_t)sign * ((int64_t)tzh * 3600LL + (int64_t)tzm * 60LL) * 1000LL;
    }
    if (*p != '\0') {
        snprintf(g_iso_err, sizeof(g_iso_err), "unexpected trailing characters in ISO-8601: '%s'", s);
        return 0;
    }

    int64_t days = days_from_civil(y, m, d);
    int64_t sec = days * 86400LL + (int64_t)hh * 3600LL + (int64_t)mm * 60LL + (int64_t)ss;
    g_iso_ok = 1;
    return sec * 1000LL + frac_ms - tz_offset_ms;
}
