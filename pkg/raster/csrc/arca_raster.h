#ifndef ARCA_RASTER_H
#define ARCA_RASTER_H

#include <stdint.h>
#include <stddef.h>

#define ARCA_RASTER_MAX_BUFS 128
#define ARCA_RASTER_MAX_STACK 32

typedef struct {
    double a, b, c, d, tx, ty;
    double alpha;
    int clip_x0, clip_y0, clip_x1, clip_y1;
    int blend_mode;
} ArcaRasterState;

typedef struct {
    int in_use;
    int width;
    int height;
    uint8_t *pixels; /* straight RGBA8, 4 bytes per pixel, 16-byte aligned */
    ArcaRasterState state;
    ArcaRasterState stack[ARCA_RASTER_MAX_STACK];
    int stack_top;
} ArcaPixelBuf;

ArcaPixelBuf *arca_raster_get_buf(int64_t h);
int64_t arca_raster_alloc_buf(int w, int h);
void arca_raster_rgba_to_yuv420(const uint8_t *rgba, int w, int h, uint8_t *yuv_out);

/* Blending modes */
enum {
    ARCA_BLEND_NORMAL = 0,
    ARCA_BLEND_MULTIPLY = 1,
    ARCA_BLEND_SCREEN = 2,
    ARCA_BLEND_OVERLAY = 3,
    ARCA_BLEND_DARKEN = 4,
    ARCA_BLEND_LIGHTEN = 5,
    ARCA_BLEND_ADD = 6,
    ARCA_BLEND_DIFFERENCE = 7
};

#endif
