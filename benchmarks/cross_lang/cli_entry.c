#include <stdint.h>
#include <unistd.h>

extern uint64_t TARGET_FN(uint64_t seed);

int main(void) {
    uint8_t buf[9];
    size_t got = 0;
    while (got < sizeof(buf)) {
        ssize_t n = read(0, buf + got, sizeof(buf) - got);
        if (n <= 0) break;
        got += (size_t)n;
    }
    if (got != 8) return 2;
    uint64_t seed = 0;
    for (int i = 0; i < 8; i++) {
        seed |= ((uint64_t)buf[i]) << (i * 8);
    }
    uint64_t res = TARGET_FN(seed);
    uint8_t out[8];
    for (int i = 0; i < 8; i++) {
        out[i] = (uint8_t)((res >> (i * 8)) & 0xFF);
    }
    if (write(1, out, 8) != 8) return 1;
    return 0;
}
