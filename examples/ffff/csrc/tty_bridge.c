#include <ctype.h>
#include <errno.h>
#include <grp.h>
#include <limits.h>
#include <pwd.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/select.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>

extern const char* arca_str_copy(const char* s);

static struct termios g_orig_termios;
static int g_raw_active = 0;
static int g_have_orig = 0;
static int g_atexit_installed = 0;
static volatile sig_atomic_t g_resized = 0;
static volatile sig_atomic_t g_terminated = 0;

static void handle_sigwinch(int sig) {
    (void)sig;
    g_resized = 1;
}

static void handle_sigterm(int sig) {
    (void)sig;
    g_terminated = 1;
}

static void write_all_fd(int fd, const char* data, size_t len) {
    size_t off = 0;
    while (off < len) {
        ssize_t n = write(fd, data + off, len - off);
        if (n < 0) {
            if (errno == EINTR) continue;
            break;
        }
        off += (size_t)n;
    }
}

static void tty_atexit_restore(void) {
    if (g_raw_active && g_have_orig) {
        tcsetattr(STDIN_FILENO, TCSAFLUSH, &g_orig_termios);
        g_raw_active = 0;
        const char* reset_seq = "\x1b[?7h\x1b[?25h\x1b[;r\x1b[?1049l";
        write_all_fd(STDOUT_FILENO, reset_seq, strlen(reset_seq));
    }
}

int32_t ffff_tty_is_tty(void) {
    return (isatty(STDIN_FILENO) && isatty(STDOUT_FILENO)) ? 1 : 0;
}

int32_t ffff_tty_enter_raw(void) {
    if (!isatty(STDIN_FILENO)) return -1;
    if (!g_have_orig) {
        if (tcgetattr(STDIN_FILENO, &g_orig_termios) != 0) return -1;
        g_have_orig = 1;
    }
    if (!g_atexit_installed) {
        atexit(tty_atexit_restore);
        g_atexit_installed = 1;
    }

    struct termios raw = g_orig_termios;
    raw.c_lflag &= (tcflag_t)~(ICANON | ECHO | ISIG | IEXTEN);
    raw.c_iflag &= (tcflag_t)~(IXON | ICRNL);
    raw.c_cc[VMIN] = 1;
    raw.c_cc[VTIME] = 0;

    if (tcsetattr(STDIN_FILENO, TCSAFLUSH, &raw) != 0) return -1;
    g_raw_active = 1;

    struct sigaction sa_winch;
    memset(&sa_winch, 0, sizeof(sa_winch));
    sa_winch.sa_handler = handle_sigwinch;
    sigaction(SIGWINCH, &sa_winch, NULL);

    struct sigaction sa_term;
    memset(&sa_term, 0, sizeof(sa_term));
    sa_term.sa_handler = handle_sigterm;
    sigaction(SIGTERM, &sa_term, NULL);
    sigaction(SIGHUP, &sa_term, NULL);
    return 0;
}

int32_t ffff_tty_leave_raw(void) {
    if (g_raw_active && g_have_orig) {
        tcsetattr(STDIN_FILENO, TCSAFLUSH, &g_orig_termios);
        g_raw_active = 0;
    }
    return 0;
}

int64_t ffff_tty_rows(void) {
    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    if (ioctl(STDOUT_FILENO, TIOCGWINSZ, &ws) == 0 && ws.ws_row > 0) {
        return (int64_t)ws.ws_row;
    }
    if (ioctl(STDIN_FILENO, TIOCGWINSZ, &ws) == 0 && ws.ws_row > 0) {
        return (int64_t)ws.ws_row;
    }
    return 24;
}

int64_t ffff_tty_cols(void) {
    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    if (ioctl(STDOUT_FILENO, TIOCGWINSZ, &ws) == 0 && ws.ws_col > 0) {
        return (int64_t)ws.ws_col;
    }
    if (ioctl(STDIN_FILENO, TIOCGWINSZ, &ws) == 0 && ws.ws_col > 0) {
        return (int64_t)ws.ws_col;
    }
    return 80;
}

int32_t ffff_tty_take_resized(void) {
    if (g_resized) {
        g_resized = 0;
        return 1;
    }
    return 0;
}

int32_t ffff_tty_was_terminated(void) {
    return g_terminated ? 1 : 0;
}

void ffff_tty_write(const char* s) {
    if (!s) return;
    write_all_fd(STDOUT_FILENO, s, strlen(s));
}

static int wait_stdin_ms(int ms) {
    fd_set rfds;
    FD_ZERO(&rfds);
    FD_SET(STDIN_FILENO, &rfds);
    struct timeval tv;
    tv.tv_sec = ms / 1000;
    tv.tv_usec = (ms % 1000) * 1000;
    return select(STDIN_FILENO + 1, &rfds, NULL, NULL, &tv);
}

