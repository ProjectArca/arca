#include "../runtime/arca_runtime.h"
#include <string.h>

typedef struct ArcaArenaChunk {
    struct ArcaArenaChunk* next;
    size_t capacity;
    size_t used;
    uint8_t data[];
} ArcaArenaChunk;

typedef struct {
    ArcaArenaChunk* head;
    size_t default_chunk_size;
} ArcaArena;

static ArcaArenaChunk* arca_arena_new_chunk(size_t cap) {
    ArcaArenaChunk* c = (ArcaArenaChunk*)malloc(sizeof(ArcaArenaChunk) + cap);
    if (!c) return NULL;
    c->next = NULL;
    c->capacity = cap;
    c->used = 0;
    return c;
}

void* arca_arena_create(size_t chunk_size) {
    ArcaArena* arena = (ArcaArena*)malloc(sizeof(ArcaArena));
    if (!arena) return NULL;
    arena->head = NULL;
    arena->default_chunk_size = chunk_size > 0 ? chunk_size : 4096;
    return arena;
}

void* arca_arena_alloc(void* arena_ptr, size_t size) {
    if (!arena_ptr || size == 0) return NULL;
    ArcaArena* arena = (ArcaArena*)arena_ptr;
    size_t aligned = (size + 7) & ~(size_t)7;
    if (arena->head && (arena->head->used + aligned <= arena->head->capacity)) {
        void* ptr = arena->head->data + arena->head->used;
        arena->head->used += aligned;
        return ptr;
    }
    size_t cap = aligned > arena->default_chunk_size ? aligned : arena->default_chunk_size;
    ArcaArenaChunk* chunk = arca_arena_new_chunk(cap);
    if (!chunk) return NULL;
    chunk->next = arena->head;
    arena->head = chunk;
    void* ptr = chunk->data;
    chunk->used = aligned;
    return ptr;
}

char* arca_arena_strdup(void* arena_ptr, const char* s) {
    if (!s) return NULL;
    size_t len = strlen(s) + 1;
    char* copy = (char*)arca_arena_alloc(arena_ptr, len);
    if (copy) memcpy(copy, s, len);
    return copy;
}

void arca_arena_reset(void* arena_ptr) {
    if (!arena_ptr) return;
    ArcaArena* arena = (ArcaArena*)arena_ptr;
    ArcaArenaChunk* c = arena->head;
    while (c) {
        c->used = 0;
        c = c->next;
    }
}

void arca_arena_destroy(void* arena_ptr) {
    if (!arena_ptr) return;
    ArcaArena* arena = (ArcaArena*)arena_ptr;
    ArcaArenaChunk* c = arena->head;
    while (c) {
        ArcaArenaChunk* next = c->next;
        free(c);
        c = next;
    }
    free(arena);
}

static __thread void* g_tls_request_arena = NULL;

void* arca_request_arena(void) {
    if (!g_tls_request_arena) {
        g_tls_request_arena = arca_arena_create(16384);
    }
    return g_tls_request_arena;
}

void arca_request_arena_reset(void) {
    if (g_tls_request_arena) {
        arca_arena_reset(g_tls_request_arena);
    }
}

/* Integer-handle ABI wrappers for C99 & Cranelift parity (`std/alloc`). */
int64_t arca_arena_create_h(int64_t chunk_size) {
    return (int64_t)(intptr_t)arca_arena_create(chunk_size > 0 ? (size_t)chunk_size : 4096);
}
int64_t arca_arena_alloc_h(int64_t arena, int64_t size) {
    return (int64_t)(intptr_t)arca_arena_alloc((void*)(intptr_t)arena, size > 0 ? (size_t)size : 0);
}
const char* arca_arena_strdup_h(int64_t arena, const char* s) {
    return arca_arena_strdup((void*)(intptr_t)arena, s);
}
void arca_arena_reset_h(int64_t arena) {
    arca_arena_reset((void*)(intptr_t)arena);
}
void arca_arena_destroy_h(int64_t arena) {
    arca_arena_destroy((void*)(intptr_t)arena);
}
int64_t arca_request_arena_h(void) {
    return (int64_t)(intptr_t)arca_request_arena();
}
