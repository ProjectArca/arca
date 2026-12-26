#include "arca_runtime.h"
#include <string.h>
#include <stdlib.h>

// Phase 3: Collections — Vec, HashMap, HashSet, Queue, Deque, List, Async Future & Channel
typedef struct { int64_t* data; int64_t len; int64_t cap; } ArcaVec;

int64_t arca_vec_new(void) {
    ArcaVec* v = (ArcaVec*)malloc(sizeof(ArcaVec));
    v->data = NULL; v->len = 0; v->cap = 0;
    return (int64_t)v;
}

int64_t arca_vec_len(int64_t handle) {
    if (!handle) return 0;
    return ((ArcaVec*)handle)->len;
}

void arca_vec_push(int64_t handle, int64_t val) {
    if (!handle) return;
    ArcaVec* v = (ArcaVec*)handle;
    if (v->len >= v->cap) {
        v->cap = v->cap ? v->cap * 2 : 8;
        v->data = (int64_t*)realloc(v->data, v->cap * sizeof(int64_t));
    }
    v->data[v->len++] = val;
}

int64_t arca_vec_get(int64_t handle, int64_t index) {
    if (!handle) return 0;
    ArcaVec* v = (ArcaVec*)handle;
    if (index < 0 || index >= v->len) return 0;
    return v->data[index];
}

int64_t arca_vec_pop(int64_t handle) {
    if (!handle) return 0;
    ArcaVec* v = (ArcaVec*)handle;
    if (v->len == 0) return 0;
    return v->data[--v->len];
}

void arca_vec_free(int64_t handle) {
    if (!handle) return;
    ArcaVec* v = (ArcaVec*)handle;
    free(v->data);
    free(v);
}

typedef struct { char* key; int64_t val; } MapEntry;
typedef struct { MapEntry* entries; int64_t len; int64_t cap; } ArcaMap;

int64_t arca_map_new(void) {
    ArcaMap* m = (ArcaMap*)malloc(sizeof(ArcaMap));
    m->entries = NULL; m->len = 0; m->cap = 0;
    return (int64_t)m;
}

void arca_map_insert(int64_t handle, const char* key, int64_t val) {
    if (!handle || !key) return;
    ArcaMap* m = (ArcaMap*)handle;
    for (int64_t i = 0; i < m->len; i++) {
        if (strcmp(m->entries[i].key, key) == 0) {
            m->entries[i].val = val;
            return;
        }
    }
    if (m->len >= m->cap) {
        m->cap = m->cap ? m->cap * 2 : 8;
        m->entries = (MapEntry*)realloc(m->entries, m->cap * sizeof(MapEntry));
    }
    m->entries[m->len].key = strdup(key);
    m->entries[m->len].val = val;
    m->len++;
}

int64_t arca_map_get(int64_t handle, const char* key) {
    if (!handle || !key) return 0;
    ArcaMap* m = (ArcaMap*)handle;
    for (int64_t i = 0; i < m->len; i++) {
        if (strcmp(m->entries[i].key, key) == 0) return m->entries[i].val;
    }
    return 0;
}

int32_t arca_map_contains(int64_t handle, const char* key) {
    if (!handle || !key) return 0;
    ArcaMap* m = (ArcaMap*)handle;
    for (int64_t i = 0; i < m->len; i++) {
        if (strcmp(m->entries[i].key, key) == 0) return 1;
    }
    return 0;
}

int32_t arca_map_remove(int64_t handle, const char* key) {
    if (!handle || !key) return 0;
    ArcaMap* m = (ArcaMap*)handle;
    for (int64_t i = 0; i < m->len; i++) {
        if (strcmp(m->entries[i].key, key) == 0) {
            free(m->entries[i].key);
            m->entries[i] = m->entries[--m->len];
            return 1;
        }
    }
    return 0;
}

int64_t arca_map_len(int64_t handle) {
    if (!handle) return 0;
    return ((ArcaMap*)handle)->len;
}

void arca_map_free(int64_t handle) {
    if (!handle) return;
    ArcaMap* m = (ArcaMap*)handle;
    for (int64_t i = 0; i < m->len; i++) free(m->entries[i].key);
    free(m->entries);
    free(m);
}

