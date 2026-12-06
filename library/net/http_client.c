#include "../runtime/arca_runtime.h"
#include <netdb.h>
#include <string.h>
#include <stdlib.h>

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
