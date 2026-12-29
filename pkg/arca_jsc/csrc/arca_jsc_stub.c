// Portable stub for pkg/arca_jsc on non-macOS platforms (Linux/Windows).
#include <stdint.h>

int64_t arca_jsc_available(void) { return 0; }
int64_t arca_jsc_create(int64_t vp_handle) { (void)vp_handle; return 0; }
void arca_jsc_destroy(int64_t h) { (void)h; }
int64_t arca_jsc_eval(int64_t h, const char *code, const char *filename) { (void)h; (void)code; (void)filename; return 0; }
int64_t arca_jsc_eval_file(int64_t h, const char *path) { (void)h; (void)path; return 0; }
void arca_jsc_dispatch_event(int64_t h, int64_t kind, int64_t code, double x, double y) { (void)h; (void)kind; (void)code; (void)x; (void)y; }
int64_t arca_jsc_tick_raf(int64_t h, double now_ms) { (void)h; (void)now_ms; return 0; }
int64_t arca_jsc_arena_used(int64_t h) { (void)h; return 0; }
int64_t arca_jsc_should_quit(int64_t h) { (void)h; return 1; }
