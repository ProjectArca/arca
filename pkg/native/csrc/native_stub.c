// Cross-platform stubs for Arca `pkg/native` (Linux/Windows).
// On Linux, `native_term.c` and `native_os.c` provide real TTY/PTY/OS functions;
// on Windows (`_WIN32`), those are also stubbed here so cross-linking always succeeds.
#include <stdint.h>
#include <stddef.h>
#include <string.h>

static int64_t g_stub_theme_mode = 0;

// --- GPU / Window / Rendering ---
int64_t arca_native_metal_available(void) { return 0; }
int64_t arca_native_window_open(const char *title, int64_t width, int64_t height) {
    (void)title; (void)width; (void)height; return 0;
}
double arca_native_win_width(int64_t h) { (void)h; return 1280.0; }
double arca_native_win_height(int64_t h) { (void)h; return 800.0; }
void arca_native_begin_frame(int64_t h, int64_t clear_rgba) { (void)h; (void)clear_rgba; }
void arca_native_push_quad(int64_t h, double x, double y, double w, double hh, double radius, int64_t rgba) {
    (void)h; (void)x; (void)y; (void)w; (void)hh; (void)radius; (void)rgba;
}
void arca_native_push_quad_ex(int64_t h, double x, double y, double w, double hh, double radius, double border_w, int64_t fill_rgba, int64_t border_rgba) {
    (void)h; (void)x; (void)y; (void)w; (void)hh; (void)radius; (void)border_w; (void)fill_rgba; (void)border_rgba;
}
void arca_native_push_clip(int64_t h, double x, double y, double w, double hh) {
    (void)h; (void)x; (void)y; (void)w; (void)hh;
}
void arca_native_pop_clip(int64_t h) { (void)h; }
int64_t arca_native_load_svg_icon(int64_t h, int64_t icon_id, const char *svg_path) {
    (void)h; (void)icon_id; (void)svg_path; return 0;
}
int64_t arca_native_load_svg_icon_str(int64_t h, int64_t icon_id, const char *svg_str) {
    (void)h; (void)icon_id; (void)svg_str; return 0;
}
void arca_native_draw_icon(int64_t h, int64_t icon_id, double x, double y, double size, int64_t rgba) {
    (void)h; (void)icon_id; (void)x; (void)y; (void)size; (void)rgba;
}
int64_t arca_native_register_font(const char *ttf_path) { (void)ttf_path; return 0; }
void arca_native_draw_text(int64_t h, const char *text, double x, double y, double size, int64_t face, int64_t rgba) {
    (void)h; (void)text; (void)x; (void)y; (void)size; (void)face; (void)rgba;
}
double arca_native_draw_text_advance(int64_t h, const char *text, double x, double y, double size, int64_t face, int64_t rgba) {
    (void)h; (void)x; (void)y; (void)face; (void)rgba;
    if (!text) return 0.0;
    return (double)strlen(text) * size * 0.56;
}
double arca_native_draw_text_wrapped(int64_t h, const char *text, double x, double y, double max_w, double size, int64_t face, double line_h, int64_t rgba) {
    (void)h; (void)text; (void)x; (void)y; (void)max_w; (void)size; (void)face; (void)rgba;
    return line_h > 0.0 ? line_h : size * 1.4;
}
double arca_native_draw_rich_text_wrapped(int64_t h, const char *text, double x, double y, double max_w, double size, int64_t face, double line_h, int64_t rgba) {
    (void)h; (void)text; (void)x; (void)y; (void)max_w; (void)size; (void)face; (void)rgba;
    return line_h > 0.0 ? line_h : size * 1.4;
}
double arca_native_measure_text_wrapped(int64_t h, const char *text, double max_w, double size, int64_t face, double line_h) {
    (void)h; (void)text; (void)max_w; (void)face;
    return line_h > 0.0 ? line_h : size * 1.4;
}
double arca_native_measure_text_width(const char *text, double font_size) {
    if (!text) return 0.0;
    return (double)strlen(text) * font_size * 0.56;
}
double arca_native_measure_text_width_face(int64_t h, const char *text, double font_size, int64_t face) {
    (void)h; (void)face;
    return arca_native_measure_text_width(text, font_size);
}
void arca_native_end_frame(int64_t h) { (void)h; }
int64_t arca_native_render_png(int64_t h, const char *path) { (void)h; (void)path; return 0; }
void arca_native_request_anim_frame(int64_t h) { (void)h; }
void arca_native_want_caret_blink(int64_t h) { (void)h; }
const char *arca_native_hit_link(int64_t h, double mx, double my) { (void)h; (void)mx; (void)my; return ""; }

