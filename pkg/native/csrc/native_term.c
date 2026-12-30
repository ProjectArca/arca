// POSIX termios raw-mode TTY + openpty() live shell + stateful VT100/ANSI screen emulator for Arca `pkg/native`.
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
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

// ─── Stateful VT100/ANSI Terminal Screen Emulator ────────────────────────────
// Handles CSI (`ESC [ ...`), OSC (`ESC ] ... BEL/ST`), charset (`ESC ( X`),
// carriage return line-overwrite (`\r`), backspace (`\x08`), clear screen,
// cursor addressing, and 256-line scrollback cleanly across split PTY reads.

#define VT_MAX_TERMS 32
#define VT_MAX_COLS 220
#define VT_MAX_ROWS 64
#define VT_SCROLLBACK 256

enum {
    VT_ST_NORMAL = 0,
    VT_ST_ESC = 1,
    VT_ST_CSI = 2,
    VT_ST_OSC = 3,
    VT_ST_OSC_ESC = 4,
    VT_ST_CHARSET = 5
};

typedef struct {
    int in_use;
    int fd;
    int cols;
    int rows;
    int cx;
    int cy;
    int state;
    char csi_buf[64];
    int csi_len;
    char screen[VT_MAX_ROWS][VT_MAX_COLS + 1];
    char scroll[VT_SCROLLBACK][VT_MAX_COLS + 1];
    int scroll_count;
    int scroll_head;
} VtTerm;

static VtTerm g_vt_terms[VT_MAX_TERMS];

static VtTerm *vt_find(int fd) {
    for (int i = 0; i < VT_MAX_TERMS; i++) {
        if (g_vt_terms[i].in_use && g_vt_terms[i].fd == fd) return &g_vt_terms[i];
    }
    return NULL;
}

static void vt_clear_row(VtTerm *t, int r) {
    if (r < 0 || r >= VT_MAX_ROWS) return;
    memset(t->screen[r], ' ', (size_t)t->cols);
    t->screen[r][t->cols] = '\0';
}

static void vt_reset_grid(VtTerm *t) {
    t->cx = 0;
    t->cy = 0;
    t->state = VT_ST_NORMAL;
    t->csi_len = 0;
    for (int r = 0; r < VT_MAX_ROWS; r++) vt_clear_row(t, r);
}

static VtTerm *vt_alloc(int fd, int cols, int rows) {
    VtTerm *t = vt_find(fd);
    if (!t) {
        for (int i = 0; i < VT_MAX_TERMS; i++) {
            if (!g_vt_terms[i].in_use) { t = &g_vt_terms[i]; break; }
        }
    }
    if (!t) return NULL;
    memset(t, 0, sizeof(*t));
    t->in_use = 1;
    t->fd = fd;
    t->cols = cols > 20 ? (cols < VT_MAX_COLS ? cols : VT_MAX_COLS) : 100;
    t->rows = rows > 4 ? (rows < VT_MAX_ROWS ? rows : VT_MAX_ROWS) : 20;
    vt_reset_grid(t);
    return t;
}

static void vt_scroll_up(VtTerm *t) {
    // Save top row to scrollback ring
    int slot = (t->scroll_head + t->scroll_count) % VT_SCROLLBACK;
    if (t->scroll_count == VT_SCROLLBACK) {
        t->scroll_head = (t->scroll_head + 1) % VT_SCROLLBACK;
    } else {
        t->scroll_count++;
    }
    memcpy(t->scroll[slot], t->screen[0], (size_t)t->cols + 1);
    for (int r = 0; r < t->rows - 1; r++) {
        memcpy(t->screen[r], t->screen[r + 1], (size_t)t->cols + 1);
    }
    vt_clear_row(t, t->rows - 1);
}

static void vt_newline(VtTerm *t) {
    if (t->cy + 1 < t->rows) {
        t->cy++;
    } else {
        vt_scroll_up(t);
    }
}

