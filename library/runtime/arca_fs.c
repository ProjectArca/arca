/* File-system helpers of the standard library that return a value of their own.
 *
 * The older `file_read`/`arca_fs_read_dir` hand out one shared buffer with a
 * fixed size; the functions here have neither limit, so two results can be
 * held at once and a large file is not cut off.
 */
#include <dirent.h>
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include "arca_runtime.h"

/* The whole file, or "" when it cannot be read. Check `arca_fs_is_file`
 * first to tell an empty file from a missing one. */
const char* arca_fs_read_file(const char* path) {
    if (!path) return "";
    FILE* f = fopen(path, "rb");
    if (!f) return "";
    struct stat st;
    if (fstat(fileno(f), &st) == 0 && S_ISREG(st.st_mode) && st.st_size >= 0) {
        size_t sz = (size_t)st.st_size;
        char* buf = (char*)arca_scratch_alloc(sz + 1);
        if (!buf) { fclose(f); return ""; }
        size_t n = sz > 0 ? fread(buf, 1, sz, f) : 0;
        fclose(f);
        buf[n] = '\0';
        return buf;
    }
    size_t cap = 4096, len = 0;
    char* buf = (char*)malloc(cap);
    if (!buf) { fclose(f); return ""; }
    for (;;) {
        if (len == cap - 1) {
            size_t bigger = cap * 2;
            char* grown = (char*)realloc(buf, bigger);
            if (!grown) { free(buf); fclose(f); return ""; }
            buf = grown;
            cap = bigger;
        }
        size_t n = fread(buf + len, 1, cap - 1 - len, f);
        len += n;
        if (n == 0) break;
    }
    int failed = ferror(f);
    fclose(f);
    if (failed) { free(buf); return ""; }
    buf[len] = '\0';
    return buf;
}

/* Fast metadata read: reads up to `head_bytes` from start + `tail_bytes` from end,
 * avoiding multi-megabyte reads when only top-level JSON metadata is needed. */
const char* arca_fs_read_head_tail(const char* path, int64_t head_bytes, int64_t tail_bytes) {
    if (!path) return "";
    if (head_bytes < 0) head_bytes = 0;
    if (tail_bytes < 0) tail_bytes = 0;
    FILE* f = fopen(path, "rb");
    if (!f) return "";
    struct stat st;
    if (fstat(fileno(f), &st) != 0 || !S_ISREG(st.st_mode) || st.st_size <= 0) {
        fclose(f);
        return "";
    }
    int64_t fsz = (int64_t)st.st_size;
    if (fsz <= head_bytes + tail_bytes) {
        char* buf = (char*)arca_scratch_alloc((size_t)fsz + 1);
        if (!buf) { fclose(f); return ""; }
        size_t n = fread(buf, 1, (size_t)fsz, f);
        fclose(f);
        buf[n] = '\0';
        return buf;
    }
    size_t total = (size_t)head_bytes + (size_t)tail_bytes + 4;
    char* buf = (char*)arca_scratch_alloc(total);
    if (!buf) { fclose(f); return ""; }
    size_t hlen = head_bytes > 0 ? fread(buf, 1, (size_t)head_bytes, f) : 0;
    buf[hlen++] = '\n';
    if (tail_bytes > 0 && fseeko(f, (off_t)(fsz - tail_bytes), SEEK_SET) == 0) {
        size_t tlen = fread(buf + hlen, 1, (size_t)tail_bytes, f);
        hlen += tlen;
    }
    fclose(f);
    buf[hlen] = '\0';
    return buf;
}

static int cmp_names(const void* a, const void* b) {
    return strcmp(*(const char* const*)a, *(const char* const*)b);
}

static void free_names(char** names, size_t count) {
    for (size_t i = 0; i < count; i++) free(names[i]);
    free(names);
}

/* The entries of the directory `path`, one per line, sorted, without "." and
 * "..". "" when the directory cannot be read (check `arca_fs_is_dir`). */
const char* arca_fs_list_dir(const char* path) {
    if (!path) return "";
    DIR* d = opendir(path);
    if (!d) return "";
    size_t count = 0, cap = 16, total = 1;
    char** names = (char**)malloc(cap * sizeof(char*));
    if (!names) { closedir(d); return ""; }
    struct dirent* entry;
    while ((entry = readdir(d)) != NULL) {
        const char* name = entry->d_name;
        if (strcmp(name, ".") == 0 || strcmp(name, "..") == 0) continue;
        if (count == cap) {
            char** grown = (char**)realloc(names, cap * 2 * sizeof(char*));
            if (!grown) { free_names(names, count); closedir(d); return ""; }
            names = grown;
            cap *= 2;
        }
        names[count] = strdup(name);
        if (!names[count]) { free_names(names, count); closedir(d); return ""; }
        total += strlen(name) + 1;
        count++;
    }
    closedir(d);
    qsort(names, count, sizeof(char*), cmp_names);
    char* out = (char*)arca_scratch_alloc(total + 1);
    if (!out) { free_names(names, count); return ""; }
    size_t len = 0;
    for (size_t i = 0; i < count; i++) {
        size_t n = strlen(names[i]);
        memcpy(out + len, names[i], n);
        len += n;
        out[len++] = '\n';
    }
    out[len] = '\0';
    free_names(names, count);
    return out;
}

