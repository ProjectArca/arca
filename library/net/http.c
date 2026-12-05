#include "../runtime/arca_runtime.h"
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <string.h>
#include <stdlib.h>

#ifndef SOCK_NONBLOCK
#define SOCK_NONBLOCK 0
#endif

#define NUM_WORKERS 128
#define QUEUE_SIZE 65536
#define MAX_ROUTES 64
#define ROUTE_PATH_MAX 256

// ===== Route Table =====

typedef struct {
    const char* method;
    const char* pattern;
    ArcaHttpHandlerFn handler;
    int has_params;
} ArcaHttpRoute;

static ArcaHttpRoute g_routes[MAX_ROUTES];
static int g_route_count = 0;
static ArcaHttpHandlerFn g_default_handler = NULL;

int32_t arca_http_add_route(const char* method, const char* pattern, ArcaHttpHandlerFn handler) {
    if (g_route_count >= MAX_ROUTES) return -1;
    g_routes[g_route_count].method = method;
    g_routes[g_route_count].pattern = pattern;
    g_routes[g_route_count].handler = handler;
    g_routes[g_route_count].has_params = strchr(pattern, ':') != NULL;
    g_route_count++;
    return 0;
}

int32_t arca_http_set_default_handler(ArcaHttpHandlerFn handler) {
    g_default_handler = handler;
    return 0;
}

// ===== Path Matching =====

static int match_route(const char* method, const char* path, ArcaHttpRoute* route) {
    if (strcmp(method, route->method) != 0) return 0;

    if (!route->has_params) {
        return strcmp(path, route->pattern) == 0;
    }

    // Simple pattern matching for paths with :param
    const char* p = path;
    const char* pat = route->pattern;

    while (*pat && *p) {
        if (*pat == ':') {
            // Skip param name in pattern
            pat++;
            while (*pat && *pat != '/') pat++;
            // Skip param value in path
            while (*p && *p != '/') p++;
        } else if (*pat == *p) {
            pat++;
            p++;
        } else {
            return 0;
        }
    }
    return *pat == *p;
}

// ===== Request/Response =====

static void parse_http_request(const char* buf, ArcaHttpRequest* req) {
    req->method = "GET";
    req->path = "/";

    if (strncmp(buf, "GET", 3) == 0) req->method = "GET";
    else if (strncmp(buf, "POST", 4) == 0) req->method = "POST";
    else if (strncmp(buf, "PUT", 3) == 0) req->method = "PUT";
    else if (strncmp(buf, "DELETE", 6) == 0) req->method = "DELETE";

    const char* p1 = strchr(buf, ' ');
    if (p1) {
        p1++;
        const char* p2 = strchr(p1, ' ');
        if (p2) {
            static char path_buf[ROUTE_PATH_MAX];
            size_t len = (size_t)(p2 - p1);
            if (len >= sizeof(path_buf)) len = sizeof(path_buf) - 1;
            memcpy(path_buf, p1, len);
            path_buf[len] = '\0';
            req->path = path_buf;
        }
    }
}

static void build_response(int client_fd, ArcaHttpResponse res) {
    if (!res.content_type) res.content_type = "application/json";
    if (!res.body) res.body = "{\"message\": \"hello\"}";
    if (res.status == 0) res.status = 200;

    // Map status codes to reason phrases
    const char* reason = "OK";
    if (res.status == 404) reason = "Not Found";
    else if (res.status == 400) reason = "Bad Request";
    else if (res.status == 500) reason = "Internal Server Error";
    else if (res.status == 302) reason = "Found";
    else if (res.status == 201) reason = "Created";
    else if (res.status == 204) reason = "No Content";

    char header[8192];
    int body_len = (int)strlen(res.body);
    int header_len = snprintf(header, sizeof(header),
        "HTTP/1.1 %d %s\r\nContent-Type: %s\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s",
        res.status, reason, res.content_type, body_len, res.body);

    if (header_len > 0) {
        write(client_fd, header, header_len);
    }
}

// ===== Connection Handling =====

static int g_queue[QUEUE_SIZE];
static int g_q_head = 0;
static int g_q_tail = 0;
static int g_q_count = 0;
static pthread_mutex_t g_q_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_q_cond = PTHREAD_COND_INITIALIZER;