static void vt_parse_csi_params(const char *buf, int len, int *p0, int *p1) {
    *p0 = 0; *p1 = 0;
    int idx = 0;
    int val = 0;
    int has_digit = 0;
    for (int i = 0; i < len; i++) {
        char c = buf[i];
        if (c >= '0' && c <= '9') {
            val = val * 10 + (c - '0');
            has_digit = 1;
        } else if (c == ';') {
            if (idx == 0) *p0 = has_digit ? val : 0;
            else if (idx == 1) *p1 = has_digit ? val : 0;
            idx++;
            val = 0;
            has_digit = 0;
        }
    }
    if (idx == 0) *p0 = has_digit ? val : 0;
    else if (idx == 1) *p1 = has_digit ? val : 0;
}

static void vt_exec_csi(VtTerm *t, char final_ch) {
    int p0 = 0, p1 = 0;
    vt_parse_csi_params(t->csi_buf, t->csi_len, &p0, &p1);
    switch (final_ch) {
        case 'A': { // Cursor Up
            int n = p0 > 0 ? p0 : 1;
            t->cy -= n;
            if (t->cy < 0) t->cy = 0;
            break;
        }
        case 'B': { // Cursor Down
            int n = p0 > 0 ? p0 : 1;
            t->cy += n;
            if (t->cy >= t->rows) t->cy = t->rows - 1;
            break;
        }
        case 'C': { // Cursor Forward
            int n = p0 > 0 ? p0 : 1;
            t->cx += n;
            if (t->cx >= t->cols) t->cx = t->cols - 1;
            break;
        }
        case 'D': { // Cursor Back
            int n = p0 > 0 ? p0 : 1;
            t->cx -= n;
            if (t->cx < 0) t->cx = 0;
            break;
        }
        case 'G': { // Cursor Horizontal Absolute (1-based)
            int col = (p0 > 0 ? p0 - 1 : 0);
            if (col < 0) col = 0;
            if (col >= t->cols) col = t->cols - 1;
            t->cx = col;
            break;
        }
        case 'H':
        case 'f': { // Cursor Position (1-based row;col)
            int r = (p0 > 0 ? p0 - 1 : 0);
            int c = (p1 > 0 ? p1 - 1 : 0);
            if (r < 0) r = 0;
            if (r >= t->rows) r = t->rows - 1;
            if (c < 0) c = 0;
            if (c >= t->cols) c = t->cols - 1;
            t->cy = r;
            t->cx = c;
            break;
        }
        case 'J': { // Erase in Display
            if (p0 == 2 || p0 == 3) {
                for (int r = 0; r < t->rows; r++) vt_clear_row(t, r);
                if (p0 == 3) { t->scroll_count = 0; t->scroll_head = 0; }
            } else if (p0 == 0) {
                for (int c = t->cx; c < t->cols; c++) t->screen[t->cy][c] = ' ';
                for (int r = t->cy + 1; r < t->rows; r++) vt_clear_row(t, r);
            } else if (p0 == 1) {
                for (int r = 0; r < t->cy; r++) vt_clear_row(t, r);
                for (int c = 0; c <= t->cx && c < t->cols; c++) t->screen[t->cy][c] = ' ';
            }
            break;
        }
        case 'K': { // Erase in Line
            if (p0 == 0) {
                for (int c = t->cx; c < t->cols; c++) t->screen[t->cy][c] = ' ';
            } else if (p0 == 1) {
                for (int c = 0; c <= t->cx && c < t->cols; c++) t->screen[t->cy][c] = ' ';
            } else if (p0 == 2) {
                vt_clear_row(t, t->cy);
            }
            break;
        }
        case 'P': { // Delete Chars (DCH)
            int n = p0 > 0 ? p0 : 1;
            for (int c = t->cx; c < t->cols; c++) {
                t->screen[t->cy][c] = (c + n < t->cols) ? t->screen[t->cy][c + n] : ' ';
            }
            break;
        }
        case '@': { // Insert Blank Chars (ICH)
            int n = p0 > 0 ? p0 : 1;
            for (int c = t->cols - 1; c >= t->cx; c--) {
                t->screen[t->cy][c] = (c - n >= t->cx) ? t->screen[t->cy][c - n] : ' ';
            }
            break;
        }
        default:
            // SGR (`m`), private modes (`h`/`l`), etc. cleanly consumed
            break;
    }
}

