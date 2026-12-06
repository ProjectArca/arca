/* Randomness, machine facts, child processes and TCP connections.
 *
 * Everything here does the real thing: the random bytes come from the
 * operating system, the machine facts are asked for, a command is really run.
 */
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <unistd.h>
#include "arca_runtime.h"

#if defined(__APPLE__) || defined(__FreeBSD__) || defined(__OpenBSD__) || defined(__NetBSD__)
#define ARCA_HAVE_ARC4RANDOM 1
#endif
#if defined(__linux__)
#define ARCA_HAVE_GETRANDOM 1
#include <sys/random.h>
#endif

/* `n` bytes from the operating system's random source. Returns 0 on success.
 * When the fast call fails it falls back to /dev/urandom, and only a failure
 * of both is reported. */
static int system_random(void* out, size_t n) {
#if defined(ARCA_HAVE_ARC4RANDOM)
    arc4random_buf(out, n);
    return 0;
#else
    ssize_t got = -1;
#if defined(ARCA_HAVE_GETRANDOM)
    size_t done = 0;
    while (done < n) {
        got = getrandom((char*)out + done, n - done, 0);
        if (got <= 0) { if (got < 0 && errno == EINTR) continue; break; }
        done += (size_t)got;
    }
    if (done == n) return 0;
#endif
    int fd = open("/dev/urandom", O_RDONLY | O_CLOEXEC);
    if (fd < 0) return -1;
    size_t done = 0;
    while (done < n) {
        ssize_t r = read(fd, (char*)out + done, n - done);
        if (r <= 0) { if (r < 0 && errno == EINTR) continue; close(fd); return -1; }
        done += (size_t)r;
    }
    close(fd);
    return 0;
#endif
}

/* A uniformly random 64-bit unsigned value. The program exits (code 71) when
 * the operating system refuses to provide random bytes: a predictable value
 * would be worse than no value. */
int64_t arca_random_u64(void) {
    uint64_t v = 0;
    if (system_random(&v, sizeof(v)) != 0) {
        fflush(stdout);
        fprintf(stderr, "arca_random_u64: the system has no source of random bytes\n");
        exit(71);
    }
    return (int64_t)v;
}

static const char HEX[] = "0123456789abcdef";

/* `n` random bytes as `2n` lower-case hex digits (n <= 32768, else ""). */
const char* arca_random_hex(int64_t n) {
    if (n < 0 || n > 32768) return "";
    unsigned char* bytes = (unsigned char*)malloc((size_t)n + 1);
    char* out = (char*)malloc((size_t)n * 2 + 1);
    if (!bytes || !out) { free(bytes); free(out); return ""; }
    if (n > 0 && system_random(bytes, (size_t)n) != 0) {
        free(bytes); free(out);
        fflush(stdout);
        fprintf(stderr, "arca_random_hex: the system has no source of random bytes\n");
        exit(71);
    }
    for (int64_t i = 0; i < n; i++) {
        out[2 * i] = HEX[bytes[i] >> 4];
        out[2 * i + 1] = HEX[bytes[i] & 15];
    }
    out[2 * n] = '\0';
    free(bytes);
    return out;
}

/* A version 4 UUID such as "3f2504e0-4f89-41d3-9a0c-0305e82c3301", from the
 * system's random source with the version and variant bits set. */
const char* arca_uuid_v4(void) {
    unsigned char b[16];
    if (system_random(b, sizeof(b)) != 0) {
        fflush(stdout);
        fprintf(stderr, "arca_uuid_v4: the system has no source of random bytes\n");
        exit(71);
    }
    b[6] = (unsigned char)((b[6] & 0x0F) | 0x40);
    b[8] = (unsigned char)((b[8] & 0x3F) | 0x80);
    char* out = (char*)malloc(37);
    if (!out) return "";
    static const int layout[16] = { 0, 2, 4, 6, 9, 11, 14, 16, 19, 21, 24, 26, 28, 30, 32, 34 };
    for (int i = 0; i < 16; i++) {
        out[layout[i]] = HEX[b[i] >> 4];
        out[layout[i] + 1] = HEX[b[i] & 15];
    }
    out[8] = out[13] = out[18] = out[23] = '-';
    out[36] = '\0';
    return out;
}

/* The instruction set of this machine, as uname reports it ("arm64", "x86_64"). */
const char* arca_os_arch(void) {
    struct utsname u;
    if (uname(&u) != 0) return "unknown";
    char* out = (char*)malloc(strlen(u.machine) + 1);
    if (!out) return "unknown";
    strcpy(out, u.machine);
    return out;
}