static void process_client(int client_fd) {
    void* req_arena = arca_request_arena();
    (void)req_arena;
    char buf[4096];
    ssize_t n = read(client_fd, buf, sizeof(buf) - 1);
    if (n > 0) {
        buf[n] = '\0';
        ArcaHttpRequest req;
        parse_http_request(buf, &req);

        ArcaHttpResponse res = {0};
        int matched = 0;

        // Try registered routes
        for (int i = 0; i < g_route_count; i++) {
            if (match_route(req.method, req.path, &g_routes[i])) {
                res = g_routes[i].handler(req);
                matched = 1;
                break;
            }
        }

        // Try default handler
        if (!matched && g_default_handler) {
            res = g_default_handler(req);
            matched = 1;
        }

        if (!matched) {
            res.status = 404;
            res.content_type = "application/json";
            res.body = "{\"error\":\"Not Found\"}";
        }

        build_response(client_fd, res);
    }
    arca_request_arena_reset();
    close(client_fd);
}

static void* arca_http_worker(void* arg) {
    (void)arg;
    while (1) {
        int client_fd = -1;

        pthread_mutex_lock(&g_q_lock);
        while (g_q_count == 0) {
            pthread_cond_wait(&g_q_cond, &g_q_lock);
        }
        client_fd = g_queue[g_q_head];
        g_q_head = (g_q_head + 1) % QUEUE_SIZE;
        g_q_count--;
        pthread_mutex_unlock(&g_q_lock);

        if (client_fd >= 0) {
            process_client(client_fd);
        }
    }
    return NULL;
}

// ===== Public API =====

int32_t arca_std_http_serve_handler(int32_t port, ArcaHttpHandlerFn handler) {
    g_default_handler = handler;
    return arca_std_http_serve(port);
}

int32_t arca_std_http_serve(int32_t port) {
    signal(SIGPIPE, SIG_IGN);

    pthread_t workers[NUM_WORKERS];
    for (int i = 0; i < NUM_WORKERS; i++) {
        pthread_create(&workers[i], NULL, arca_http_worker, NULL);
        pthread_detach(workers[i]);
    }

    int sock = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0);
    if (sock < 0) {
        sock = socket(AF_INET, SOCK_STREAM, 0);
        if (sock >= 0) {
            int flags = fcntl(sock, F_GETFL, 0);
            fcntl(sock, F_SETFL, flags | O_NONBLOCK);
        }
    }
    if (sock < 0) return -1;

    int optval = 1;
    setsockopt(sock, SOL_SOCKET, SO_REUSEADDR, &optval, sizeof(optval));
#ifdef SO_REUSEPORT
    setsockopt(sock, SOL_SOCKET, SO_REUSEPORT, &optval, sizeof(optval));
#endif

    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons((uint16_t)port);
    addr.sin_addr.s_addr = INADDR_ANY;

    if (bind(sock, (struct sockaddr*)&addr, sizeof(addr)) < 0) {
        close(sock);
        return -1;
    }

    if (listen(sock, 16384) < 0) {
        close(sock);
        return -1;
    }

    printf("Arca HTTP server listening on port %d\n", port);
    fflush(stdout);

    while (1) {
        struct sockaddr_in client_addr;
        socklen_t client_len = sizeof(client_addr);
        int client_fd = accept(sock, (struct sockaddr*)&client_addr, &client_len);
        if (client_fd >= 0) {
            pthread_mutex_lock(&g_q_lock);
            if (g_q_count < QUEUE_SIZE) {
                g_queue[g_q_tail] = client_fd;
                g_q_tail = (g_q_tail + 1) % QUEUE_SIZE;
                g_q_count++;
                pthread_cond_signal(&g_q_cond);
                pthread_mutex_unlock(&g_q_lock);
            } else {
                pthread_mutex_unlock(&g_q_lock);
                close(client_fd);
            }
        } else if (errno != EAGAIN && errno != EWOULDBLOCK) {
            usleep(1000);
        }
    }
    close(sock);
    return 0;
}

// ===== HTTP Client & SSE Streaming =====

static int parse_http_url(const char* url, char* host, size_t host_cap, char* port, size_t port_cap, char* path, size_t path_cap) {
    if (!url) return -1;
    const char* p = url;
    if (strncmp(p, "http://", 7) == 0) p += 7;
    const char* slash = strchr(p, '/');
    const char* colon = strchr(p, ':');
    size_t host_len = 0;
    if (colon && (!slash || colon < slash)) {
        host_len = (size_t)(colon - p);
        const char* p_end = slash ? slash : (p + strlen(p));
        size_t plen = (size_t)(p_end - (colon + 1));
        if (plen >= port_cap) plen = port_cap - 1;
        memcpy(port, colon + 1, plen);
        port[plen] = '\0';
    } else {
        host_len = slash ? (size_t)(slash - p) : strlen(p);
        snprintf(port, port_cap, "80");
    }
    if (host_len >= host_cap) host_len = host_cap - 1;
    memcpy(host, p, host_len);
    host[host_len] = '\0';
    snprintf(path, path_cap, "%s", slash ? slash : "/");
    return 0;
}