static int read_byte_timeout(unsigned char* out, int ms) {
    int ready = wait_stdin_ms(ms);
    if (ready <= 0) return ready;
    ssize_t n = read(STDIN_FILENO, out, 1);
    if (n <= 0) return -2;
    return 1;
}

const char* ffff_tty_read_key(void) {
    if (g_terminated) return "CTRL_C";
    if (g_resized) {
        g_resized = 0;
        return "RESIZE";
    }

    int ready = wait_stdin_ms(50);
    if (ready < 0) {
        if (g_terminated) return "CTRL_C";
        if (g_resized) {
            g_resized = 0;
            return "RESIZE";
        }
        return "";
    }
    if (ready == 0) {
        if (g_resized) {
            g_resized = 0;
            return "RESIZE";
        }
        return "";
    }

    unsigned char c = 0;
    ssize_t n = read(STDIN_FILENO, &c, 1);
    if (n <= 0) {
        if (n < 0 && errno == EINTR) {
            if (g_resized) {
                g_resized = 0;
                return "RESIZE";
            }
            return "";
        }
        return "EOF";
    }

    if (c == 0x03) return "CTRL_C";
    if (c == 0x04) return "EOF";
    if (c == '\r' || c == '\n') return "ENTER";
    if (c == 0x7f || c == 0x08) return "BS";
    if (c == '\t') return "TAB";

    if (c == 0x1b) {
        unsigned char b1 = 0;
        if (read_byte_timeout(&b1, 25) != 1) {
            return "ESC";
        }
        if (b1 == '[' || b1 == 'O') {
            unsigned char b2 = 0;
            if (read_byte_timeout(&b2, 25) != 1) {
                return "ESC";
            }
            if (b2 == 'A') return "UP";
            if (b2 == 'B') return "DOWN";
            if (b2 == 'C') return "RIGHT";
            if (b2 == 'D') return "LEFT";
            if (b2 == 'H') return "HOME";
            if (b2 == 'F') return "END";
            if (b2 == '5' || b2 == '6' || b2 == '3') {
                unsigned char tilde = 0;
                read_byte_timeout(&tilde, 15);
                if (b2 == '5') return "PGUP";
                if (b2 == '6') return "PGDN";
                if (b2 == '3') return "DEL";
            }
            // Drain any remaining CSI parameter bytes up to final byte.
            if (b1 == '[') {
                unsigned char tmp = b2;
                int guard = 0;
                while ((tmp < 0x40 || tmp > 0x7e) && guard < 16) {
                    if (read_byte_timeout(&tmp, 10) != 1) break;
                    guard++;
                }
            }
            return "ESC";
        }
        return "ESC";
    }

    // Handle UTF-8 multi-byte characters cleanly.
    char buf[8];
    int len = 1;
    buf[0] = (char)c;
    if ((c & 0xE0) == 0xC0) len = 2;
    else if ((c & 0xF0) == 0xE0) len = 3;
    else if ((c & 0xF8) == 0xF0) len = 4;

    for (int i = 1; i < len; i++) {
        unsigned char cont = 0;
        if (read_byte_timeout(&cont, 10) != 1) {
            len = i;
            break;
        }
        buf[i] = (char)cont;
    }
    buf[len] = '\0';
    return arca_str_copy(buf);
}

/* ---- POSIX FS Metadata & Process Helpers -------------------------------- */

int32_t ffff_chdir(const char* path) {
    if (!path || !*path) return -1;
    return chdir(path) == 0 ? 0 : -1;
}

const char* ffff_realpath(const char* path) {
    if (!path || !*path) return "";
    char resolved[PATH_MAX];
    if (realpath(path, resolved) != NULL) {
        return arca_str_copy(resolved);
    }
    return arca_str_copy(path);
}

/*
 * Returns file entry kind using lstat + stat:
 *   0 = missing
 *   1 = directory
 *   2 = regular file
 *   3 = executable regular file
 *   4 = symbolic link (to file / valid target)
 *   5 = broken symbolic link
 *   6 = block device
 *   7 = char device
 *   8 = fifo / named pipe
 *   9 = socket
 *  10 = symbolic link to directory
 */
int64_t ffff_lstat_kind(const char* path) {
    if (!path || !*path) return 0;
    struct stat lst;
    if (lstat(path, &lst) != 0) return 0;

    if (S_ISLNK(lst.st_mode)) {
        struct stat st;
        if (stat(path, &st) != 0) return 5;
        if (S_ISDIR(st.st_mode)) return 10;
        return 4;
    }
    if (S_ISDIR(lst.st_mode)) return 1;
    if (S_ISBLK(lst.st_mode)) return 6;
    if (S_ISCHR(lst.st_mode)) return 7;
    if (S_ISFIFO(lst.st_mode)) return 8;
    if (S_ISSOCK(lst.st_mode)) return 9;
    if (S_ISREG(lst.st_mode)) {
        if ((lst.st_mode & 0111) != 0 || access(path, X_OK) == 0) return 3;
        return 2;
    }
    return 2;
}

