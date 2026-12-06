/* Standalone mutation fuzzer for arca/library/runtime/arca_json.c (`SEC-06`). */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

const char* arca_json_get(const char* json, const char* key);
const char* arca_json_escape(const char* s);
const char* arca_json_quote(const char* s);
const char* arca_url_encode(const char* s);
const char* arca_url_decode(const char* s);

static uint64_t g_rng = 0x9e3779b97f4a7c15ULL;
static uint64_t xorshift64(void) {
    uint64_t x = g_rng;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    return g_rng = x;
}

static const char* SEEDS[] = {
    "{\"a\":\"hello\",\"b\":123}",
    "{\"k\":\"\\u\"}",
    "{\"k\":\"\\uD800\\u\"}",
    "{\"k\":\"\\u0000\"}",
    "{\"a\":{\"b\":[1,2,{\"c\":\"\\n\\\"\"}]}}",
    "\"unterminated",
    "[[[[[[[[[[[[[[]]]]]]]]]]]]]]",
    "%ZZ%00%41+%2f"
};

int main(int argc, char** argv) {
    int secs = (argc > 1) ? atoi(argv[1]) : 10;
    if (secs <= 0) secs = 10;
    time_t start = time(NULL);
    uint64_t iters = 0;
    char buf[512];

    while ((int)(time(NULL) - start) < secs) {
        const char* seed = SEEDS[xorshift64() % (sizeof(SEEDS) / sizeof(SEEDS[0]))];
        size_t slen = strlen(seed);
        if (slen >= sizeof(buf)) slen = sizeof(buf) - 1;
        memcpy(buf, seed, slen);
        size_t flen = (size_t)(xorshift64() % 128);
        if (flen > sizeof(buf) - 1) flen = sizeof(buf) - 1;
        if (flen > slen) memset(buf + slen, 'a', flen - slen);
        uint64_t muts = (xorshift64() % 4) + 1;
        for (uint64_t m = 0; m < muts && flen > 0; m++) {
            buf[xorshift64() % flen] = (char)(xorshift64() & 0xFF);
        }
        buf[flen] = '\0';

        (void)arca_json_get(buf, "a");
        (void)arca_json_get(buf, "k");
        const char* esc = arca_json_escape(buf);
        const char* qt = arca_json_quote(buf);
        const char* ue = arca_url_encode(buf);
        const char* ud = arca_url_decode(buf);
        (void)esc; (void)qt; (void)ue; (void)ud;
        /* Only free inputs owned if small loop; skip free for static "" literals */
        iters++;
    }
    printf("fuzz_json_parser: %llu iterations in %ds, 0 crashes\n", (unsigned long long)iters, secs);
    return 0;
}
