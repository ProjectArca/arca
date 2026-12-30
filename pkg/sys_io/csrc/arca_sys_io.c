/* First-party non-blocking OS I/O, kqueue/epoll poller, Unix domain sockets,
 * safe O_NOFOLLOW static file I/O, posix_spawn supervision & binary SysBuf for Arca (`pkg/sys_io`).
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif

#include <arpa/inet.h>
#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <signal.h>
#include <spawn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/types.h>
#include <sys/uio.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#if defined(__APPLE__) || defined(__FreeBSD__) || defined(__OpenBSD__) || defined(__NetBSD__)
#define ARCA_USE_KQUEUE 1
#include <sys/event.h>
#else
#define ARCA_USE_EPOLL 1
#include <sys/epoll.h>
#endif

extern char **environ;

static int g_last_errno = 0;

int32_t arca_sys_last_errno(void) {
    return (int32_t)g_last_errno;
}

/* =========================================================================
 * 1. Binary-safe, O(1)-consume reusable byte buffer (SysBuf)
 * ========================================================================= */

typedef struct {
    uint8_t *data;
    size_t head;
    size_t tail;
    size_t cap;
} SysBuf;

static int sysbuf_ensure_tail(SysBuf *b, size_t add) {
    if (!b) return 0;
    if (b->head > 0 && b->head == b->tail) {
        b->head = 0;
        b->tail = 0;
    }
    if (b->cap - b->tail >= add) return 1;
    size_t cur_len = b->tail - b->head;
    if (b->head > 0 && b->cap - cur_len >= add) {
        if (cur_len > 0) memmove(b->data, b->data + b->head, cur_len);
        b->head = 0;
        b->tail = cur_len;
        return 1;
    }
    size_t need = cur_len + add;
    size_t ncap = b->cap == 0 ? 4096 : b->cap;
    while (ncap < need) {
        if (ncap > (SIZE_MAX / 2)) { ncap = need; break; }
        ncap *= 2;
    }
    if (b->head > 0 && cur_len > 0) {
        memmove(b->data, b->data + b->head, cur_len);
        b->head = 0;
        b->tail = cur_len;
    } else if (b->head > 0) {
        b->head = 0;
        b->tail = 0;
    }
    uint8_t *nd = (uint8_t *)realloc(b->data, ncap);
    if (!nd) return 0;
    b->data = nd;
    b->cap = ncap;
    return 1;
}

int64_t arca_sys_buf_new(int64_t initial_cap) {
    SysBuf *b = (SysBuf *)calloc(1, sizeof(SysBuf));
    if (!b) return 0;
    if (initial_cap > 0) {
        b->data = (uint8_t *)malloc((size_t)initial_cap);
        if (!b->data) { free(b); return 0; }
        b->cap = (size_t)initial_cap;
    }
    return (int64_t)(intptr_t)b;
}

void arca_sys_buf_free(int64_t h) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b) return;
    free(b->data);
    free(b);
}

void arca_sys_buf_clear(int64_t h) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b) return;
    b->head = 0;
    b->tail = 0;
}

int64_t arca_sys_buf_len(int64_t h) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b) return 0;
    return (int64_t)(b->tail - b->head);
}

const uint8_t *arca_sys_buf_data(int64_t h) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b || !b->data) return NULL;
    return b->data + b->head;
}

int64_t arca_sys_buf_append_bytes(int64_t h, const uint8_t *src, int64_t len) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b || !src || len <= 0) return 0;
    if (!sysbuf_ensure_tail(b, (size_t)len)) return -1;
    memcpy(b->data + b->tail, src, (size_t)len);
    b->tail += (size_t)len;
    return len;
}

void arca_sys_buf_consume(int64_t h, int64_t n) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b || n <= 0) return;
    size_t len = b->tail - b->head;
    if ((size_t)n >= len) {
        b->head = 0;
        b->tail = 0;
    } else {
        b->head += (size_t)n;
        if (b->head >= 65536 && b->head * 2 >= b->cap) {
            size_t rem = b->tail - b->head;
            memmove(b->data, b->data + b->head, rem);
            b->head = 0;
            b->tail = rem;
        }
    }
}

int64_t arca_sys_buf_append_str(int64_t h, const char *s) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b || !s) return 0;
    size_t n = strlen(s);
    if (n == 0) return 0;
    if (!sysbuf_ensure_tail(b, n)) return -1;
    memcpy(b->data + b->tail, s, n);
    b->tail += n;
    return (int64_t)n;
}

