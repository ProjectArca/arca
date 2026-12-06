#include "arca_runtime.h"
#include <string.h>
#include <stdlib.h>
#include <stdio.h>
#include <ctype.h>
#include <signal.h>
#include <unistd.h>
#include <sys/stat.h>
#include <dirent.h>

// std/fs wrappers
const char* file_read(const char* path) {
    static char buf[65536];
    if (!path) return "";
    FILE* f = fopen(path, "rb");
    if (!f) return "";
    size_t n = fread(buf, 1, sizeof(buf) - 1, f);
    fclose(f);
    buf[n] = 0;
    return buf;
}
int32_t file_write(const char* path, const char* data) {
    if (!path || !data) return -1;
    FILE* f = fopen(path, "wb");
    if (!f) return -1;
    size_t n = fwrite(data, 1, strlen(data), f);
    fclose(f);
    return (int32_t)n;
}
int32_t file_append(const char* path, const char* data) {
    if (!path || !data) return -1;
    FILE* f = fopen(path, "ab");
    if (!f) return -1;
    size_t n = fwrite(data, 1, strlen(data), f);
    fclose(f);
    return (int32_t)n;
}
int32_t file_exists(const char* path) { return access(path, F_OK) == 0 ? 1 : 0; }
int32_t file_copy(const char* src, const char* dst) {
    if (!src || !dst) return -1;
    FILE* s = fopen(src, "rb"); if (!s) return -1;
    FILE* d = fopen(dst, "wb"); if (!d) { fclose(s); return -1; }
    char buf[8192]; size_t n;
    while ((n = fread(buf, 1, sizeof(buf), s)) > 0) { fwrite(buf, 1, n, d); }
    fclose(s); fclose(d); return 0;
}
int32_t file_rename(const char* old, const char* new_) { return rename(old, new_) == 0 ? 0 : -1; }
int32_t file_remove(const char* path) { return remove(path) == 0 ? 0 : -1; }
int32_t file_mkdir(const char* path) { return mkdir(path, 0755) == 0 ? 0 : -1; }

int64_t arca_fs_open(const char* path, const char* mode) { return (int64_t)fopen(path, mode); }
int32_t arca_fs_close(int64_t handle) { return handle ? fclose((FILE*)handle) : -1; }
int32_t arca_fs_exists(const char* path) { return path && access(path, F_OK) == 0 ? 1 : 0; }
int32_t arca_fs_remove(const char* path) { return path && remove(path) == 0 ? 0 : -1; }
int64_t arca_fs_read(int64_t handle, void* buf, int64_t count) { return handle ? (int64_t)fread(buf, 1, (size_t)count, (FILE*)handle) : -1; }
int64_t arca_fs_write(int64_t handle, const char* data, int64_t count) { return handle ? (int64_t)fwrite(data, 1, (size_t)count, (FILE*)handle) : -1; }
int32_t arca_fs_rename(const char* old, const char* new_) { return (old && new_ && rename(old, new_) == 0) ? 0 : -1; }
int32_t arca_fs_copy(const char* src, const char* dst) { return file_copy(src, dst); }
int64_t arca_fs_metadata(const char* path) {
    if (!path) return 0;
    struct stat st;
    if (stat(path, &st) != 0) return 0;
    return (st.st_size & 0xFFFFFFFFFFFFLL) | ((int64_t)(st.st_mode & 0xFFFF) << 48);
}
int32_t arca_fs_mkdir(const char* path) { return path ? mkdir(path, 0755) : -1; }
int32_t arca_fs_rmdir(const char* path) { return path ? rmdir(path) : -1; }
const char* arca_fs_read_dir(const char* path) {
    if (!path) return "";
    DIR* d = opendir(path);
    if (!d) return "";
    static char buf[8192];
    buf[0] = 0;
    struct dirent* dir;
    while ((dir = readdir(d)) != NULL) {
        if (buf[0] != 0) strcat(buf, ",");
        strncat(buf, dir->d_name, sizeof(buf) - strlen(buf) - 1);
    }
    closedir(d);
    return buf;
}