int32_t arca_fs_is_file(const char* path) {
    struct stat st;
    if (!path || stat(path, &st) != 0) return 0;
    return S_ISREG(st.st_mode) ? 1 : 0;
}

int32_t arca_fs_is_dir(const char* path) {
    struct stat st;
    if (!path || stat(path, &st) != 0) return 0;
    return S_ISDIR(st.st_mode) ? 1 : 0;
}

/* Size in bytes, or -1 when `path` cannot be stat'ed. */
int64_t arca_fs_size(const char* path) {
    struct stat st;
    if (!path || stat(path, &st) != 0) return -1;
    return (int64_t)st.st_size;
}

/* The time `path` was last modified, in milliseconds since the epoch, or -1. */
int64_t arca_fs_modified_ms(const char* path) {
    struct stat st;
    if (!path || stat(path, &st) != 0) return -1;
#if defined(__APPLE__)
    return (int64_t)st.st_mtimespec.tv_sec * 1000 + st.st_mtimespec.tv_nsec / 1000000;
#else
    return (int64_t)st.st_mtim.tv_sec * 1000 + st.st_mtim.tv_nsec / 1000000;
#endif
}

static int make_one_dir(const char* path) {
    if (mkdir(path, 0755) == 0) return 0;
    return (errno == EEXIST && arca_fs_is_dir(path)) ? 0 : -1;
}

/* `mkdir -p`: creates `path` and every missing parent. 0 on success, -1 on
 * failure (a parent exists but is not a directory, or no permission). */
int32_t arca_fs_mkdir_all(const char* path) {
    if (!path || !*path) return -1;
    size_t n = strlen(path);
    char* copy = (char*)malloc(n + 1);
    if (!copy) return -1;
    memcpy(copy, path, n + 1);
    while (n > 1 && copy[n - 1] == '/') copy[--n] = '\0';
    for (size_t i = 1; i < n; i++) {
        if (copy[i] == '/') {
            copy[i] = '\0';
            int rc = make_one_dir(copy);
            copy[i] = '/';
            if (rc != 0) { free(copy); return -1; }
        }
    }
    int rc = (n > 0) ? make_one_dir(copy) : -1;
    free(copy);
    return rc;
}

/* Deletes an empty directory. 0 on success, -1 on failure. */
int32_t arca_fs_remove_dir(const char* path) {
    if (!path || rmdir(path) != 0) return -1;
    return 0;
}

static int is_sep(char c) { return c == '/'; }

/* The name part of `path`: the text after the last '/'. */
const char* arca_path_name(const char* path) {
    if (!path) return "";
    const char* slash = strrchr(path, '/');
    const char* name = slash ? slash + 1 : path;
    char* out = (char*)arca_scratch_alloc(strlen(name) + 1);
    if (!out) return "";
    strcpy(out, name);
    return out;
}

/* The directory part of `path` without its trailing '/', "." when `path` has
 * no directory part, and "" when `path` is "/" or empty. */
const char* arca_path_dir(const char* path) {
    if (!path || !*path) return "";
    size_t n = strlen(path);
    size_t lead = 0;
    while (lead < n && is_sep(path[lead])) lead++;
    if (lead == n) return "";                      /* "/" or "///" has no directory part */
    while (n > 0 && is_sep(path[n - 1])) n--;      /* ignore trailing separators */
    while (n > 0 && !is_sep(path[n - 1])) n--;     /* skip the name */
    while (n > 1 && is_sep(path[n - 1])) n--;      /* keep a leading "/" only */
    if (n == 0) return ".";
    char* out = (char*)arca_scratch_alloc(n + 1);
    if (!out) return "";
    memcpy(out, path, n);
    out[n] = '\0';
    return out;
}

/* The extension of the name part of `path` with its dot (".txt"), or "" when
 * the name has none. A name that starts with a dot (".gitignore") has none. */
const char* arca_path_ext(const char* path) {
    const char* name = path;
    if (!path) return "";
    const char* slash = strrchr(path, '/');
    if (slash) name = slash + 1;
    const char* dot = strrchr(name, '.');
    if (!dot || dot == name) return "";
    char* out = (char*)arca_scratch_alloc(strlen(dot) + 1);
    if (!out) return "";
    strcpy(out, dot);
    return out;
}

/* The name part of `path` without its extension. */
const char* arca_path_stem(const char* path) {
    if (!path) return "";
    const char* slash = strrchr(path, '/');
    const char* name = slash ? slash + 1 : path;
    const char* dot = strrchr(name, '.');
    size_t n = dot && dot != name ? (size_t)(dot - path) : strlen(path);
    char* out = (char*)arca_scratch_alloc(n + 1);
    if (!out) return "";
    memcpy(out, path, n);
    out[n] = '\0';
    return out;
}

/* `a` and `b` joined with one '/' between them, unless `a` already ends with
 * one or is empty. */
const char* arca_path_join_to(const char* a, const char* b) {
    if (!a) a = "";
    if (!b) b = "";
    size_t alen = strlen(a);
    const char* sep = (alen > 0 && a[alen - 1] != '/') ? "/" : "";
    return arca_str_join(arca_str_join(a, sep, ""), "", b);
}

/* 1 when `path` starts with '/'. */
int32_t arca_path_is_abs(const char* path) {
    return (path && path[0] == '/') ? 1 : 0;
}