int32_t ffff_is_writable(const char* path) {
    if (!path || !*path) return 0;
    return access(path, W_OK) == 0 ? 1 : 0;
}

/* Toggle executable bits on regular file. Returns 1 if set +x, 0 if unset -x, -1 on error. */
int32_t ffff_toggle_exec(const char* path) {
    if (!path || !*path) return -1;
    struct stat st;
    if (stat(path, &st) != 0 || !S_ISREG(st.st_mode)) return -1;
    if ((st.st_mode & 0111) != 0) {
        if (chmod(path, st.st_mode & (mode_t)~0111) != 0) return -1;
        return 0;
    } else {
        if (chmod(path, st.st_mode | 0111) != 0) return -1;
        return 1;
    }
}

static void format_mode(mode_t m, char out[11]) {
    out[0] = S_ISDIR(m) ? 'd' : S_ISLNK(m) ? 'l' : S_ISBLK(m) ? 'b' :
             S_ISCHR(m) ? 'c' : S_ISFIFO(m) ? 'p' : S_ISSOCK(m) ? 's' : '-';
    out[1] = (m & S_IRUSR) ? 'r' : '-';
    out[2] = (m & S_IWUSR) ? 'w' : '-';
    out[3] = (m & S_IXUSR) ? 'x' : '-';
    out[4] = (m & S_IRGRP) ? 'r' : '-';
    out[5] = (m & S_IWGRP) ? 'w' : '-';
    out[6] = (m & S_IXGRP) ? 'x' : '-';
    out[7] = (m & S_IROTH) ? 'r' : '-';
    out[8] = (m & S_IWOTH) ? 'w' : '-';
    out[9] = (m & S_IXOTH) ? 'x' : '-';
    out[10] = '\0';
}

static void format_human_size(int64_t bytes, char* out, size_t cap) {
    const char* units[] = {"B", "KiB", "MiB", "GiB", "TiB"};
    double val = (double)bytes;
    int u = 0;
    while (val >= 1024.0 && u < 4) {
        val /= 1024.0;
        u++;
    }
    if (u == 0) {
        snprintf(out, cap, "%lld B", (long long)bytes);
    } else {
        snprintf(out, cap, "%.1f %s", val, units[u]);
    }
}

const char* ffff_stat_summary(const char* path) {
    if (!path || !*path) return "error: empty path";
    struct stat st;
    if (lstat(path, &st) != 0) return "error: cannot stat file";

    char mode_str[11];
    format_mode(st.st_mode, mode_str);

    char size_human[64];
    format_human_size((int64_t)st.st_size, size_human, sizeof(size_human));

    struct passwd* pw = getpwuid(st.st_uid);
    struct group* gr = getgrgid(st.st_gid);
    const char* user = pw ? pw->pw_name : "?";
    const char* group = gr ? gr->gr_name : "?";

    char mtime_str[64];
    struct tm tm_buf;
    localtime_r(&st.st_mtime, &tm_buf);
    strftime(mtime_str, sizeof(mtime_str), "%Y-%m-%d %H:%M:%S", &tm_buf);

    char link_info[PATH_MAX + 32];
    link_info[0] = '\0';
    if (S_ISLNK(st.st_mode)) {
        char target[PATH_MAX];
        ssize_t n = readlink(path, target, sizeof(target) - 1);
        if (n >= 0) {
            target[n] = '\0';
            snprintf(link_info, sizeof(link_info), "\nTarget:      %s", target);
        }
    }

    char out[PATH_MAX + 1024];
    snprintf(out, sizeof(out),
        "File:        %s\n"
        "Type/Mode:   %s (0%04o)\n"
        "Owner:       %s:%s\n"
        "Size:        %lld bytes (%s)\n"
        "Modified:    %s%s\n"
        "Inode:       %llu  Links: %lu\n",
        path,
        mode_str, (unsigned)(st.st_mode & 07777),
        user, group,
        (long long)st.st_size, size_human,
        mtime_str, link_info,
        (unsigned long long)st.st_ino, (unsigned long)st.st_nlink
    );
    return arca_str_copy(out);
}

/* Safely single-quote a string for /bin/sh: abc'def -> 'abc'\''def' */
const char* ffff_shell_quote(const char* s) {
    if (!s) return "''";
    size_t len = strlen(s);
    size_t cap = len * 4 + 4;
    char* buf = (char*)malloc(cap);
    if (!buf) return "''";
    size_t o = 0;
    buf[o++] = '\'';
    for (size_t i = 0; i < len; i++) {
        if (s[i] == '\'') {
            buf[o++] = '\'';
            buf[o++] = '\\';
            buf[o++] = '\'';
            buf[o++] = '\'';
        } else {
            buf[o++] = s[i];
        }
    }
    buf[o++] = '\'';
    buf[o] = '\0';
    const char* res = arca_str_copy(buf);
    free(buf);
    return res;
}