// std/path wrappers
const char* arca_path_extension(const char* path) {
    if (!path) return "";
    const char* dot = strrchr(path, '.');
    return dot ? dot : "";
}
const char* arca_path_filename(const char* path) {
    if (!path) return "";
    const char* slash = strrchr(path, '/');
    return slash ? slash + 1 : path;
}
const char* arca_path_parent(const char* path) {
    if (!path || !*path) return "";
    static char buf[4096];
    strncpy(buf, path, sizeof(buf) - 1);
    buf[sizeof(buf) - 1] = 0;
    char* slash = strrchr(buf, '/');
    if (!slash) return "";
    *slash = 0;
    return buf;
}
const char* arca_path_join(const char* a, const char* b) {
    if (!a) a = "";
    if (!b) b = "";
    static _Thread_local char slots[8][4096];
    static _Thread_local int slot_idx = 0;
    char* buf = slots[slot_idx];
    slot_idx = (slot_idx + 1) & 7;
    size_t alen = strlen(a);
    int has_slash = alen > 0 && a[alen-1] == '/';
    snprintf(buf, 4096, "%s%s%s", a, has_slash ? "" : "/", b);
    return buf;
}
const char* arca_path_normalize(const char* path) {
    if (!path || !*path) return "/";
    static _Thread_local char slots[8][4096];
    static _Thread_local int slot_idx = 0;
    char* buf = slots[slot_idx];
    slot_idx = (slot_idx + 1) & 7;

    const char* seg_ptr[256];
    size_t seg_len[256];
    int nparts = 0;
    const char* p = path;
    while (*p) {
        while (*p == '/') p++;
        if (!*p) break;
        const char* next = strchr(p, '/');
        size_t slen = next ? (size_t)(next - p) : strlen(p);
        if (slen == 1 && p[0] == '.') {
            /* skip */
        } else if (slen == 2 && p[0] == '.' && p[1] == '.') {
            if (nparts > 0) nparts--;
        } else if (nparts < 256) {
            seg_ptr[nparts] = p;
            seg_len[nparts] = slen;
            nparts++;
        }
        p = next ? next + 1 : p + slen;
    }
    size_t pos = 0;
    buf[pos++] = '/';
    for (int i = 0; i < nparts; i++) {
        size_t slen = seg_len[i];
        size_t sep = (i < nparts - 1) ? 1 : 0;
        if (pos + slen + sep + 1 >= 4096) break;
        memcpy(buf + pos, seg_ptr[i], slen);
        pos += slen;
        if (sep) buf[pos++] = '/';
    }
    buf[pos] = '\0';
    return buf;
}

// std/encoding & net wrappers
const char* hex_encode(const char* data) {
    static _Thread_local char slots[8][8192];
    static _Thread_local int slot_idx = 0;
    if (!data) return "";
    char* buf = slots[slot_idx];
    slot_idx = (slot_idx + 1) & 7;
    static const char H[] = "0123456789abcdef";
    size_t j = 0;
    for (size_t i = 0; data[i] && j + 2 < 8192; i++) {
        unsigned char b = (unsigned char)data[i];
        buf[j++] = H[(b >> 4) & 0xF];
        buf[j++] = H[b & 0xF];
    }
    buf[j] = 0;
    return buf;
}
const char* urlencode(const char* data) {
    static _Thread_local char slots[8][8192];
    static _Thread_local int slot_idx = 0;
    if (!data) return "";
    char* buf = slots[slot_idx];
    slot_idx = (slot_idx + 1) & 7;
    size_t pos = 0;
    for (size_t i = 0; data[i] && pos + 4 < 8192; i++) {
        unsigned char c = (unsigned char)data[i];
        if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.')
            buf[pos++] = (char)c;
        else { snprintf(buf + pos, 8192 - pos, "%%%02X", c); pos += 3; }
    }
    buf[pos] = 0;
    return buf;
}
const char* urldecode(const char* data) {
    static _Thread_local char slots[8][8192];
    static _Thread_local int slot_idx = 0;
    if (!data) return "";
    char* buf = slots[slot_idx];
    slot_idx = (slot_idx + 1) & 7;
    size_t pos = 0;
    for (size_t i = 0; data[i] && pos < 8191; i++) {
        if (data[i] == '%' && isxdigit((unsigned char)data[i + 1]) && isxdigit((unsigned char)data[i + 2])) {
            char hx[3] = { data[i + 1], data[i + 2], '\0' };
            unsigned int c = (unsigned int)strtoul(hx, NULL, 16);
            if (c == 0) return ""; /* Reject %00 null-byte injection */
            buf[pos++] = (char)c;
            i += 2;
        } else {
            buf[pos++] = data[i];
        }
    }
    buf[pos] = 0;
    return buf;
}

int32_t tcp_listen(int32_t port) {
    signal(SIGPIPE, SIG_IGN);
    int fd = arca_net_socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = arca_net_htons((int16_t)port);
    addr.sin_addr.s_addr = 0;
    int opt = 1;
    arca_net_setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &opt, sizeof(opt));
    if (arca_net_bind(fd, &addr, sizeof(addr)) < 0) {
        arca_net_close(fd);
        return -1;
    }
    if (arca_net_listen(fd, 64) < 0) {
        arca_net_close(fd);
        return -1;
    }
    return fd;
}
int32_t tcp_accept(int32_t fd) {
    struct sockaddr_in client;
    socklen_t len = sizeof(client);
    return arca_net_accept(fd, &client, &len);
}
const char* tcp_recv(int32_t fd) {
    static char buf[65536];
    int n = arca_net_read(fd, buf, sizeof(buf) - 1);
    if (n <= 0) { buf[0] = 0; return buf; }
    buf[n] = 0;
    return buf;
}