int64_t arca_sys_buf_append_buf(int64_t dst_h, int64_t src_h, int64_t off, int64_t len) {
    SysBuf *d = (SysBuf *)(intptr_t)dst_h;
    SysBuf *s = (SysBuf *)(intptr_t)src_h;
    if (!d || !s || len <= 0 || off < 0) return 0;
    size_t slen = s->tail - s->head;
    if ((size_t)off >= slen) return 0;
    size_t avail = slen - (size_t)off;
    size_t copy_n = (size_t)len < avail ? (size_t)len : avail;
    if (!sysbuf_ensure_tail(d, copy_n)) return -1;
    memcpy(d->data + d->tail, s->data + s->head + (size_t)off, copy_n);
    d->tail += copy_n;
    return (int64_t)copy_n;
}

int32_t arca_sys_buf_at(int64_t h, int64_t idx) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b || idx < 0) return -1;
    size_t len = b->tail - b->head;
    if ((size_t)idx >= len) return -1;
    return (int32_t)b->data[b->head + (size_t)idx];
}

int64_t arca_sys_buf_find(int64_t h, int64_t start, const char *needle) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b || !needle) return -1;
    size_t nlen = strlen(needle);
    size_t blen = b->tail - b->head;
    if (start < 0 || (size_t)start > blen) return -1;
    if (nlen == 0) return start;
    if (nlen > blen - (size_t)start) return -1;
    const uint8_t *hay = b->data + b->head + (size_t)start;
    size_t hlen = blen - (size_t)start;
    const uint8_t *found = (const uint8_t *)memmem(hay, hlen, needle, nlen);
    if (!found) return -1;
    return (int64_t)(found - (b->data + b->head));
}

#define ARCA_SLICE_RING_CAP (256 * 1024)
static char g_slice_ring[ARCA_SLICE_RING_CAP];
static size_t g_slice_ring_pos = 0;

const char *arca_sys_buf_slice_str(int64_t h, int64_t start, int64_t end) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b) return "";
    size_t blen = b->tail - b->head;
    if (start < 0) start = 0;
    if (end < 0) end = 0;
    if ((size_t)start > blen) start = (int64_t)blen;
    if ((size_t)end > blen) end = (int64_t)blen;
    if (end <= start) return "";
    size_t n = (size_t)(end - start);
    if (n + 1 >= ARCA_SLICE_RING_CAP) {
        char *out = (char *)malloc(n + 1);
        if (!out) return "";
        memcpy(out, b->data + b->head + (size_t)start, n);
        out[n] = '\0';
        return out;
    }
    if (g_slice_ring_pos + n + 1 > ARCA_SLICE_RING_CAP) {
        g_slice_ring_pos = 0;
    }
    char *out = g_slice_ring + g_slice_ring_pos;
    memcpy(out, b->data + b->head + (size_t)start, n);
    out[n] = '\0';
    g_slice_ring_pos += n + 1;
    return out;
}

int32_t arca_sys_buf_equals_ci(int64_t h, int64_t start, int64_t end, const char *lit) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b || !lit) return 0;
    size_t blen = b->tail - b->head;
    if (start < 0 || end < start || (size_t)end > blen) return 0;
    size_t n = (size_t)(end - start);
    if (strlen(lit) != n) return 0;
    const uint8_t *p = b->data + b->head + (size_t)start;
    for (size_t i = 0; i < n; i++) {
        if (tolower((unsigned char)p[i]) != tolower((unsigned char)lit[i])) return 0;
    }
    return 1;
}

int64_t arca_sys_buf_read_fd(int32_t fd, int64_t h, int64_t max_bytes) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b || fd < 0 || max_bytes <= 0) return -2;
    if (!sysbuf_ensure_tail(b, (size_t)max_bytes)) return -2;
    ssize_t n;
    do {
        n = read(fd, b->data + b->tail, (size_t)max_bytes);
    } while (n < 0 && errno == EINTR);
    if (n > 0) {
        b->tail += (size_t)n;
        return (int64_t)n;
    }
    if (n == 0) return 0;
    g_last_errno = errno;
    if (errno == EAGAIN || errno == EWOULDBLOCK) return -1;
    return -2;
}