static void vt_feed_bytes(VtTerm *t, const unsigned char *data, size_t n) {
    for (size_t i = 0; i < n; i++) {
        unsigned char b = data[i];
        switch (t->state) {
            case VT_ST_NORMAL:
                if (b == 0x1B) {
                    t->state = VT_ST_ESC;
                } else if (b == '\r') {
                    t->cx = 0;
                } else if (b == '\n') {
                    vt_newline(t);
                } else if (b == '\b') {
                    if (t->cx > 0) t->cx--;
                } else if (b == '\t') {
                    int next_tab = (t->cx / 8 + 1) * 8;
                    t->cx = next_tab < t->cols ? next_tab : t->cols - 1;
                } else if (b == 0x07 || b < 0x20) {
                    // Ignore BEL and other C0 control bytes
                } else if (b >= 0x20 && b < 0x7F) {
                    if (t->cx >= t->cols) {
                        t->cx = 0;
                        vt_newline(t);
                    }
                    t->screen[t->cy][t->cx++] = (char)b;
                } else if (b >= 0xC0) {
                    // UTF-8 leading byte: skip multi-byte continuation safely or emit ASCII fallback
                    // Store printable UTF-8 glyph space as clean ASCII substitute if non-ASCII
                    if (t->cx < t->cols) t->screen[t->cy][t->cx++] = ' ';
                }
                break;

            case VT_ST_ESC:
                if (b == '[') {
                    t->state = VT_ST_CSI;
                    t->csi_len = 0;
                } else if (b == ']') {
                    t->state = VT_ST_OSC;
                } else if (b == '(' || b == ')' || b == '*' || b == '+') {
                    t->state = VT_ST_CHARSET;
                } else if (b == 'M') {
                    if (t->cy > 0) t->cy--;
                    t->state = VT_ST_NORMAL;
                } else {
                    t->state = VT_ST_NORMAL;
                }
                break;

            case VT_ST_CHARSET:
                t->state = VT_ST_NORMAL;
                break;

            case VT_ST_CSI:
                if (b >= 0x40 && b <= 0x7E) {
                    t->csi_buf[t->csi_len] = '\0';
                    vt_exec_csi(t, (char)b);
                    t->state = VT_ST_NORMAL;
                } else if (t->csi_len < (int)sizeof(t->csi_buf) - 1) {
                    t->csi_buf[t->csi_len++] = (char)b;
                }
                break;

            case VT_ST_OSC:
                if (b == 0x07) {
                    t->state = VT_ST_NORMAL;
                } else if (b == 0x1B) {
                    t->state = VT_ST_OSC_ESC;
                }
                break;

            case VT_ST_OSC_ESC:
                t->state = VT_ST_NORMAL;
                break;
        }
    }
}

int64_t arca_native_pty_spawn_cwd(const char *shell, const char *cwd, int64_t cols, int64_t rows) {
    int master_fd = -1;
    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    int c = cols > 20 ? (int)cols : 100;
    int r = rows > 4 ? (int)rows : 20;
    ws.ws_col = (unsigned short)c;
    ws.ws_row = (unsigned short)r;
    pid_t pid = forkpty(&master_fd, NULL, NULL, &ws);
    if (pid < 0) return -1;
    if (pid == 0) {
        if (cwd && cwd[0]) {
            if (chdir(cwd) != 0) { /* ignore */ }
        }
        setenv("TERM", "xterm-256color", 1);
        setenv("COLORTERM", "truecolor", 1);
        setenv("PROMPT_EOL_MARK", "", 1);
        setenv("SHELL_SESSIONS_DISABLE", "1", 1);
        setenv("LC_ALL", "en_US.UTF-8", 1);
        const char *sh = (shell && shell[0]) ? shell : "/bin/zsh";
        execlp(sh, sh, "-l", (char *)NULL);
        _exit(127);
    }
    int flags = fcntl(master_fd, F_GETFL, 0);
    if (flags >= 0) fcntl(master_fd, F_SETFL, flags | O_NONBLOCK);
    vt_alloc(master_fd, c, r);
    return (int64_t)master_fd;
}

