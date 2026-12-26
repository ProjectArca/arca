// POSIX termios raw-mode TTY + openpty() live shell bridge for Arca `pkg/native`.
#include <fcntl.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <termios.h>
#include <unistd.h>
#ifdef __APPLE__
#include <util.h>
#else
#include <pty.h>
#endif

static struct termios g_orig_termios;
static int g_raw_enabled = 0;

int64_t arca_native_term_enter_raw(void) {
    if (!isatty(STDIN_FILENO)) return 0;
    if (tcgetattr(STDIN_FILENO, &g_orig_termios) != 0) return 0;
    struct termios raw = g_orig_termios;
    raw.c_lflag &= (tcflag_t)~(ECHO | ICANON | ISIG | IEXTEN);
    raw.c_iflag &= (tcflag_t)~(IXON | ICRNL);
    raw.c_cc[VMIN] = 0;
    raw.c_cc[VTIME] = 1;
    if (tcsetattr(STDIN_FILENO, TCSAFLUSH, &raw) != 0) return 0;
    g_raw_enabled = 1;
    return 1;
}

int64_t arca_native_term_leave_raw(void) {
    if (!g_raw_enabled) return 0;
    tcsetattr(STDIN_FILENO, TCSAFLUSH, &g_orig_termios);
    g_raw_enabled = 0;
    return 1;
}

int64_t arca_native_term_cols(void) {
    struct winsize ws;
    if (ioctl(STDOUT_FILENO, TIOCGWINSZ, &ws) == 0 && ws.ws_col > 0) return (int64_t)ws.ws_col;
    return 80;
}

int64_t arca_native_term_rows(void) {
    struct winsize ws;
    if (ioctl(STDOUT_FILENO, TIOCGWINSZ, &ws) == 0 && ws.ws_row > 0) return (int64_t)ws.ws_row;
    return 24;
}

int64_t arca_native_pty_spawn(const char *shell, int64_t cols, int64_t rows) {
    int master_fd = -1;
    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    ws.ws_col = (unsigned short)(cols > 0 ? cols : 80);
    ws.ws_row = (unsigned short)(rows > 0 ? rows : 24);
    pid_t pid = forkpty(&master_fd, NULL, NULL, &ws);
    if (pid < 0) return -1;
    if (pid == 0) {
        const char *sh = (shell && shell[0]) ? shell : "/bin/zsh";
        execlp(sh, sh, (char *)NULL);
        _exit(127);
    }
    int flags = fcntl(master_fd, F_GETFL, 0);
    if (flags >= 0) fcntl(master_fd, F_SETFL, flags | O_NONBLOCK);
    return (int64_t)master_fd;
}

extern void *arca_scratch_alloc(size_t n);

int64_t arca_native_pty_write(int64_t fd, const char *data) {
    if (fd < 0 || !data) return -1;
    return (int64_t)write((int)fd, data, strlen(data));
}

const char *arca_native_pty_read(int64_t fd) {
    if (fd < 0) return "";
    char tmp[4096];
    ssize_t n = read((int)fd, tmp, sizeof(tmp) - 1);
    if (n <= 0) return "";
    char *out = (char *)arca_scratch_alloc((size_t)n + 1);
    if (!out) return "";
    memcpy(out, tmp, (size_t)n);
    out[n] = '\0';
    return out;
}

int64_t arca_native_pty_resize(int64_t fd, int64_t cols, int64_t rows) {
    if (fd < 0 || cols <= 0 || rows <= 0) return 0;
    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    ws.ws_col = (unsigned short)cols;
    ws.ws_row = (unsigned short)rows;
    return ioctl((int)fd, TIOCSWINSZ, &ws) == 0 ? 1 : 0;
}

void arca_native_pty_close(int64_t fd) {
    if (fd >= 0) close((int)fd);
}