int64_t arca_sys_buf_write_fd(int32_t fd, int64_t h, int64_t max_bytes) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b || fd < 0) return -2;
    size_t avail = b->tail - b->head;
    if (avail == 0) return 0;
    size_t to_write = (max_bytes > 0 && (size_t)max_bytes < avail) ? (size_t)max_bytes : avail;
    ssize_t n;
    do {
        n = write(fd, b->data + b->head, to_write);
    } while (n < 0 && errno == EINTR);
    if (n > 0) {
        arca_sys_buf_consume(h, (int64_t)n);
        return (int64_t)n;
    }
    if (n == 0) return 0;
    g_last_errno = errno;
    if (errno == EAGAIN || errno == EWOULDBLOCK) return -1;
    return -2;
}

int64_t arca_sys_buf_writev2_fd(int32_t fd, int64_t h1, int64_t off1, int64_t len1,
                                int64_t h2, int64_t off2, int64_t len2) {
    if (fd < 0) return -2;
    SysBuf *b1 = (SysBuf *)(intptr_t)h1;
    SysBuf *b2 = (SysBuf *)(intptr_t)h2;
    struct iovec iov[2];
    int iovcnt = 0;
    if (b1 && len1 > 0 && off1 >= 0) {
        size_t a1 = b1->tail - b1->head;
        if ((size_t)off1 < a1) {
            size_t n1 = (size_t)len1;
            if (n1 > a1 - (size_t)off1) n1 = a1 - (size_t)off1;
            iov[iovcnt].iov_base = b1->data + b1->head + (size_t)off1;
            iov[iovcnt].iov_len = n1;
            iovcnt++;
        }
    }
    if (b2 && len2 > 0 && off2 >= 0) {
        size_t a2 = b2->tail - b2->head;
        if ((size_t)off2 < a2) {
            size_t n2 = (size_t)len2;
            if (n2 > a2 - (size_t)off2) n2 = a2 - (size_t)off2;
            iov[iovcnt].iov_base = b2->data + b2->head + (size_t)off2;
            iov[iovcnt].iov_len = n2;
            iovcnt++;
        }
    }
    if (iovcnt == 0) return 0;
    ssize_t n;
    do {
        n = writev(fd, iov, iovcnt);
    } while (n < 0 && errno == EINTR);
    if (n >= 0) return (int64_t)n;
    g_last_errno = errno;
    if (errno == EAGAIN || errno == EWOULDBLOCK) return -1;
    return -2;
}

int64_t arca_sys_buf_pread_fd(int32_t fd, int64_t h, int64_t max_bytes, int64_t offset) {
    SysBuf *b = (SysBuf *)(intptr_t)h;
    if (!b || fd < 0 || max_bytes <= 0 || offset < 0) return -2;
    if (!sysbuf_ensure_tail(b, (size_t)max_bytes)) return -2;
    ssize_t n;
    do {
        n = pread(fd, b->data + b->tail, (size_t)max_bytes, (off_t)offset);
    } while (n < 0 && errno == EINTR);
    if (n > 0) {
        b->tail += (size_t)n;
        return (int64_t)n;
    }
    if (n == 0) return 0;
    g_last_errno = errno;
    return -2;
}

int64_t arca_sys_buf_read_file_all(int32_t fd, int64_t max_bytes) {
    if (fd < 0 || max_bytes < 0) return 0;
    struct stat st;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)) return 0;
    if (st.st_size > max_bytes) return 0;
    int64_t h = arca_sys_buf_new(st.st_size > 0 ? st.st_size : 1);
    if (!h) return 0;
    size_t off = 0;
    while (off < (size_t)st.st_size) {
        int64_t r = arca_sys_buf_pread_fd(fd, h, (int64_t)((size_t)st.st_size - off), (int64_t)off);
        if (r <= 0) {
            arca_sys_buf_free(h);
            return 0;
        }
        off += (size_t)r;
    }
    return h;
}

/* =========================================================================
 * 2. Non-blocking Poller (kqueue on macOS/BSD, epoll on Linux)
 * ========================================================================= */

#define ARCA_MAX_POLLERS 16
#define ARCA_POLL_BATCH 256
#define ARCA_MAX_TRACKED_FDS 4096

