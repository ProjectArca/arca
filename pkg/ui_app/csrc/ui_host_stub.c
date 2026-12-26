// Cross-platform host stub for Arca `pkg/ui_app` (Linux/Windows).
#include "ui_host_abi.h"

int64_t arca_ui_open(const char *title, int64_t width, int64_t height) {
    (void)title; (void)width; (void)height;
    return 1;
}
int64_t arca_ui_begin_frame(int64_t handle, uint32_t clear_rgba) {
    (void)clear_rgba;
    return handle > 0 ? 1 : 0;
}
int64_t arca_ui_push_quad(int64_t handle, float x, float y, float w, float h, float radius, uint32_t rgba) {
    (void)x; (void)y; (void)w; (void)h; (void)radius; (void)rgba;
    return handle > 0 ? 1 : 0;
}
int64_t arca_ui_end_frame(int64_t handle) { return handle > 0 ? 1 : 0; }
int64_t arca_ui_poll_event(int64_t handle) { (void)handle; return 1; }
void arca_ui_close(int64_t handle) { (void)handle; }