// String & JSON extra helpers
const char* arca_json_stringify(const char* s) {
    if (!s) return "\"\"";
    static char buf[8192]; *buf = 0;
    char* w = buf; *w++ = '"';
    while (*s && (size_t)(w - buf) < sizeof(buf) - 4) {
        if (*s == '"' || *s == '\\') { *w++ = '\\'; *w++ = *s; }
        else if (*s == '\n') { *w++ = '\\'; *w++ = 'n'; }
        else if (*s == '\t') { *w++ = '\\'; *w++ = 't'; }
        else { *w++ = *s; }
        s++;
    }
    *w++ = '"'; *w = 0;
    return buf;
}
const char* arca_json_parse(const char* json_str, const char* key) {
    if (!json_str || !key) return "";
    static char buf[4096];
    char search_pattern[256];
    snprintf(search_pattern, sizeof(search_pattern), "\"%s\"", key);
    const char* pos = strstr(json_str, search_pattern);
    if (!pos) return "";
    const char* val = strchr(pos, ':');
    if (!val) return "";
    val++;
    while (*val == ' ' || *val == '\t') val++;
    if (*val == '"') {
        val++;
        const char* end = strchr(val, '"');
        if (end) {
            size_t len = (size_t)(end - val);
            if (len >= sizeof(buf)) len = sizeof(buf) - 1;
            strncpy(buf, val, len);
            buf[len] = 0;
            return buf;
        }
    }
    size_t len = 0;
    while (val[len] && val[len] != ',' && val[len] != '}' && val[len] != ']') len++;
    if (len >= sizeof(buf)) len = sizeof(buf) - 1;
    strncpy(buf, val, len);
    buf[len] = 0;
    return buf;
}
const char* arca_str_split(const char* s, const char* delim, int index) {
    if (!s || !delim || index < 0) return "";
    static _Thread_local char slots[16][4096];
    static _Thread_local int slot_idx = 0;
    size_t dlen = strlen(delim);
    if (dlen == 0) {
        if (index != 0) return "";
        char* buf = slots[slot_idx];
        slot_idx = (slot_idx + 1) & 15;
        strncpy(buf, s, 4095);
        buf[4095] = '\0';
        return buf;
    }
    const char* cur = s;
    int idx = 0;
    for (;;) {
        const char* hit = strstr(cur, delim);
        size_t span = hit ? (size_t)(hit - cur) : strlen(cur);
        if (idx == index) {
            char* buf = slots[slot_idx];
            slot_idx = (slot_idx + 1) & 15;
            size_t n = span < 4095 ? span : 4095;
            memcpy(buf, cur, n);
            buf[n] = '\0';
            return buf;
        }
        if (!hit) return "";
        cur = hit + dlen;
        idx++;
    }
}
const char* arca_str_replace(const char* s, const char* from, const char* to) {
    if (!s || !from || !to) return s ? s : "";
    static _Thread_local char slots[8][8192];
    static _Thread_local int slot_idx = 0;
    size_t from_len = strlen(from);
    if (from_len == 0) return s;
    char* result = slots[slot_idx];
    slot_idx = (slot_idx + 1) & 7;
    result[0] = 0;
    const char* p = s;
    while (*p) {
        if (strncmp(p, from, from_len) == 0) {
            strncat(result, to, 8191 - strlen(result));
            p += from_len;
        } else {
            size_t rlen = strlen(result);
            if (rlen < 8191) {
                result[rlen] = *p;
                result[rlen + 1] = 0;
            }
            p++;
        }
    }
    return result;
}
static const char* str_fill(const char* fmt, const char** args, int n) {
    if (!fmt) return "";
    for (int i = 0; i < n; i++) if (!args[i]) args[i] = "";
    size_t flen = strlen(fmt);
    size_t widest = 0;
    for (int i = 0; i < n; i++) { size_t l = strlen(args[i]); if (l > widest) widest = l; }
    if (widest > SIZE_MAX - 1 || (flen > 0 && (SIZE_MAX - 1) / (widest + 1) < flen)) return "";
    char* out = (char*)malloc(flen * (widest + 1) + 1);
    if (!out) return "";
    size_t o = 0, next = 0;
    for (size_t i = 0; fmt[i];) {
        if (fmt[i] == '{' && fmt[i + 1] == '{') { out[o++] = '{'; i += 2; continue; }
        if (fmt[i] == '}' && fmt[i + 1] == '}') { out[o++] = '}'; i += 2; continue; }
        if (fmt[i] == '{' && fmt[i + 1] == '}') {
            const char* a = args[next < (size_t)n ? next : (size_t)n - 1];
            size_t alen = strlen(a);
            memcpy(out + o, a, alen);
            o += alen;
            next++;
            i += 2;
            continue;
        }
        out[o++] = fmt[i++];
    }
    out[o] = 0;
    return out;
}
const char* arca_str_format(const char* fmt, const char* arg) { return str_fill(fmt, &arg, 1); }
const char* arca_str_format2(const char* fmt, const char* a, const char* b) {
    const char* args[2] = { a, b };
    return str_fill(fmt, args, 2);
}
const char* arca_f64_to_str(double v) {
    static _Thread_local char slots[16][64];
    static _Thread_local int idx = 0;
    char* buf = slots[idx];
    idx = (idx + 1) & 15;
    snprintf(buf, 64, "%.6g", v);
    return buf;
}
const char* arca_bool_to_str(int32_t v) {
    return v ? "true" : "false";
}