typedef struct {
    int in_use;
    int fd;
    int last_count;
    int64_t ev_tokens[ARCA_POLL_BATCH];
    int32_t ev_flags[ARCA_POLL_BATCH];
    uint8_t fd_mask[ARCA_MAX_TRACKED_FDS];
} ArcaPoller;

static ArcaPoller g_pollers[ARCA_MAX_POLLERS];

int32_t arca_sys_poll_create(void) {
    for (int i = 1; i < ARCA_MAX_POLLERS; i++) {
        if (!g_pollers[i].in_use) {
            memset(&g_pollers[i], 0, sizeof(ArcaPoller));
#ifdef ARCA_USE_KQUEUE
            int pfd = kqueue();
#else
            int pfd = epoll_create1(EPOLL_CLOEXEC);
#endif
            if (pfd < 0) { g_last_errno = errno; return -1; }
#ifdef ARCA_USE_KQUEUE
            fcntl(pfd, F_SETFD, FD_CLOEXEC);
#endif
            g_pollers[i].in_use = 1;
            g_pollers[i].fd = pfd;
            return (int32_t)i;
        }
    }
    return -1;
}

void arca_sys_poll_close(int32_t pid) {
    if (pid <= 0 || pid >= ARCA_MAX_POLLERS || !g_pollers[pid].in_use) return;
    close(g_pollers[pid].fd);
    g_pollers[pid].in_use = 0;
    g_pollers[pid].fd = -1;
}

int32_t arca_sys_poll_set(int32_t pid, int32_t fd, int64_t token, int32_t mask) {
    if (pid <= 0 || pid >= ARCA_MAX_POLLERS || !g_pollers[pid].in_use || fd < 0) return -1;
    ArcaPoller *p = &g_pollers[pid];
    uint8_t prev = (fd < ARCA_MAX_TRACKED_FDS) ? p->fd_mask[fd] : 3;
    uint8_t next = (uint8_t)(mask & 3);
#ifdef ARCA_USE_KQUEUE
    struct kevent ch[2];
    int nch = 0;
    if ((next & 1) && !(prev & 1)) {
        EV_SET(&ch[nch++], (uintptr_t)fd, EVFILT_READ, EV_ADD | EV_ENABLE, 0, 0, (void *)(intptr_t)token);
    } else if (!(next & 1) && (prev & 1)) {
        EV_SET(&ch[nch++], (uintptr_t)fd, EVFILT_READ, EV_DELETE, 0, 0, NULL);
    } else if ((next & 1) && (prev & 1)) {
        EV_SET(&ch[nch++], (uintptr_t)fd, EVFILT_READ, EV_ADD | EV_ENABLE, 0, 0, (void *)(intptr_t)token);
    }
    if ((next & 2) && !(prev & 2)) {
        EV_SET(&ch[nch++], (uintptr_t)fd, EVFILT_WRITE, EV_ADD | EV_ENABLE, 0, 0, (void *)(intptr_t)token);
    } else if (!(next & 2) && (prev & 2)) {
        EV_SET(&ch[nch++], (uintptr_t)fd, EVFILT_WRITE, EV_DELETE, 0, 0, NULL);
    } else if ((next & 2) && (prev & 2)) {
        EV_SET(&ch[nch++], (uintptr_t)fd, EVFILT_WRITE, EV_ADD | EV_ENABLE, 0, 0, (void *)(intptr_t)token);
    }
    if (nch > 0) {
        if (kevent(p->fd, ch, nch, NULL, 0, NULL) < 0) {
            g_last_errno = errno;
            if (next != 0) return -1;
        }
    }
#else
    struct epoll_event ev;
    memset(&ev, 0, sizeof(ev));
    ev.data.u64 = (uint64_t)token;
    if (next & 1) ev.events |= EPOLLIN;
    if (next & 2) ev.events |= EPOLLOUT;
    if (next == 0) {
        if (prev != 0) {
            epoll_ctl(p->fd, EPOLL_CTL_DEL, fd, NULL);
        }
    } else if (prev == 0) {
        if (epoll_ctl(p->fd, EPOLL_CTL_ADD, fd, &ev) < 0) {
            if (errno == EEXIST) {
                if (epoll_ctl(p->fd, EPOLL_CTL_MOD, fd, &ev) < 0) { g_last_errno = errno; return -1; }
            } else { g_last_errno = errno; return -1; }
        }
    } else {
        if (epoll_ctl(p->fd, EPOLL_CTL_MOD, fd, &ev) < 0) {
            if (errno == ENOENT) {
                if (epoll_ctl(p->fd, EPOLL_CTL_ADD, fd, &ev) < 0) { g_last_errno = errno; return -1; }
            } else { g_last_errno = errno; return -1; }
        }
    }
#endif
    if (fd < ARCA_MAX_TRACKED_FDS) p->fd_mask[fd] = next;
    return 0;
}

