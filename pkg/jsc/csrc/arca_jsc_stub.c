#include <stdint.h>

const char *arca_jsc_backend_info(void) { return "stub (unavailable)"; }

int64_t arca_jsc_create(void) { return 0; }
void arca_jsc_set_base_dir(int64_t h, const char *dir) { (void)h; (void)dir; }
const char *arca_jsc_eval(int64_t h, const char *code, const char *filename) {
    (void)h; (void)code; (void)filename; return "";
}
int64_t arca_jsc_eval_ok(int64_t h, const char *code, const char *filename) {
    (void)h; (void)code; (void)filename; return 0;
}
const char *arca_jsc_last_error(int64_t h) { (void)h; return "JavaScriptCore unavailable on this platform"; }
const char *arca_jsc_call_seek(int64_t h, double time_sec) { (void)h; (void)time_sec; return ""; }
void arca_jsc_destroy(int64_t h) { (void)h; }
