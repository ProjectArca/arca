#include <stdint.h>
#include <stdio.h>
void skia2d_demo_write_stdout(int64_t ptr, int64_t len) {
    if (ptr && len > 0) fwrite((const void *)(uintptr_t)ptr, 1, (size_t)len, stdout);
}