int32_t arca_sys_poll_wait(int32_t pid, int32_t timeout_ms) {
    if (pid <= 0 || pid >= ARCA_MAX_POLLERS || !g_pollers[pid].in_use) return -1;
    ArcaPoller *p = &g_pollers[pid];
    p->last_count = 0;
#ifdef ARCA_USE_KQUEUE
    struct kevent evs[ARCA_POLL_BATCH];
    struct timespec ts;
    struct timespec *pts = NULL;
    if (timeout_ms >= 0) {
        ts.tv_sec = timeout_ms / 1000;
        ts.tv_nsec = (long)(timeout_ms % 1000) * 1000000L;
        pts = &ts;
    }
    int n = kevent(p->fd, NULL, 0, evs, ARCA_POLL_BATCH, pts);
    if (n < 0) {
        g_last_errno = errno;
        if (errno == EINTR) return 0;
        return -1;
    }
    /* Coalesce READ+WRITE events for the same token within one batch */
    int out_n = 0;
    for (int i = 0; i < n; i++) {
        int64_t tok = (int64_t)(intptr_t)evs[i].udata;
        int32_t fl = 0;
        if (evs[i].filter == EVFILT_READ) fl |= 1;
        if (evs[i].filter == EVFILT_WRITE) fl |= 2;
        if (evs[i].flags & (EV_EOF | EV_ERROR)) fl |= 4;
        int merged = 0;
        for (int j = 0; j < out_n; j++) {
            if (p->ev_tokens[j] == tok) {
                p->ev_flags[j] |= fl;
                merged = 1;
                break;
            }
        }
        if (!merged && out_n < ARCA_POLL_BATCH) {
            p->ev_tokens[out_n] = tok;
            p->ev_flags[out_n] = fl;
            out_n++;
        }
    }
    p->last_count = out_n;
    return out_n;
#else
    struct epoll_event evs[ARCA_POLL_BATCH];
    int n = epoll_wait(p->fd, evs, ARCA_POLL_BATCH, timeout_ms);
    if (n < 0) {
        g_last_errno = errno;
        if (errno == EINTR) return 0;
        return -1;
    }
    for (int i = 0; i < n; i++) {
        p->ev_tokens[i] = (int64_t)evs[i].data.u64;
        int32_t fl = 0;
        if (evs[i].events & EPOLLIN) fl |= 1;
        if (evs[i].events & EPOLLOUT) fl |= 2;
#ifdef EPOLLRDHUP
        if (evs[i].events & (EPOLLHUP | EPOLLERR | EPOLLRDHUP)) fl |= 4;
#else
        if (evs[i].events & (EPOLLHUP | EPOLLERR)) fl |= 4;
#endif
        p->ev_flags[i] = fl;
    }
    p->last_count = n;
    return n;
#endif
}

int64_t arca_sys_poll_event_token(int32_t pid, int32_t idx) {
    if (pid <= 0 || pid >= ARCA_MAX_POLLERS || !g_pollers[pid].in_use) return -1;
    if (idx < 0 || idx >= g_pollers[pid].last_count) return -1;
    return g_pollers[pid].ev_tokens[idx];
}

int32_t arca_sys_poll_event_flags(int32_t pid, int32_t idx) {
    if (pid <= 0 || pid >= ARCA_MAX_POLLERS || !g_pollers[pid].in_use) return 0;
    if (idx < 0 || idx >= g_pollers[pid].last_count) return 0;
    return g_pollers[pid].ev_flags[idx];
}

/* =========================================================================
 * 3. Non-blocking TCP & Unix Domain Sockets
 * ========================================================================= */

static int set_nb_cloexec(int fd) {
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags >= 0) fcntl(fd, F_SETFL, flags | O_NONBLOCK);
    fcntl(fd, F_SETFD, FD_CLOEXEC);
#ifdef SO_NOSIGPIPE
    int one = 1;
    setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, sizeof(one));