typedef struct { char* key; char* val; } StrMapEntry;
typedef struct { StrMapEntry* entries; int64_t len; int64_t cap; } ArcaStrMap;

static const char* smap_tls_dup(const char* s) {
    if (!s) return "";
    static _Thread_local char slots[16][4096];
    static _Thread_local int idx = 0;
    char* b = slots[idx];
    idx = (idx + 1) & 15;
    size_t n = strlen(s);
    if (n > 4095) n = 4095;
    memcpy(b, s, n);
    b[n] = '\0';
    return b;
}

int64_t arca_smap_new(void) {
    ArcaStrMap* m = (ArcaStrMap*)calloc(1, sizeof(ArcaStrMap));
    return (int64_t)m;
}

void arca_smap_set(int64_t handle, const char* key, const char* val) {
    if (!handle || !key) return;
    const char* v = val ? val : "";
    ArcaStrMap* m = (ArcaStrMap*)handle;
    for (int64_t i = 0; i < m->len; i++) {
        if (strcmp(m->entries[i].key, key) == 0) {
            free(m->entries[i].val);
            m->entries[i].val = strdup(v);
            return;
        }
    }
    if (m->len >= m->cap) {
        m->cap = m->cap ? m->cap * 2 : 16;
        m->entries = (StrMapEntry*)realloc(m->entries, (size_t)m->cap * sizeof(StrMapEntry));
    }
    m->entries[m->len].key = strdup(key);
    m->entries[m->len].val = strdup(v);
    m->len++;
}

const char* arca_smap_get(int64_t handle, const char* key) {
    if (!handle || !key) return "";
    ArcaStrMap* m = (ArcaStrMap*)handle;
    for (int64_t i = 0; i < m->len; i++) {
        if (strcmp(m->entries[i].key, key) == 0) return smap_tls_dup(m->entries[i].val);
    }
    return "";
}

int32_t arca_smap_contains(int64_t handle, const char* key) {
    if (!handle || !key) return 0;
    ArcaStrMap* m = (ArcaStrMap*)handle;
    for (int64_t i = 0; i < m->len; i++) {
        if (strcmp(m->entries[i].key, key) == 0) return 1;
    }
    return 0;
}

int32_t arca_smap_remove(int64_t handle, const char* key) {
    if (!handle || !key) return 0;
    ArcaStrMap* m = (ArcaStrMap*)handle;
    for (int64_t i = 0; i < m->len; i++) {
        if (strcmp(m->entries[i].key, key) == 0) {
            free(m->entries[i].key);
            free(m->entries[i].val);
            m->entries[i] = m->entries[--m->len];
            return 1;
        }
    }
    return 0;
}

int64_t arca_smap_len(int64_t handle) {
    return handle ? ((ArcaStrMap*)handle)->len : 0;
}

const char* arca_smap_key_at(int64_t handle, int64_t idx) {
    if (!handle) return "";
    ArcaStrMap* m = (ArcaStrMap*)handle;
    if (idx < 0 || idx >= m->len) return "";
    return smap_tls_dup(m->entries[idx].key);
}

const char* arca_smap_val_at(int64_t handle, int64_t idx) {
    if (!handle) return "";
    ArcaStrMap* m = (ArcaStrMap*)handle;
    if (idx < 0 || idx >= m->len) return "";
    return smap_tls_dup(m->entries[idx].val);
}

void arca_smap_free(int64_t handle) {
    if (!handle) return;
    ArcaStrMap* m = (ArcaStrMap*)handle;
    for (int64_t i = 0; i < m->len; i++) {
        free(m->entries[i].key);
        free(m->entries[i].val);
    }
    free(m->entries);
    free(m);
}

int64_t arca_set_new(void) { return arca_map_new(); }
void arca_set_add(int64_t handle, const char* key) { arca_map_insert(handle, key, 1); }
int32_t arca_set_contains(int64_t handle, const char* key) { return arca_map_contains(handle, key); }
int64_t arca_set_len(int64_t handle) { return arca_map_len(handle); }
void arca_set_free(int64_t handle) { arca_map_free(handle); }

