// Cross-platform stubs for Arca `pkg/native` (Linux/Windows).
#include <stdint.h>

int64_t arca_native_metal_available(void) { return 0; }
double arca_native_measure_text_width(const char *text, double font_size) { (void)text; return font_size * 0.6; }
int64_t arca_native_clipboard_write(const char *text) { (void)text; return 0; }
int64_t arca_native_clipboard_change_count(void) { return 0; }
int64_t arca_native_set_dock_badge(const char *label) { (void)label; return 0; }
int64_t arca_native_is_dark_mode(void) { return 0; }
int64_t arca_native_open_url(const char *url) { (void)url; return 0; }
int64_t arca_native_webview_create(int64_t width, int64_t height) { (void)width; (void)height; return 0; }