#endif
    return 0;
}

static int32_t arca_sys_tcp_listen_opts(const char *host, int32_t port, int32_t backlog, int reuseport);

int32_t arca_sys_tcp_listen(const char *host, int32_t port, int32_t backlog) {
    return arca_sys_tcp_listen_opts(host, port, backlog, 0);
}

int32_t arca_sys_tcp_listen_reuseport(const char *host, int32_t port, int32_t backlog) {
    return arca_sys_tcp_listen_opts(host, port, backlog, 1);
}
static int32_t arca_sys_tcp_listen_opts(const char *host, int32_t port, int32_t backlog, int reuseport) {
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) { g_last_errno = errno; return -1; }
    int one = 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
#ifdef SO_REUSEPORT
    if (reuseport) {
        setsockopt(fd, SOL_SOCKET, SO_REUSEPORT, &one, sizeof(one));
    }
#else
    (void)reuseport;
#endif
    set_nb_cloexec(fd);

    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons((uint16_t)port);
    if (!host || host[0] == '\0' || strcmp(host, "127.0.0.1") == 0) {
        addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    } else if (strcmp(host, "0.0.0.0") == 0) {
        addr.sin_addr.s_addr = htonl(INADDR_ANY);
    } else {
        if (inet_pton(AF_INET, host, &addr.sin_addr) != 1) {
            close(fd);
            return -1;
        }
    }
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) < 0) {
        g_last_errno = errno;
        close(fd);
        return -1;
    }
    if (listen(fd, backlog > 0 ? backlog : 256) < 0) {
        g_last_errno = errno;
        close(fd);
        return -1;
    }
    return fd;
}

int32_t arca_sys_sock_local_port(int32_t fd) {
    struct sockaddr_in addr;
    socklen_t len = sizeof(addr);
    if (getsockname(fd, (struct sockaddr *)&addr, &len) < 0) return -1;
    return (int32_t)ntohs(addr.sin_port);
}

int32_t arca_sys_tcp_accept(int32_t listen_fd) {
    int peer;
    do {
        peer = accept(listen_fd, NULL, NULL);
    } while (peer < 0 && errno == EINTR);
    if (peer < 0) {
        g_last_errno = errno;
        if (errno == EAGAIN || errno == EWOULDBLOCK) return -1;
        return -2;
    }
    set_nb_cloexec(peer);
    int one = 1;
    setsockopt(peer, IPPROTO_TCP, TCP_NODELAY, &one, sizeof(one));
    return peer;
}

int32_t arca_sys_unix_listen(const char *path, int32_t backlog) {
    if (!path || strlen(path) >= sizeof(((struct sockaddr_un *)0)->sun_path)) return -1;
    unlink(path);
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) { g_last_errno = errno; return -1; }
    set_nb_cloexec(fd);
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    strncpy(addr.sun_path, path, sizeof(addr.sun_path) - 1);
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) < 0) {
        g_last_errno = errno;
        close(fd);
        return -1;
    }
    if (listen(fd, backlog > 0 ? backlog : 256) < 0) {
        g_last_errno = errno;
        close(fd);
        return -1;
    }
    return fd;
}

int32_t arca_sys_unix_connect(const char *path) {
    if (!path || strlen(path) >= sizeof(((struct sockaddr_un *)0)->sun_path)) return -2;
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) { g_last_errno = errno; return -2; }
    set_nb_cloexec(fd);
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    strncpy(addr.sun_path, path, sizeof(addr.sun_path) - 1);
    int r = connect(fd, (struct sockaddr *)&addr, sizeof(addr));
    if (r == 0 || (r < 0 && errno == EINPROGRESS)) {
        return fd;
    }
    int err = errno;
    g_last_errno = err;
    close(fd);
    /* macOS returns ECONNREFUSED or EAGAIN when Unix listen backlog is saturated */
    if (err == EAGAIN || err == EWOULDBLOCK || err == ECONNREFUSED) return -1;
    return -2;
}

int32_t arca_sys_sock_error(int32_t fd) {
    int err = 0;
    socklen_t len = sizeof(err);
    if (getsockopt(fd, SOL_SOCKET, SO_ERROR, &err, &len) < 0) return errno;
    return err;
}

