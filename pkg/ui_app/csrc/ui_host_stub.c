// Cross-platform host stub for Arca `pkg/ui_app` (Linux/Windows).
#include <stdint.h>

int64_t arca_ui_host_init(const char *title, int64_t width, int64_t height) {
    (void)title;
    (void)width;
    (void)height;
    return 1;
}

int64_t arca_ui_host_present(int64_t handle) {
    return handle > 0 ? 1 : 0;
}