int64_t arca_queue_new(void) { return arca_vec_new(); }
void arca_queue_push(int64_t handle, int64_t val) { arca_vec_push(handle, val); }
int64_t arca_queue_pop(int64_t handle) {
    if (!handle) return 0;
    ArcaVec* v = (ArcaVec*)handle;
    if (v->len == 0) return 0;
    int64_t val = v->data[0];
    memmove(&v->data[0], &v->data[1], (v->len - 1) * sizeof(int64_t));
    v->len--;
    return val;
}
int64_t arca_queue_len(int64_t handle) { return arca_vec_len(handle); }
void arca_queue_free(int64_t handle) { arca_vec_free(handle); }

int64_t arca_deque_new(void) { return arca_vec_new(); }
void arca_deque_push_back(int64_t handle, int64_t val) { arca_vec_push(handle, val); }
void arca_deque_push_front(int64_t handle, int64_t val) {
    if (!handle) return;
    ArcaVec* v = (ArcaVec*)handle;
    if (v->len >= v->cap) {
        v->cap = v->cap ? v->cap * 2 : 8;
        v->data = (int64_t*)realloc(v->data, v->cap * sizeof(int64_t));
    }
    memmove(&v->data[1], &v->data[0], v->len * sizeof(int64_t));
    v->data[0] = val;
    v->len++;
}
int64_t arca_deque_pop_back(int64_t handle) { return arca_vec_pop(handle); }
int64_t arca_deque_pop_front(int64_t handle) { return arca_queue_pop(handle); }
int64_t arca_deque_len(int64_t handle) { return arca_vec_len(handle); }
void arca_deque_free(int64_t handle) { arca_vec_free(handle); }

int64_t arca_list_new(void) { return arca_vec_new(); }
void arca_list_push_back(int64_t handle, int64_t val) { arca_vec_push(handle, val); }
void arca_list_push_front(int64_t handle, int64_t val) { arca_deque_push_front(handle, val); }
int64_t arca_list_pop_back(int64_t handle) { return arca_vec_pop(handle); }
int64_t arca_list_pop_front(int64_t handle) { return arca_queue_pop(handle); }
int64_t arca_list_len(int64_t handle) { return arca_vec_len(handle); }
void arca_list_free(int64_t handle) { arca_vec_free(handle); }

typedef struct {
    char** data;
    int64_t len;
    int64_t cap;
} ArcaStringVec;

int64_t arca_svec_new(void) {
    ArcaStringVec* v = (ArcaStringVec*)calloc(1, sizeof(ArcaStringVec));
    return (int64_t)v;
}

void arca_svec_push(int64_t handle, const char* s) {
    if (!handle) return;
    ArcaStringVec* v = (ArcaStringVec*)handle;
    if (v->len >= v->cap) {
        int64_t ncap = v->cap == 0 ? 16 : v->cap * 2;
        v->data = (char**)realloc(v->data, (size_t)ncap * sizeof(char*));
        v->cap = ncap;
    }
    const char* src = s ? s : "";
    char* dup = (char*)malloc(strlen(src) + 1);
    strcpy(dup, src);
    v->data[v->len++] = dup;
}

const char* arca_svec_get(int64_t handle, int64_t idx) {
    if (!handle) return "";
    ArcaStringVec* v = (ArcaStringVec*)handle;
    if (idx < 0 || idx >= v->len) return "";
    return v->data[idx];
}

void arca_svec_set(int64_t handle, int64_t idx, const char* s) {
    if (!handle) return;
    ArcaStringVec* v = (ArcaStringVec*)handle;
    if (idx < 0 || idx >= v->len) return;
    free(v->data[idx]);
    const char* src = s ? s : "";
    char* dup = (char*)malloc(strlen(src) + 1);
    strcpy(dup, src);
    v->data[idx] = dup;
}