// --- Events ---
int64_t arca_native_poll_event(int64_t h) { (void)h; return 0; }
double arca_native_ev_x(int64_t h) { (void)h; return 0.0; }
double arca_native_ev_y(int64_t h) { (void)h; return 0.0; }
double arca_native_ev_dx(int64_t h) { (void)h; return 0.0; }
double arca_native_ev_dy(int64_t h) { (void)h; return 0.0; }
int64_t arca_native_ev_key(int64_t h) { (void)h; return 0; }
int64_t arca_native_ev_mods(int64_t h) { (void)h; return 0; }
int64_t arca_native_ev_clicks(int64_t h) { (void)h; return 0; }
const char *arca_native_ev_text(int64_t h) { (void)h; return ""; }

// --- Textures & Cursors ---
int64_t arca_native_tex_create(int64_t h, int64_t tw, int64_t th) { (void)h; (void)tw; (void)th; return 0; }
int64_t arca_native_tex_upload_bytes(int64_t h, int64_t tex_id, int64_t raw_ptr, int64_t tw, int64_t th) {
    (void)h; (void)tex_id; (void)raw_ptr; (void)tw; (void)th; return 0;
}
int64_t arca_native_tex_load_file(int64_t h, const char *path) { (void)h; (void)path; return 0; }
int64_t arca_native_tex_load_file_max(int64_t h, const char *path, int64_t max_dim) {
    (void)h; (void)path; (void)max_dim; return 0;
}
int64_t arca_native_tex_width(int64_t h, int64_t tex_id) { (void)h; (void)tex_id; return 0; }
int64_t arca_native_tex_height(int64_t h, int64_t tex_id) { (void)h; (void)tex_id; return 0; }
void arca_native_draw_tex(int64_t h, int64_t tex_id, double x, double y, double w, double hh, int64_t tint_rgba) {
    (void)h; (void)tex_id; (void)x; (void)y; (void)w; (void)hh; (void)tint_rgba;
}
void arca_native_tex_destroy(int64_t h, int64_t tex_id) { (void)h; (void)tex_id; }
int64_t arca_native_save_png_bytes(const char *path, int64_t raw_ptr, int64_t tw, int64_t th) {
    (void)path; (void)raw_ptr; (void)tw; (void)th; return 0;
}
void arca_native_set_cursor(int64_t kind) { (void)kind; }
void arca_native_want_cursor(int64_t h, int64_t kind) { (void)h; (void)kind; }
void arca_native_window_close(int64_t h) { (void)h; }

// --- Desktop / Clipboard / Dialogs / Theme ---
int64_t arca_native_clipboard_write(const char *text) { (void)text; return 0; }
const char *arca_native_clipboard_read(void) { return ""; }
int64_t arca_native_clipboard_change_count(void) { return 0; }
int64_t arca_native_set_dock_badge(const char *label) { (void)label; return 0; }
int64_t arca_native_is_dark_mode(void) { return 1; }
int64_t arca_native_open_url(const char *url) { (void)url; return 0; }
const char *arca_native_open_file_dialog_path(const char *title) { (void)title; return ""; }
const char *arca_native_open_folder_dialog_path(const char *title) { (void)title; return ""; }
int64_t arca_native_clipboard_save_png(const char *dest_path) { (void)dest_path; return 0; }
int64_t arca_native_set_window_appearance(int64_t is_light) { (void)is_light; return 0; }
int64_t arca_native_get_theme_mode(void) { return g_stub_theme_mode; }
void arca_native_set_theme_mode(int64_t mode) { g_stub_theme_mode = mode; }

