#include "arca_raster.h"
#include <stdint.h>
#include <string.h>

const char *arca_raster_backend_info(void) { return "stub (unsupported platform)"; }

int64_t arca_font_register(const char *path, const char *family_alias, int64_t weight) {
    (void)path; (void)family_alias; (void)weight; return 0;
}
double arca_font_measure(const char *text, const char *family, double size, int64_t weight, double letter_spacing) {
    (void)family; (void)weight;
    if (!text) return 0.0;
    return (double)strlen(text) * (size * 0.56 + letter_spacing);
}
void arca_font_draw(int64_t buf_h, const char *text, double x, double y,
                    const char *family, double size, int64_t weight,
                    int64_t rgba, double letter_spacing, double max_w, int64_t align) {
    (void)buf_h; (void)text; (void)x; (void)y; (void)family; (void)size;
    (void)weight; (void)rgba; (void)letter_spacing; (void)max_w; (void)align;
}
int64_t arca_raster_load_image(const char *path) { (void)path; return 0; }
int64_t arca_raster_save_png(int64_t buf_h, const char *path) { (void)buf_h; (void)path; return 0; }