int64_t arca_native_pty_spawn(const char *shell, int64_t cols, int64_t rows) {
    return arca_native_pty_spawn_cwd(shell, "", cols, rows);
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
    VtTerm *t = vt_find((int)fd);
    if (t) vt_feed_bytes(t, (const unsigned char *)tmp, (size_t)n);
    char *out = (char *)arca_scratch_alloc((size_t)n + 1);
    if (!out) return "";
    memcpy(out, tmp, (size_t)n);
    out[n] = '\0';
    return out;
}

int64_t arca_native_pty_feed(int64_t fd) {
    if (fd < 0) return 0;
    VtTerm *t = vt_find((int)fd);
    if (!t) t = vt_alloc((int)fd, 100, 20);
    if (!t) return 0;
    unsigned char tmp[4096];
    int got_any = 0;
    for (int iter = 0; iter < 16; iter++) {
        ssize_t n = read((int)fd, tmp, sizeof(tmp));
        if (n <= 0) break;
        vt_feed_bytes(t, tmp, (size_t)n);
        got_any = 1;
    }
    return got_any;
}

static size_t vt_trimmed_len(const char *line, int max_cols) {
    int end = max_cols;
    while (end > 0 && line[end - 1] == ' ') end--;
    return (size_t)end;
}

const char *arca_native_pty_screen(int64_t fd) {
    VtTerm *t = vt_find((int)fd);
    if (!t) return "";
    // Determine last non-empty row on screen (at least up to cursor row cy)
    int last_row = t->cy;
    for (int r = t->rows - 1; r > last_row; r--) {
        if (vt_trimmed_len(t->screen[r], t->cols) > 0) { last_row = r; break; }
    }
    int sb_take = t->scroll_count > 80 ? 80 : t->scroll_count;
    int sb_start = (t->scroll_head + t->scroll_count - sb_take) % VT_SCROLLBACK;
    size_t cap = (size_t)(sb_take + last_row + 2) * (size_t)(t->cols + 2) + 16;
    char *out = (char *)arca_scratch_alloc(cap);
    if (!out) return "";
    size_t pos = 0;
    for (int i = 0; i < sb_take; i++) {
        const char *ln = t->scroll[(sb_start + i) % VT_SCROLLBACK];
        size_t len = vt_trimmed_len(ln, t->cols);
        memcpy(out + pos, ln, len);
        pos += len;
        out[pos++] = '\n';
    }
    for (int r = 0; r <= last_row && r < t->rows; r++) {
        const char *ln = t->screen[r];
        size_t len = vt_trimmed_len(ln, t->cols);
        if (r == t->cy && (size_t)t->cx > len) {
            len = (size_t)t->cx;
        }
        memcpy(out + pos, ln, len);
        pos += len;
        if (r < last_row) out[pos++] = '\n';
    }
    out[pos] = '\0';
    return out;
}

void arca_native_pty_clear(int64_t fd) {
    VtTerm *t = vt_find((int)fd);
    if (t) {
        t->scroll_count = 0;
        t->scroll_head = 0;
        vt_reset_grid(t);
    }
}

int64_t arca_native_pty_resize(int64_t fd, int64_t cols, int64_t rows) {
    if (fd < 0 || cols <= 0 || rows <= 0) return 0;
    VtTerm *t = vt_find((int)fd);
    if (t) {
        int nc = cols > 20 ? (cols < VT_MAX_COLS ? (int)cols : VT_MAX_COLS) : 80;
        int nr = rows > 4 ? (rows < VT_MAX_ROWS ? (int)rows : VT_MAX_ROWS) : 20;
        t->cols = nc;
        t->rows = nr;
        if (t->cx >= nc) t->cx = nc - 1;
        if (t->cy >= nr) t->cy = nr - 1;
    }
    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    ws.ws_col = (unsigned short)cols;
    ws.ws_row = (unsigned short)rows;
    return ioctl((int)fd, TIOCSWINSZ, &ws) == 0 ? 1 : 0;
}

void arca_native_pty_close(int64_t fd) {
    if (fd >= 0) {
        VtTerm *t = vt_find((int)fd);
        if (t) t->in_use = 0;
        close((int)fd);
    }
}