void arca_svec_append(int64_t handle, int64_t idx, const char* s) {
    if (!handle || !s || !s[0]) return;
    ArcaStringVec* v = (ArcaStringVec*)handle;
    if (idx < 0 || idx >= v->len) return;
    char* cur = v->data[idx];
    size_t clen = cur ? strlen(cur) : 0;
    size_t slen = strlen(s);
    char* nbuf = (char*)realloc(cur, clen + slen + 1);
    if (!nbuf) return;
    memcpy(nbuf + clen, s, slen + 1);
    v->data[idx] = nbuf;
}

int64_t arca_svec_len(int64_t handle) {
    if (!handle) return 0;
    return ((ArcaStringVec*)handle)->len;
}

void arca_svec_clear(int64_t handle) {
    if (!handle) return;
    ArcaStringVec* v = (ArcaStringVec*)handle;
    for (int64_t i = 0; i < v->len; i++) free(v->data[i]);
    v->len = 0;
}

void arca_svec_free(int64_t handle) {
    if (!handle) return;
    ArcaStringVec* v = (ArcaStringVec*)handle;
    arca_svec_clear(handle);
    free(v->data);
    free(v);
}

typedef struct { int32_t ready; int64_t val; pthread_mutex_t lock; pthread_cond_t cond; } ArcaFuture;

void arca_scheduler_spawn(void (*func)(void*), void* arg) {
    pthread_t thread;
    pthread_create(&thread, NULL, (void*(*)(void*))func, arg);
    pthread_detach(thread);
}

int64_t arca_future_create(void) {
    ArcaFuture* f = (ArcaFuture*)malloc(sizeof(ArcaFuture));
    f->ready = 0; f->val = 0;
    pthread_mutex_init(&f->lock, NULL);
    pthread_cond_init(&f->cond, NULL);
    return (int64_t)f;
}

void arca_future_complete(int64_t fut, int64_t val) {
    if (!fut) return;
    ArcaFuture* f = (ArcaFuture*)fut;
    pthread_mutex_lock(&f->lock);
    f->val = val; f->ready = 1;
    pthread_cond_broadcast(&f->cond);
    pthread_mutex_unlock(&f->lock);
}

int64_t arca_future_await(int64_t fut) {
    if (!fut) return 0;
    ArcaFuture* f = (ArcaFuture*)fut;
    pthread_mutex_lock(&f->lock);
    while (!f->ready) {
        pthread_cond_wait(&f->cond, &f->lock);
    }
    int64_t res = f->val;
    pthread_mutex_unlock(&f->lock);
    return res;
}

typedef struct {
    int64_t buf[256];
    int head;
    int tail;
    int count;
    pthread_mutex_t lock;
    pthread_cond_t cond_send;
    pthread_cond_t cond_recv;
} ArcaChannelInternal;

void* arca_channel_create(size_t capacity) {
    (void)capacity;
    ArcaChannelInternal* ch = (ArcaChannelInternal*)calloc(1, sizeof(ArcaChannelInternal));
    pthread_mutex_init(&ch->lock, NULL);
    pthread_cond_init(&ch->cond_send, NULL);
    pthread_cond_init(&ch->cond_recv, NULL);
    return (void*)ch;
}

void arca_channel_send(void* channel, int64_t val) {
    if (!channel) return;
    ArcaChannelInternal* ch = (ArcaChannelInternal*)channel;
    pthread_mutex_lock(&ch->lock);
    while (ch->count >= 256) {
        pthread_cond_wait(&ch->cond_send, &ch->lock);
    }
    ch->buf[ch->tail] = val;
    ch->tail = (ch->tail + 1) % 256;
    ch->count++;
    pthread_cond_signal(&ch->cond_recv);
    pthread_mutex_unlock(&ch->lock);
}

int64_t arca_channel_recv(void* channel) {
    if (!channel) return 0;
    ArcaChannelInternal* ch = (ArcaChannelInternal*)channel;
    pthread_mutex_lock(&ch->lock);
    while (ch->count == 0) {
        pthread_cond_wait(&ch->cond_recv, &ch->lock);
    }
    int64_t val = ch->buf[ch->head];
    ch->head = (ch->head + 1) % 256;
    ch->count--;
    pthread_cond_signal(&ch->cond_send);
    pthread_mutex_unlock(&ch->lock);
    return val;
}