// --- WebView ---
int64_t arca_native_webview_create(int64_t width, int64_t height) { (void)width; (void)height; return 0; }
int64_t arca_native_webview_attach(int64_t win_h, double x, double y, double w, double hh) {
    (void)win_h; (void)x; (void)y; (void)w; (void)hh; return 0;
}
void arca_native_webview_set_frame(int64_t win_h, int64_t wv_h, double x, double y, double w, double hh) {
    (void)win_h; (void)wv_h; (void)x; (void)y; (void)w; (void)hh;
}
void arca_native_webview_set_visible(int64_t wv_h, int64_t visible) { (void)wv_h; (void)visible; }
int64_t arca_native_webview_load_file(int64_t wv_h, const char *path) { (void)wv_h; (void)path; return 0; }
int64_t arca_native_webview_load_html(int64_t wv_h, const char *html, const char *base_dir) {
    (void)wv_h; (void)html; (void)base_dir; return 0;
}
int64_t arca_native_webview_load_url(int64_t wv_h, const char *url) { (void)wv_h; (void)url; return 0; }
void arca_native_webview_go_back(int64_t wv_h) { (void)wv_h; }
void arca_native_webview_go_forward(int64_t wv_h) { (void)wv_h; }
void arca_native_webview_reload(int64_t wv_h) { (void)wv_h; }
void arca_native_webview_eval_js(int64_t wv_h, const char *js) { (void)wv_h; (void)js; }
void arca_native_webview_destroy(int64_t wv_h) { (void)wv_h; }

// --- Async HTTP & Process Streaming ---
int64_t arca_native_http_stream_open(const char *url, const char *auth, const char *body) {
    (void)url; (void)auth; (void)body; return -1;
}
int64_t arca_native_http_stream_has_line(int64_t h) { (void)h; return 0; }
const char *arca_native_http_stream_poll_line(int64_t h) { (void)h; return ""; }
int64_t arca_native_http_stream_status(int64_t h) { (void)h; return -1; }
const char *arca_native_http_stream_error(int64_t h) { (void)h; return "http_stream unavailable on this target"; }
void arca_native_http_stream_close(int64_t h) { (void)h; }

int64_t arca_native_proc_stream_open(const char *cwd, const char *cmd) { (void)cwd; (void)cmd; return -1; }
int64_t arca_native_proc_stream_has_line(int64_t h) { (void)h; return 0; }
const char *arca_native_proc_stream_poll_line(int64_t h) { (void)h; return ""; }
int64_t arca_native_proc_stream_status(int64_t h) { (void)h; return -1; }
void arca_native_proc_stream_close(int64_t h) { (void)h; }

#ifdef _WIN32
// --- TTY / PTY / OS stubs for Windows ---
int64_t arca_native_term_enter_raw(void) { return 0; }
int64_t arca_native_term_leave_raw(void) { return 0; }
int64_t arca_native_term_cols(void) { return 80; }
int64_t arca_native_term_rows(void) { return 24; }
int64_t arca_native_pty_spawn_cwd(const char *shell, const char *cwd, int64_t cols, int64_t rows) {
    (void)shell; (void)cwd; (void)cols; (void)rows; return -1;
}
int64_t arca_native_pty_spawn(const char *shell, int64_t cols, int64_t rows) {
    (void)shell; (void)cols; (void)rows; return -1;
}
int64_t arca_native_pty_write(int64_t fd, const char *data) { (void)fd; (void)data; return -1; }
const char *arca_native_pty_read(int64_t fd) { (void)fd; return ""; }
int64_t arca_native_pty_feed(int64_t fd) { (void)fd; return 0; }
const char *arca_native_pty_screen(int64_t fd) { (void)fd; return ""; }
void arca_native_pty_clear(int64_t fd) { (void)fd; }
int64_t arca_native_pty_resize(int64_t fd, int64_t cols, int64_t rows) { (void)fd; (void)cols; (void)rows; return 0; }
void arca_native_pty_close(int64_t fd) { (void)fd; }
int64_t arca_native_file_exists(const char *path) { (void)path; return 0; }
const char *arca_native_exec_capture(const char *cmd) { (void)cmd; return ""; }
const char *arca_native_read_stdin_line(void) { return ""; }
int64_t arca_native_write_stdout_line(const char *line) { (void)line; return 0; }
#endif
