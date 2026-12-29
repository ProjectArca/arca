#ifndef ARCA_SKIA_H
#define ARCA_SKIA_H

#include <stdint.h>
#include <stddef.h>

#define ARCA_SKIA_ABI_VERSION 1

/* Runtime raster backend modes */
enum {
    ARCA_RASTER_MODE_AUTO     = 0,
    ARCA_RASTER_MODE_NATIVE   = 1,
    ARCA_RASTER_MODE_SKIA_CPU = 2,
    ARCA_RASTER_MODE_SKIA_GPU = 3
};

/* Blending modes matching ArcaMotion / Skia */
enum {
    ARCA_BLEND_NORMAL     = 0,
    ARCA_BLEND_MULTIPLY   = 1,
    ARCA_BLEND_SCREEN     = 2,
    ARCA_BLEND_OVERLAY    = 3,
    ARCA_BLEND_DARKEN     = 4,
    ARCA_BLEND_LIGHTEN    = 5,
    ARCA_BLEND_ADD        = 6,
    ARCA_BLEND_DIFFERENCE = 7
};

/* Stroke cap/join constants matching Canvas 2D & SkPaint */
enum {
    ARCA_CAP_BUTT   = 0,
    ARCA_CAP_ROUND  = 1,
    ARCA_CAP_SQUARE = 2
};

enum {
    ARCA_JOIN_MITER = 0,
    ARCA_JOIN_ROUND = 1,
    ARCA_JOIN_BEVEL = 2
};

/* Path boolean ops matching SkPathOp */
enum {
    ARCA_PATHOP_DIFFERENCE         = 0,
    ARCA_PATHOP_INTERSECT          = 1,
    ARCA_PATHOP_UNION              = 2,
    ARCA_PATHOP_XOR                = 3,
    ARCA_PATHOP_REVERSE_DIFFERENCE = 4
};

/* Versioned C ABI vtable exported by `libarca_skia.{dylib,so}` via `arca_skia_get_api()`. */
typedef struct {
    int32_t abi_version;
    int32_t caps; /* bit 0 = CPU, bit 1 = GPU (Metal/GLES), bit 2 = Paragraph, bit 3 = PathOps, bit 4 = SkSL */
    const char *(*backend_info)(int use_gpu);

    /* Surface lifecycle */
    int64_t (*create)(int w, int h, int use_gpu);
    void    (*destroy)(int64_t sk_h);
    int     (*read_pixels_rgba)(int64_t sk_h, uint8_t *dst_rgba, int w, int h);
    int     (*write_pixels_rgba)(int64_t sk_h, const uint8_t *src_rgba, int w, int h);
    void    (*clear)(int64_t sk_h, int64_t rgba);

    /* Canvas state */
    void (*save)(int64_t sk_h);
    void (*restore)(int64_t sk_h);
    void (*reset_state)(int64_t sk_h);
    void (*translate)(int64_t sk_h, double tx, double ty);
    void (*scale)(int64_t sk_h, double sx, double sy);
    void (*rotate)(int64_t sk_h, double rad);
    void (*concat)(int64_t sk_h, double a, double b, double c, double d, double tx, double ty);
    void (*set_alpha)(int64_t sk_h, double alpha);
    void (*mul_alpha)(int64_t sk_h, double alpha);
    void (*set_blend)(int64_t sk_h, int mode);
    void (*clip_rect)(int64_t sk_h, double x, double y, double w, double h);
    void (*clip_path_svg)(int64_t sk_h, const char *svg_d, int even_odd);

    /* Vector primitives */
    void (*fill_rect)(int64_t sk_h, double x, double y, double w, double h, int64_t rgba);
    void (*fill_rrect)(int64_t sk_h, double x, double y, double w, double h, double r, int64_t rgba);
    void (*stroke_rrect)(int64_t sk_h, double x, double y, double w, double h, double r, double bw, int64_t rgba);
    void (*fill_circle)(int64_t sk_h, double cx, double cy, double r, int64_t rgba);
    void (*stroke_circle)(int64_t sk_h, double cx, double cy, double r, double bw, int64_t rgba);
    void (*draw_line)(int64_t sk_h, double x0, double y0, double x1, double y1, double sw, int64_t rgba);
    void (*fill_border_sides)(int64_t sk_h, double x, double y, double w, double h,
                              double bt, double br, double bb, double bl,
                              int64_t ct, int64_t cr, int64_t cb, int64_t cl);

    /* Gradients */
    void (*fill_gradient_linear)(int64_t sk_h, double x, double y, double w, double h, double r, double angle_deg, const char *stops);
    void (*fill_gradient_radial)(int64_t sk_h, double x, double y, double w, double h, double r, double cx, double cy, double rr, const char *stops);
    void (*fill_gradient_conic)(int64_t sk_h, double x, double y, double w, double h, double r, double cx, double cy, double angle_deg, const char *stops);

    /* Paths + stroke styles + PathOps */
    void (*path_fill_svg)(int64_t sk_h, const char *svg_d, int64_t rgba, int even_odd);
    void (*path_stroke_svg)(int64_t sk_h, const char *svg_d, double sw, int cap, int join, const char *dash_csv, int64_t rgba);
    int  (*path_op_svg)(const char *d_a, const char *d_b, int op, char *out_buf, int out_cap);

    /* Shadows, filters, blend & SkSL RuntimeEffect */
    void (*box_shadow)(int64_t sk_h, double x, double y, double w, double h, double r,
                       double ox, double oy, double blur, double spread, int64_t rgba);
    void (*blur)(int64_t sk_h, double radius);
    void (*backdrop_blur_rrect)(int64_t sk_h, double x, double y, double w, double h, double r, double blur_r);
    void (*color_filter)(int64_t sk_h, double brightness, double contrast, double saturate, double grayscale, double invert);
    void (*grain)(int64_t sk_h, int64_t seed, double intensity);
    int  (*draw_sksl)(int64_t sk_h, const char *sksl_src, double x, double y, double w, double h, const char *uniforms_csv);

    /* Image blit */
    void (*blit_rgba)(int64_t sk_h, const uint8_t *src_rgba, int src_w, int src_h,
                      double sx, double sy, double sw, double sh,
                      double dx, double dy, double dw, double dh,
                      double alpha, int blend_mode);

    /* Typography */
    int64_t (*font_register)(const char *path, const char *family_alias, int weight);
    double  (*font_measure)(const char *text, const char *family, double size, int weight, double letter_spacing);
    void    (*font_draw)(int64_t sk_h, const char *text, double x, double y,
                         const char *family, double size, int weight, int64_t rgba,
                         double letter_spacing, double max_w, int align);

    /* GPU-resident blur layer (avoids GPU->CPU->GPU readPixels round-trip!) */
    void (*blur_layer_begin)(int64_t sk_h, double x, double y, double w, double h, double sigma);
    void (*blur_layer_end)(int64_t sk_h);
} ArcaSkiaApi;

typedef const ArcaSkiaApi *(*ArcaSkiaGetApiFn)(void);

#endif /* ARCA_SKIA_H */
