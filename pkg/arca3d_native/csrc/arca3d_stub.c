// Portable stub for `pkg/arca3d_native` on non-macOS platforms (Linux/Windows).
// Supports real file I/O for OBJ/STL/GLB export and headless command-buffer validation.

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

int64_t arca3d_native_available(void) { return 0; }
int64_t arca3d_native_open(const char *title, int64_t width, int64_t height, int64_t headless) {
    (void)title; (void)width; (void)height; (void)headless;
    return 1;
}
double arca3d_native_width(int64_t h) { (void)h; return 1280.0; }
double arca3d_native_height(int64_t h) { (void)h; return 720.0; }
int64_t arca3d_native_is_open(int64_t h) { (void)h; return 0; }
void arca3d_native_close(int64_t h) { (void)h; }
int64_t arca3d_native_poll_event(int64_t h) { (void)h; return 0; }
int64_t arca3d_native_ev_code(int64_t h) { (void)h; return 0; }
double arca3d_native_ev_x(int64_t h) { (void)h; return 0.0; }
double arca3d_native_ev_y(int64_t h) { (void)h; return 0.0; }
void arca3d_native_hud_clear(int64_t h) { (void)h; }
void arca3d_native_hud_rect(int64_t h, double x, double y, double w, double hh, double r, int64_t fill_rgba, int64_t border_rgba) {
    (void)h; (void)x; (void)y; (void)w; (void)hh; (void)r; (void)fill_rgba; (void)border_rgba;
}
void arca3d_native_hud_text(int64_t h, const char *text, double x, double y, double size, int64_t rgba) {
    (void)h; (void)text; (void)x; (void)y; (void)size; (void)rgba;
}
int64_t arca3d_native_render_cmdbuf(int64_t h, int64_t cmd_ptr) { (void)h; (void)cmd_ptr; return 0; }
int64_t arca3d_native_save_png(int64_t h, const char *path) { (void)h; (void)path; return 0; }
double arca3d_native_time_sec(void) { return 0.0; }

int64_t arca3d_native_write_file_bytes(const char *path, int64_t ptr, int64_t len) {
    if (!path || !ptr || len <= 0) return 0;
    FILE *f = fopen(path, "wb");
    if (!f) return 0;
    size_t written = fwrite((const void *)(uintptr_t)ptr, 1, (size_t)len, f);
    fclose(f);
    return (int64_t)written == len ? 1 : 0;
}