int32_t arca_sys_fd_close(int32_t fd) {
    if (fd < 0) return 0;
    /* Clear tracked poller masks for this fd before OS can recycle it */
    if (fd < ARCA_MAX_TRACKED_FDS) {
        for (int i = 1; i < ARCA_MAX_POLLERS; i++) {
            if (g_pollers[i].in_use) g_pollers[i].fd_mask[fd] = 0;
        }
    }
    return close(fd);
}

int64_t arca_sys_write_str_nb(int32_t fd, const char *s) {
    if (fd < 0 || !s) return -2;
    size_t n = strlen(s);
    if (n == 0) return 0;
    ssize_t w;
    do {
        w = write(fd, s, n);
    } while (w < 0 && errno == EINTR);
    if (w >= 0) return (int64_t)w;
    g_last_errno = errno;
    if (errno == EAGAIN || errno == EWOULDBLOCK) return -1;
    return -2;
}

/* =========================================================================
 * 4. Safe Static File I/O (O_NOFOLLOW, fstat identity, pread)
 * ========================================================================= */

int32_t arca_sys_open_nofollow(const char *path) {
    if (!path || path[0] == '\0') return -1;
    int flags = O_RDONLY | O_CLOEXEC;
#ifdef O_NOFOLLOW
    flags |= O_NOFOLLOW;
#endif
    int fd = open(path, flags);
    if (fd < 0) { g_last_errno = errno; return -1; }
    struct stat st;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)) {
        close(fd);
        return -1;
    }
    return fd;
}

int64_t arca_sys_fstat_size(int32_t fd) {
    struct stat st;
    if (fd < 0 || fstat(fd, &st) != 0) return -1;
    return (int64_t)st.st_size;
}

int64_t arca_sys_fstat_ino(int32_t fd) {
    struct stat st;
    if (fd < 0 || fstat(fd, &st) != 0) return -1;
    return (int64_t)st.st_ino;
}

int64_t arca_sys_fstat_dev(int32_t fd) {
    struct stat st;
    if (fd < 0 || fstat(fd, &st) != 0) return -1;
    return (int64_t)st.st_dev;
}

static int64_t stat_mtime_ns(const struct stat *st) {
#if defined(__APPLE__)
    return (int64_t)st->st_mtimespec.tv_sec * 1000000000LL + (int64_t)st->st_mtimespec.tv_nsec;
#else
    return (int64_t)st->st_mtim.tv_sec * 1000000000LL + (int64_t)st->st_mtim.tv_nsec;
#endif
}

int64_t arca_sys_fstat_mtime_ns(int32_t fd) {
    struct stat st;
    if (fd < 0 || fstat(fd, &st) != 0) return -1;
    return stat_mtime_ns(&st);
}

int64_t arca_sys_stat_ino(const char *path) {
    struct stat st;
    if (!path || stat(path, &st) != 0) return -1;
    return (int64_t)st.st_ino;
}

int64_t arca_sys_stat_mtime_ns(const char *path) {
    struct stat st;
    if (!path || stat(path, &st) != 0) return -1;
    return stat_mtime_ns(&st);
}

int32_t arca_sys_unlink(const char *path) {
    if (!path) return -1;
    return unlink(path);
}

int32_t arca_sys_rename(const char *src, const char *dst) {
    if (!src || !dst) return -1;
    return rename(src, dst);
}

/* =========================================================================
 * 5. Process Supervision, Self-Pipe Signals, Raw Monotonic Clock & Stdio
 * ========================================================================= */

static int g_sig_pipe[2] = { -1, -1 };

static void arca_sig_handler(int sig) {
    if (g_sig_pipe[1] >= 0) {
        uint8_t b = (uint8_t)(sig & 0xFF);
        ssize_t _ignored = write(g_sig_pipe[1], &b, 1);
        (void)_ignored;
    }
}

int32_t arca_sys_signal_setup(void) {
    signal(SIGPIPE, SIG_IGN);
    if (g_sig_pipe[0] >= 0) return g_sig_pipe[0];
    if (pipe(g_sig_pipe) != 0) return -1;
    set_nb_cloexec(g_sig_pipe[0]);
    set_nb_cloexec(g_sig_pipe[1]);
    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_handler = arca_sig_handler;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = SA_RESTART;
    sigaction(SIGINT, &sa, NULL);
    sigaction(SIGTERM, &sa, NULL);
    return g_sig_pipe[0];
}