/* The kernel of this machine ("Darwin", "Linux"). */
const char* arca_os_name(void) {
    struct utsname u;
    if (uname(&u) != 0) return "unknown";
    char* out = (char*)malloc(strlen(u.sysname) + 1);
    if (!out) return "unknown";
    strcpy(out, u.sysname);
    return out;
}

/* The number of processors available to the process, or 1 when it cannot be asked. */
int32_t arca_os_cpu_count(void) {
    long n = sysconf(_SC_NPROCESSORS_ONLN);
    return (n > 0) ? (int32_t)n : 1;
}

static int decode_status(int status) {
    if (status == -1) return 127;
    if (WIFEXITED(status)) return WEXITSTATUS(status);
    if (WIFSIGNALED(status)) return 128 + WTERMSIG(status);
    return 127;
}

/* Runs `cmd` through the shell and waits for it. Returns the command's exit
 * status (128 + signal when it was killed). */
int32_t arca_process_run(const char* cmd) {
    if (!cmd) return 127;
    fflush(stdout);
    fflush(stderr);
    int status = system(cmd);
    return decode_status(status);
}

/* Runs `cmd` through the shell and returns what it printed on stdout. Its
 * own exit status is lost; use `arca_process_run` when it matters. */
const char* arca_process_output(const char* cmd) {
    if (!cmd) return "";
    fflush(stdout);
    FILE* p = popen(cmd, "r");
    if (!p) return "";
    size_t cap = 4096, len = 0;
    char* buf = (char*)malloc(cap);
    if (!buf) { pclose(p); return ""; }
    for (;;) {
        if (len == cap - 1) {
            char* grown = (char*)realloc(buf, cap * 2);
            if (!grown) { free(buf); pclose(p); return ""; }
            buf = grown;
            cap *= 2;
        }
        size_t n = fread(buf + len, 1, cap - 1 - len, p);
        len += n;
        if (n == 0) break;
    }
    pclose(p);
    buf[len] = '\0';
    return buf;
}

/* Runs `argv` (a NULL-terminated array; argv[0] is the program) without a
 * shell and returns a handle to the running child, or -1. */
int64_t arca_process_spawn(const char* const argv[]) {
    if (!argv || !argv[0]) return -1;
    fflush(stdout);
    fflush(stderr);
    pid_t pid = fork();
    if (pid < 0) return -1;
    if (pid == 0) {
        execvp(argv[0], (char* const*)argv);
        _exit(127);
    }
    return (int64_t)pid;
}

/* Waits for a child started by `arca_process_spawn` and returns its exit
 * status, or -1 when there is no such child. */
int32_t arca_process_wait(int64_t pid) {
    if (pid <= 0) return -1;
    int status = 0;
    while (waitpid((pid_t)pid, &status, 0) < 0) {
        if (errno != EINTR) return -1;
    }
    return decode_status(status);
}

/* Connects to `host`:`port` over TCP and returns the socket, or -1. Tries
 * each address the host name resolves to. */
int32_t arca_tcp_connect(const char* host, int32_t port) {
    if (!host || port <= 0 || port > 65535) return -1;
    char service[8];
    snprintf(service, sizeof(service), "%d", port);
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    struct addrinfo* list = NULL;
    if (getaddrinfo(host, service, &hints, &list) != 0) return -1;
    int fd = -1;
    for (struct addrinfo* a = list; a; a = a->ai_next) {
        fd = socket(a->ai_family, a->ai_socktype, a->ai_protocol);
        if (fd < 0) continue;
        if (connect(fd, a->ai_addr, a->ai_addrlen) == 0) break;
        close(fd);
        fd = -1;
    }
    freeaddrinfo(list);
    return fd;
}

/* Closes a socket or file descriptor. Returns 0, or -1 on failure. */
int32_t arca_net_close_fd(int32_t fd) {
    return close(fd) == 0 ? 0 : -1;
}

/* Runs `fn(arg)` on a new thread and returns a handle to it, or 0. */
int64_t arca_thread_spawn(void (*fn)(void*), void* arg) {
    pthread_t thread;
    pthread_attr_t attr;
    if (pthread_attr_init(&attr) != 0) return 0;
    pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
    int rc = pthread_create(&thread, &attr, (void* (*)(void*))fn, arg);
    pthread_attr_destroy(&attr);
    return rc == 0 ? (int64_t)1 : 0;
}
