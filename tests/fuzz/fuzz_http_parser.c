/* Standalone mutation fuzzer for libs/arca-web HTTP/1.1 request parser (`SEC-06`). */
#include <fcntl.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>
#include "http_server.h"

int32_t arca_web_read_request_tls(int fd, ArcaWebRequest* out_req);
void arca_request_arena_reset(void) {}
void* arca_request_arena(void) { return NULL; }

static uint64_t g_rng = 0x243f6a8885a308d3ULL;
static uint64_t next64(void) {
    uint64_t x = g_rng;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    return g_rng = x;
}

static const char* HTTP_SEEDS[] = {
    "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n",
    "POST /api HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\nContent-Length: 5\r\n\r\nhello",
    "POST /api HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
    "GET /bad HTTP/1.1\nHost: bare-lf\r\n\r\n",
    "GET / HTTP/1.1\r\nContent-Length: 999999999999999999\r\n\r\n",
    "GARBAGE"
};

int main(int argc, char** argv) {
    signal(SIGPIPE, SIG_IGN);
    int secs = (argc > 1) ? atoi(argv[1]) : 10;
    if (secs <= 0) secs = 10;
    time_t start = time(NULL);
    uint64_t iters = 0;
    uint8_t buf[1024];

    while ((int)(time(NULL) - start) < secs) {
        const char* seed = HTTP_SEEDS[next64() % (sizeof(HTTP_SEEDS) / sizeof(HTTP_SEEDS[0]))];
        size_t n = strlen(seed);
        memcpy(buf, seed, n);
        uint64_t muts = next64() % 4;
        for (uint64_t m = 0; m < muts && n > 0; m++) {
            buf[next64() % n] = (uint8_t)(next64() & 0xFF);
        }

        int sv[2];
        if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) == 0) {
            fcntl(sv[0], F_SETFL, O_NONBLOCK);
            ssize_t w = send(sv[1], buf, n, 0);
            (void)w;
            shutdown(sv[1], SHUT_WR);
            close(sv[1]);

            ArcaWebRequest req;
            memset(&req, 0, sizeof(req));
            req.fd = -1;
            int32_t rc = arca_web_read_request_tls(sv[0], &req);
            if (rc > 0) {
                if (req.raw_heap && req.raw) free(req.raw);
                if (req.fd >= 0) close(req.fd);
            }
            /* if rc <= 0, arca_web_read_request_tls already closed sv[0] cleanly */
            if (rc == 0) close(sv[0]);
            iters++;
        }
    }
    printf("fuzz_http_parser: %llu iterations in %ds, 0 crashes\n", (unsigned long long)iters, secs);
    return 0;
}