int32_t arca_sys_signal_poll(void) {
    if (g_sig_pipe[0] < 0) return 0;
    uint8_t buf[32];
    ssize_t n = read(g_sig_pipe[0], buf, sizeof(buf));
    if (n > 0) return (int32_t)buf[n - 1];
    return 0;
}

int32_t arca_sys_pid(void) {
    return (int32_t)getpid();
}

int32_t arca_sys_ppid(void) {
    return (int32_t)getppid();
}

int32_t arca_sys_pid_alive(int32_t pid) {
    if (pid <= 0) return 0;
    return (kill((pid_t)pid, 0) == 0 || errno == EPERM) ? 1 : 0;
}

/* Spawn `exec_path` with argv split on '\t'. If fd3 >= 0, dup2(fd3, 3) in child. */
int32_t arca_sys_spawn_fd3(const char *exec_path, const char *args_tab_sep, int32_t fd3) {
    if (!exec_path || !args_tab_sep) return -1;
    char *copy = strdup(args_tab_sep);
    if (!copy) return -1;
    char *argv[64];
    int argc = 0;
    char *p = copy;
    while (p && argc < 63) {
        argv[argc++] = p;
        char *tab = strchr(p, '\t');
        if (tab) {
            *tab = '\0';
            p = tab + 1;
        } else {
            p = NULL;
        }
    }
    argv[argc] = NULL;

    posix_spawn_file_actions_t actions;
    posix_spawnattr_t attr;
    posix_spawn_file_actions_init(&actions);
    posix_spawnattr_init(&attr);

    if (fd3 >= 0) {
        if (fd3 != 3) {
            posix_spawn_file_actions_adddup2(&actions, fd3, 3);
        } else {
            /* Ensure fd 3 stays open across exec */
            int fl = fcntl(fd3, F_GETFD);
            if (fl >= 0) fcntl(fd3, F_SETFD, fl & ~FD_CLOEXEC);
        }
    }

    sigset_t empty;
    sigemptyset(&empty);
    posix_spawnattr_setsigmask(&attr, &empty);
    posix_spawnattr_setflags(&attr, POSIX_SPAWN_SETSIGMASK);

    pid_t child = -1;
    int rc = posix_spawn(&child, exec_path, &actions, &attr, argv, environ);

    if (fd3 == 3) {
        int fl = fcntl(fd3, F_GETFD);
        if (fl >= 0) fcntl(fd3, F_SETFD, fl | FD_CLOEXEC);
    }

    posix_spawn_file_actions_destroy(&actions);
    posix_spawnattr_destroy(&attr);
    free(copy);

    if (rc != 0 || child <= 0) {
        g_last_errno = rc;
        return -1;
    }
    return (int32_t)child;
}

int32_t arca_sys_wait_nohang(int32_t pid) {
    if (pid <= 0) return 1;
    int status = 0;
    pid_t r = waitpid((pid_t)pid, &status, WNOHANG);
    if (r == 0) return 0;
    if (r == (pid_t)pid) return 1;
    if (errno == ECHILD) return 1;
    return -1;
}

int32_t arca_sys_kill(int32_t pid, int32_t sig) {
    if (pid <= 0) return -1;
    return kill((pid_t)pid, sig);
}

int64_t arca_sys_clock_raw_ns(void) {
    struct timespec ts;
#if defined(__APPLE__) && defined(CLOCK_MONOTONIC_RAW)
    clock_gettime(CLOCK_MONOTONIC_RAW, &ts);
#else
    clock_gettime(CLOCK_MONOTONIC, &ts);
#endif
    return (int64_t)ts.tv_sec * 1000000000LL + (int64_t)ts.tv_nsec;
}

void arca_sys_sleep_us(int64_t us) {
    if (us <= 0) return;
    struct timespec ts;
    ts.tv_sec = us / 1000000;
    ts.tv_nsec = (us % 1000000) * 1000;
    nanosleep(&ts, NULL);
}

void arca_sys_stdout_write(const char *s) {
    if (!s) return;
    size_t n = strlen(s);
    if (n > 0) {
        ssize_t _r = write(STDOUT_FILENO, s, n);
        (void)_r;
    }
}

void arca_sys_stderr_write(const char *s) {
    if (!s) return;
    size_t n = strlen(s);
    if (n > 0) {
        ssize_t _r = write(STDERR_FILENO, s, n);
        (void)_r;
    }
}