static int connect_tcp_host(const char* host, const char* port) {
    struct addrinfo hints, *res = NULL, *rp = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    if (getaddrinfo(host, port, &hints, &res) != 0) return -1;
    int fd = -1;
    for (rp = res; rp != NULL; rp = rp->ai_next) {
        fd = socket(rp->ai_family, rp->ai_socktype, rp->ai_protocol);
        if (fd < 0) continue;
        if (connect(fd, rp->ai_addr, rp->ai_addrlen) == 0) break;
        close(fd);
        fd = -1;
    }
    freeaddrinfo(res);
    return fd;
}

int32_t arca_http_sse_begin(int32_t fd) {
    const char* hdr =
        "HTTP/1.1 200 OK\r\n"
        "Content-Type: text/event-stream\r\n"
        "Cache-Control: no-cache\r\n"
        "Connection: keep-alive\r\n\r\n";
    return write(fd, hdr, strlen(hdr)) >= 0 ? 0 : -1;
}

int32_t arca_http_sse_send(int32_t fd, const char* event, const char* data) {
    char buf[4096];
    int len = 0;
    if (event && event[0] != '\0') {
        len = snprintf(buf, sizeof(buf), "event: %s\ndata: %s\n\n", event, data ? data : "");
    } else {
        len = snprintf(buf, sizeof(buf), "data: %s\n\n", data ? data : "");
    }
    if (len <= 0) return -1;
    return write(fd, buf, (size_t)len) >= 0 ? 0 : -1;
}

static const char* arca_http_request(const char* method, const char* url, const char* content_type, const char* body) {
    char host[256], port[16], path[1024];
    if (parse_http_url(url, host, sizeof(host), port, sizeof(port), path, sizeof(path)) != 0) return "";
    int fd = connect_tcp_host(host, port);
    if (fd < 0) return "";

    size_t body_len = body ? strlen(body) : 0;
    char req_hdr[2048];
    int hlen = 0;
    if (body && body_len > 0) {
        hlen = snprintf(req_hdr, sizeof(req_hdr),
            "%s %s HTTP/1.1\r\nHost: %s:%s\r\nContent-Type: %s\r\nContent-Length: %zu\r\nConnection: close\r\n\r\n",
            method, path, host, port, content_type ? content_type : "application/json", body_len);
    } else {
        hlen = snprintf(req_hdr, sizeof(req_hdr),
            "%s %s HTTP/1.1\r\nHost: %s:%s\r\nConnection: close\r\n\r\n",
            method, path, host, port);
    }
    if (hlen > 0) write(fd, req_hdr, (size_t)hlen);
    if (body && body_len > 0) write(fd, body, body_len);

    void* arena = arca_request_arena();
    char* resp = (char*)arca_arena_alloc(arena, 65536);
    if (!resp) { close(fd); return ""; }
    size_t total = 0;
    while (total < 65535) {
        ssize_t n = read(fd, resp + total, 65535 - total);
        if (n <= 0) break;
        total += (size_t)n;
    }
    resp[total] = '\0';
    close(fd);
    const char* body_start = strstr(resp, "\r\n\r\n");
    return body_start ? (body_start + 4) : resp;
}

const char* arca_http_get(const char* url) {
    return arca_http_request("GET", url, NULL, NULL);
}

const char* arca_http_post(const char* url, const char* content_type, const char* body) {
    return arca_http_request("POST", url, content_type, body);
}

int32_t arca_http_stream_forward(int32_t client_fd, const char* url, const char* method, const char* body) {
    char host[256], port[16], path[1024];
    if (parse_http_url(url, host, sizeof(host), port, sizeof(port), path, sizeof(path)) != 0) return -1;
    int upstream_fd = connect_tcp_host(host, port);
    if (upstream_fd < 0) return -1;

    size_t body_len = body ? strlen(body) : 0;
    char req_hdr[2048];
    int hlen = snprintf(req_hdr, sizeof(req_hdr),
        "%s %s HTTP/1.1\r\nHost: %s:%s\r\nContent-Type: application/json\r\nContent-Length: %zu\r\nConnection: close\r\n\r\n",
        method ? method : "POST", path, host, port, body_len);
    if (hlen > 0) write(upstream_fd, req_hdr, (size_t)hlen);
    if (body && body_len > 0) write(upstream_fd, body, body_len);

    char chunk[4096];
    ssize_t n;
    while ((n = read(upstream_fd, chunk, sizeof(chunk))) > 0) {
        if (write(client_fd, chunk, (size_t)n) < 0) break;
    }
    close(upstream_fd);
    return 0;
}
