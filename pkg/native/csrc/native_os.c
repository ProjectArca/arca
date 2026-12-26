// Real OS filesystem, subprocess capture (for Git/Explorer) & stdio JSON-RPC line loop for Arca `pkg/native`.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>

static char g_exec_buf[65536];
static char g_stdin_buf[16384];

int64_t arca_native_file_exists(const char *path) {
    if (!path) return 0;
    struct stat st;
    return (stat(path, &st) == 0) ? 1 : 0;
}

const char *arca_native_exec_capture(const char *cmd) {
    g_exec_buf[0] = '\0';
    if (!cmd) return g_exec_buf;
    FILE *fp = popen(cmd, "r");
    if (!fp) return g_exec_buf;
    size_t total = 0;
    while (total + 1 < sizeof(g_exec_buf)) {
        size_t n = fread(g_exec_buf + total, 1, sizeof(g_exec_buf) - 1 - total, fp);
        if (n == 0) break;
        total += n;
    }
    g_exec_buf[total] = '\0';
    pclose(fp);
    return g_exec_buf;
}

const char *arca_native_read_stdin_line(void) {
    if (!fgets(g_stdin_buf, sizeof(g_stdin_buf), stdin)) {
        return "";
    }
    size_t len = strlen(g_stdin_buf);
    while (len > 0 && (g_stdin_buf[len - 1] == '\n' || g_stdin_buf[len - 1] == '\r')) {
        g_stdin_buf[--len] = '\0';
    }
    return g_stdin_buf;
}

int64_t arca_native_write_stdout_line(const char *line) {
    if (!line) return 0;
    fputs(line, stdout);
    fputc('\n', stdout);
    fflush(stdout);
    return 1;
}
