// Unified Apple Metal GPU Renderer for Arca `pkg/native` (Blood + MyGo Architecture).
// Renders ALL UI primitives in strict painter's order inside ONE Metal render pass:
//   1. Rounded-rect SDF Quads (fill + crisp inner border + corner radius)
//   2. CoreText R8 Glyph Atlas (4 system/mono font faces, Retina 2x, word-wrapping + measurement)
//   3. Tabler SVG Vector Icon Atlas (CoreGraphics path + exact W3C SVG elliptical arc rasterizer)
//   4. Persistent Shared MTLBuffers (no 4KB setVertexBytes limit), Scissor Clip Stack, Full Event Queue
// Zero Cocoa widget overlays; flush dark macOS titlebar with integrated traffic lights.

#import <Cocoa/Cocoa.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreText/CoreText.h>
#import <ImageIO/ImageIO.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#include <ctype.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern void arca_scratch_begin(void);
extern void arca_scratch_end(void);

#define MAX_QUADS       6144
#define MAX_GLYPHS      24576
#define MAX_ICONS_FRAME 1024
#define MAX_TEX_INSTS   256
#define TEX_MAX         64
#define MAX_DRAW_OPS    12288
#define MAX_CLIP_STACK  64
#define ATLAS_W         1024
#define ATLAS_H         1024
#define GLYPH_HASH_CAP  8192
#define FONT_FACES      7
#define FONT_SIZE_SLOTS 128
#define ICON_MAX        256
#define ICON_TILE       48
#define ICON_ATLAS_W    768
#define ICON_ATLAS_H    768

// Exact 48-byte 16-byte-aligned Quad instance (C == MSL)
typedef struct __attribute__((aligned(16))) {
    float rect[4];       // x, y, w, h (logical pts)
    float radius;
    float border_w;
    uint32_t fill_rgba;
    uint32_t border_rgba;
    float _pad[4];
} QuadInst;
_Static_assert(sizeof(QuadInst) == 48, "QuadInst must be 48 bytes");

// Exact 48-byte 16-byte-aligned Textured Alpha Quad (used for both Glyphs and Icons)
typedef struct __attribute__((aligned(16))) {
    float rect[4];       // x, y, w, h
    float uv[4];         // u0, v0, u1, v1
    uint32_t rgba;
    uint32_t _p0, _p1, _p2;
} GlyphInst;
_Static_assert(sizeof(GlyphInst) == 48, "GlyphInst must be 48 bytes");

static const char *ARCA_UI_MSL =
"#include <metal_stdlib>\n"
"using namespace metal;\n"
"struct QuadInst { float4 rect; float radius; float border_w; uint fill_rgba; uint border_rgba; float4 _pad; };\n"
"struct GlyphInst { float4 rect; float4 uv; uint rgba; uint _p0; uint _p1; uint _p2; };\n"
"static float4 unpack_rgba(uint c) {\n"
"    return float4(((c>>24)&255)/255.0, ((c>>16)&255)/255.0, ((c>>8)&255)/255.0, (c&255)/255.0);\n"
"}\n"
"struct QuadVS { float4 pos [[position]]; float2 local; float2 size; float radius; float border_w; float4 fill; float4 border; };\n"
"vertex QuadVS vs_quad(uint vid [[vertex_id]], uint iid [[instance_id]],\n"
"                      constant QuadInst *quads [[buffer(0)]], constant float2 &vp [[buffer(1)]]) {\n"
"    const float2 c[6] = { {0,0},{1,0},{0,1},{1,0},{1,1},{0,1} };\n"
"    QuadInst q = quads[iid]; float2 uv = c[vid];\n"
"    float2 px = q.rect.xy + uv * q.rect.zw;\n"
"    QuadVS o;\n"
"    o.pos = float4((px.x/vp.x)*2.0 - 1.0, 1.0 - (px.y/vp.y)*2.0, 0.0, 1.0);\n"
"    o.local = uv * q.rect.zw; o.size = q.rect.zw; o.radius = q.radius; o.border_w = q.border_w;\n"
"    o.fill = unpack_rgba(q.fill_rgba); o.border = unpack_rgba(q.border_rgba);\n"
"    return o;\n"
"}\n"
"fragment float4 fs_quad(QuadVS in [[stage_in]]) {\n"
"    float2 h = in.size * 0.5;\n"
"    float r = min(in.radius, min(h.x, h.y));\n"
"    float2 p = abs(in.local - h) - (h - r);\n"
"    float d = length(max(p, 0.0)) + min(max(p.x, p.y), 0.0) - r;\n"
"    float outer = 1.0 - smoothstep(-0.5, 0.5, d);\n"
"    float4 col = in.fill;\n"
"    if (in.border_w > 0.0) {\n"
"        float inner = 1.0 - smoothstep(-0.5, 0.5, d + in.border_w);\n"
"        float bmask = clamp(outer - inner, 0.0, 1.0);\n"
"        float fa = in.fill.a * inner;\n"
"        float ba = in.border.a * bmask;\n"
"        float oa = ba + fa * (1.0 - ba);\n"
"        if (oa < 0.0001) return float4(0.0);\n"
"        float3 rgb = (in.border.rgb * ba + in.fill.rgb * fa * (1.0 - ba)) / oa;\n"
"        return float4(rgb, oa);\n"
"    }\n"
"    return float4(col.rgb, col.a * outer);\n"
"}\n"
"struct GlyphVS { float4 pos [[position]]; float2 uv; float4 col; };\n"
"vertex GlyphVS vs_glyph(uint vid [[vertex_id]], uint iid [[instance_id]],\n"
"                        constant GlyphInst *gs [[buffer(0)]], constant float2 &vp [[buffer(1)]]) {\n"
"    const float2 c[6] = { {0,0},{1,0},{0,1},{1,0},{1,1},{0,1} };\n"
"    GlyphInst g = gs[iid]; float2 k = c[vid];\n"
"    float2 px = g.rect.xy + k * g.rect.zw;\n"
"    GlyphVS o;\n"
"    o.pos = float4((px.x/vp.x)*2.0 - 1.0, 1.0 - (px.y/vp.y)*2.0, 0.0, 1.0);\n"
"    o.uv = mix(g.uv.xy, g.uv.zw, k);\n"
"    o.col = unpack_rgba(g.rgba);\n"
"    return o;\n"
"}\n"
"fragment float4 fs_glyph(GlyphVS in [[stage_in]], texture2d<float> atlas [[texture(0)]]) {\n"
"    constexpr sampler s(mag_filter::linear, min_filter::linear);\n"
"    float a = atlas.sample(s, in.uv).r;\n"
"    float luma = dot(in.col.rgb, float3(0.299, 0.587, 0.114));\n"
"    float gamma = mix(0.94, 0.68, luma);\n"
"    float ao = a > 0.001 ? pow(a, gamma) : 0.0;\n"
"    return float4(in.col.rgb, in.col.a * ao);\n"
"}\n"
"fragment float4 fs_tex(GlyphVS in [[stage_in]], texture2d<float> tex [[texture(0)]]) {\n"
"    constexpr sampler s(mag_filter::linear, min_filter::linear);\n"
"    float4 c = tex.sample(s, in.uv);\n"
"    return c * in.col;\n"
"}\n";

typedef enum { OP_QUAD = 1, OP_GLYPH = 2, OP_ICON = 3, OP_CLIP = 4, OP_TEX = 5 } DrawOpKind;
typedef struct {
    uint8_t kind;
    uint32_t start;
    uint32_t count;
    uint32_t tex_slot;    // for OP_TEX
    float cx, cy, cw, ch; // for OP_CLIP
} DrawOp;

typedef struct {
    uint64_t key;
    uint16_t ax, ay, w, h;
    int16_t bx, by;
    uint8_t used;
} GlyphEntry;

typedef struct {
    uint8_t loaded;
    float u0, v0, u1, v1;
} IconSlot;

#define MAX_LINK_HITS 256
typedef struct {
    float x, y, w, h;
    char url[512];
} LinkHit;

typedef struct {
    NSWindow *window;
    CAMetalLayer *layer;
    id<MTLDevice> device;
    id<MTLCommandQueue> queue;
    id<MTLRenderPipelineState> quad_pipe;
    id<MTLRenderPipelineState> glyph_pipe;
    id<MTLRenderPipelineState> tex_pipe;
    id<MTLTexture> glyph_atlas;
    id<MTLTexture> icon_atlas;

    // Persistent shared GPU vertex buffers (avoids Metal's 4KB setVertexBytes limit)
    id<MTLBuffer> quad_buf;
    id<MTLBuffer> glyph_buf;
    id<MTLBuffer> icon_buf;
    id<MTLBuffer> tex_buf;

    // Dynamic RGBA8 textures (Paint layers, Vault thumbnails, Chat image attachments)
    id<MTLTexture> textures[TEX_MAX];
    int32_t tex_w[TEX_MAX];
    int32_t tex_h[TEX_MAX];

    // Glyph atlas shelf packer
    GlyphEntry glyph_map[GLYPH_HASH_CAP];
    int shelf_x, shelf_y, shelf_h;
    CTFontRef font_cache[FONT_FACES][FONT_SIZE_SLOTS]; // [face 0..5][half_pt 0..127]

    // Icon atlas
    IconSlot icons[ICON_MAX];

    // Frame draw lists (strict painter's order!)
    QuadInst quads[MAX_QUADS];
    uint32_t quad_count;
    GlyphInst glyphs[MAX_GLYPHS];
    uint32_t glyph_count;
    GlyphInst icon_insts[MAX_ICONS_FRAME];
    uint32_t icon_inst_count;
    GlyphInst tex_insts[MAX_TEX_INSTS];
    uint32_t tex_inst_count;
    DrawOp ops[MAX_DRAW_OPS];
    uint32_t op_count;

    float clip_stack[MAX_CLIP_STACK][4];
    int clip_depth;

    uint32_t clear_rgba;
    float width;
    float height;
    float scale;
    float layer_w;
    float layer_h;
    float layer_scale;
    int needs_resize;
    int closed;
    int anim_active;
    int caret_active;
    id delegate;
    int64_t frame_cursor;
    int64_t last_cursor;

    // Rendered Markdown link hitboxes for current frame (exact hover underline + cursor + click)
    LinkHit link_hits[MAX_LINK_HITS];
    int link_hit_count;

    // Last polled event state
    double ev_x, ev_y, ev_dx, ev_dy;
    double last_move_ts;
    int64_t ev_key, ev_mods, ev_clicks;
    char ev_text[128];
} ArcaMetalWin;

@interface ArcaWindowDelegate : NSObject <NSWindowDelegate>
@property (nonatomic, assign) ArcaMetalWin *win;
@end

@implementation ArcaWindowDelegate
- (void)windowDidResize:(NSNotification *)note {
    (void)note;
    ArcaMetalWin *w = self.win;
    if (!w || !w->window || !w->layer) return;
    NSRect b = w->window.contentView.bounds;
    float sc = w->window.backingScaleFactor > 0 ? (float)w->window.backingScaleFactor : 2.0f;
    w->width = (float)b.size.width;
    w->height = (float)b.size.height;
    w->scale = sc;
    w->needs_resize = 1;
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    w->layer.contentsScale = sc;
    w->layer.frame = b;
    w->layer.drawableSize = CGSizeMake(b.size.width * sc, b.size.height * sc);
    [CATransaction commit];
    w->layer_w = w->width;
    w->layer_h = w->height;
    w->layer_scale = sc;
    NSEvent *wake = [NSEvent otherEventWithType:NSEventTypeApplicationDefined
                                       location:NSZeroPoint modifierFlags:0 timestamp:0
                                   windowNumber:0 context:nil subtype:2 data1:0 data2:0];
    if (wake) [NSApp postEvent:wake atStart:NO];
}
- (void)windowDidChangeBackingProperties:(NSNotification *)note {
    [self windowDidResize:note];
}
- (void)windowWillClose:(NSNotification *)note {
    (void)note;
    if (self.win) self.win->closed = 1;
}
@end

static char g_sans_family[128] = "";
static char g_mono_family[128] = "";

int64_t arca_native_register_font(const char *ttf_path) {
    if (!ttf_path || !ttf_path[0]) return 0;
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:ttf_path]];
        if (!url) return 0;
        CFErrorRef regErr = NULL;
        CTFontManagerRegisterFontsForURL((__bridge CFURLRef)url, kCTFontManagerScopeProcess, &regErr);
        if (regErr) {
            // Already registered is fine; still inspect descriptors
            CFRelease(regErr);
        }
        CFArrayRef descs = CTFontManagerCreateFontDescriptorsFromURL((__bridge CFURLRef)url);
        if (!descs || CFArrayGetCount(descs) == 0) {
            if (descs) CFRelease(descs);
            return 0;
        }
        CTFontDescriptorRef d = (CTFontDescriptorRef)CFArrayGetValueAtIndex(descs, 0);
        CFStringRef fam = (CFStringRef)CTFontDescriptorCopyAttribute(d, kCTFontFamilyNameAttribute);
        int ok = 0;
        if (fam) {
            NSString *nsFam = (__bridge NSString *)fam;
            const char *utf8 = [nsFam UTF8String];
            if (utf8 && utf8[0]) {
                if (strstr(utf8, "Mono") != NULL || strstr(utf8, "mono") != NULL || strstr(utf8, "Code") != NULL) {
                    strncpy(g_mono_family, utf8, sizeof(g_mono_family) - 1);
                    g_mono_family[sizeof(g_mono_family) - 1] = '\0';
                } else {
                    strncpy(g_sans_family, utf8, sizeof(g_sans_family) - 1);
                    g_sans_family[sizeof(g_sans_family) - 1] = '\0';
                }
                ok = 1;
            }
            CFRelease(fam);
        }
        CFRelease(descs);
        return ok;
    }
}

static int size_to_half_slot(double size_pt) {
    int slot = (int)(size_pt * 2.0 + 0.5);
    if (slot < 16) slot = 16;   // 8.0pt min
    if (slot >= FONT_SIZE_SLOTS) slot = FONT_SIZE_SLOTS - 1;
    return slot;
}

static CTFontRef create_custom_ctfont(const char *family, double size_pt, double wght, int italic) {
    if (!family || !family[0]) return NULL;
    NSString *nsFam = [NSString stringWithUTF8String:family];
    if (!nsFam) return NULL;
    NSDictionary *vars = @{ @(0x77676874): @(wght) };
    NSDictionary *attrs = @{
        (id)kCTFontFamilyNameAttribute: nsFam,
        (id)kCTFontVariationAttribute: vars
    };
    CTFontDescriptorRef desc = CTFontDescriptorCreateWithAttributes((__bridge CFDictionaryRef)attrs);
    if (!desc) return NULL;
    CGAffineTransform mat = CGAffineTransformMake(1.0, 0.0, 0.21, 1.0, 0.0, 0.0);
    CTFontRef font = CTFontCreateWithFontDescriptor(desc, (CGFloat)size_pt, italic ? &mat : NULL);
    CFRelease(desc);
    return font;
}

static CTFontRef get_font(ArcaMetalWin *w, int face, double size_pt) {
    if (face < 0 || face >= FONT_FACES) face = 0;
    int slot = size_to_half_slot(size_pt);
    double pt = (double)slot * 0.5;
    if (!w->font_cache[face][slot]) {
        CTFontRef cf = NULL;
        if (face == 0 && g_sans_family[0])      cf = create_custom_ctfont(g_sans_family, pt, 440.0, 0);
        else if (face == 1 && g_sans_family[0]) cf = create_custom_ctfont(g_sans_family, pt, 530.0, 0);
        else if (face == 2 && g_sans_family[0]) cf = create_custom_ctfont(g_sans_family, pt, 620.0, 0);
        else if (face == 4 && g_sans_family[0]) cf = create_custom_ctfont(g_sans_family, pt, 740.0, 0);
        else if (face == 6 && g_sans_family[0]) cf = create_custom_ctfont(g_sans_family, pt, 440.0, 1);
        else if (face == 3 && g_mono_family[0]) cf = create_custom_ctfont(g_mono_family, pt, 440.0, 0);
        else if (face == 5 && g_mono_family[0]) cf = create_custom_ctfont(g_mono_family, pt, 540.0, 0);

        if (!cf) {
            NSFont *nf = nil;
            if (face == 0)      nf = [NSFont systemFontOfSize:(CGFloat)pt weight:NSFontWeightRegular];
            else if (face == 1) nf = [NSFont systemFontOfSize:(CGFloat)pt weight:NSFontWeightMedium];
            else if (face == 2) nf = [NSFont systemFontOfSize:(CGFloat)pt weight:NSFontWeightSemibold];
            else if (face == 4) nf = [NSFont systemFontOfSize:(CGFloat)pt weight:NSFontWeightBold];
            else if (face == 6) nf = [[NSFontManager sharedFontManager] convertFont:[NSFont systemFontOfSize:(CGFloat)pt weight:NSFontWeightRegular] toHaveTrait:NSItalicFontMask];
            else if (face == 5) nf = [NSFont monospacedSystemFontOfSize:(CGFloat)pt weight:NSFontWeightMedium];
            else                nf = [NSFont monospacedSystemFontOfSize:(CGFloat)pt weight:NSFontWeightRegular];
            cf = (__bridge_retained CTFontRef)nf;
        }
        w->font_cache[face][slot] = cf;
    }
    return w->font_cache[face][slot];
}

static void push_op_batch(ArcaMetalWin *w, uint8_t kind, uint32_t idx) {
    if (w->op_count > 0 && w->ops[w->op_count - 1].kind == kind &&
        w->ops[w->op_count - 1].start + w->ops[w->op_count - 1].count == idx) {
        w->ops[w->op_count - 1].count++;
        return;
    }
    if (w->op_count < MAX_DRAW_OPS) {
        DrawOp *op = &w->ops[w->op_count++];
        op->kind = kind; op->start = idx; op->count = 1;
    }
}

static GlyphEntry *lookup_or_raster_glyph(ArcaMetalWin *w, CTFontRef font, int face, int size_pt, CGGlyph glyph) {
    uint64_t key = ((uint64_t)face << 40) | ((uint64_t)size_pt << 24) | (uint64_t)glyph;
    uint32_t slot = (uint32_t)((key * 11400714819323198485ULL) >> 50) & (GLYPH_HASH_CAP - 1);
    for (uint32_t probe = 0; probe < 64; probe++) {
        uint32_t idx = (slot + probe) & (GLYPH_HASH_CAP - 1);
        GlyphEntry *e = &w->glyph_map[idx];
        if (e->used && e->key == key) return e;
        if (!e->used) {
            CGRect bbox = CTFontGetBoundingRectsForGlyphs(font, kCTFontOrientationHorizontal, &glyph, NULL, 1);
            float sc = w->scale;
            int gw = (int)ceilf((float)bbox.size.width * sc) + 4;
            int gh = (int)ceilf((float)bbox.size.height * sc) + 4;
            if (gw <= 4 || gh <= 4 || gw > 256 || gh > 256) {
                e->key = key; e->used = 1; e->w = 0; e->h = 0;
                return e;
            }
            if (w->shelf_x + gw + 1 >= ATLAS_W) {
                w->shelf_x = 1;
                w->shelf_y += w->shelf_h + 1;
                w->shelf_h = 0;
            }
            if (w->shelf_y + gh + 1 >= ATLAS_H) {
                memset(w->glyph_map, 0, sizeof(w->glyph_map));
                w->shelf_x = 1; w->shelf_y = 1; w->shelf_h = 0;
                idx = slot;
                e = &w->glyph_map[idx];
            }
            uint8_t *buf = (uint8_t *)calloc((size_t)gw * (size_t)gh, 1);
            CGColorSpaceRef cs = CGColorSpaceCreateDeviceGray();
            CGContextRef ctx = CGBitmapContextCreate(buf, (size_t)gw, (size_t)gh, 8, (size_t)gw, cs, (CGBitmapInfo)kCGImageAlphaNone);
            CGContextSetAllowsAntialiasing(ctx, true);
            CGContextSetShouldAntialias(ctx, true);
            CGContextSetShouldSmoothFonts(ctx, false);
            CGContextSetGrayFillColor(ctx, 1.0, 1.0);
            CGContextScaleCTM(ctx, sc, sc);
            CGPoint pos = CGPointMake(-bbox.origin.x + 2.0 / sc, -bbox.origin.y + 2.0 / sc);
            CTFontDrawGlyphs(font, &glyph, &pos, 1, ctx);
            CGContextRelease(ctx);
            CGColorSpaceRelease(cs);

            MTLRegion reg = MTLRegionMake2D((NSUInteger)w->shelf_x, (NSUInteger)w->shelf_y, (NSUInteger)gw, (NSUInteger)gh);
            [w->glyph_atlas replaceRegion:reg mipmapLevel:0 withBytes:buf bytesPerRow:(NSUInteger)gw];
            free(buf);

            e->key = key;
            e->ax = (uint16_t)w->shelf_x;
            e->ay = (uint16_t)w->shelf_y;
            e->w = (uint16_t)gw;
            e->h = (uint16_t)gh;
            e->bx = (int16_t)floorf((float)bbox.origin.x * sc - 2.0f);
            e->by = (int16_t)floorf((float)bbox.origin.y * sc - 2.0f);
            e->used = 1;

            w->shelf_x += gw + 1;
            if (gh > w->shelf_h) w->shelf_h = gh;
            return e;
        }
    }
    return NULL;
}

// ─── Complete Tabler SVG Stroke Rasterizer (24x24 viewBox -> 48x48 Retina tile) ─
// Implements W3C SVG 1.1 F.6.5 endpoint-to-center elliptical arc conversion so
// circles and rounded paths in Tabler SVGs render accurately.

static float parse_num(const char **p) {
    while (**p && (isspace((unsigned char)**p) || **p == ',')) (*p)++;
    char *end = NULL;
    float v = strtof(*p, &end);
    if (end == *p) return 0.0f;
    *p = end;
    return v;
}

static int parse_flag(const char **p) {
    while (**p && (isspace((unsigned char)**p) || **p == ',')) (*p)++;
    if (**p == '0' || **p == '1') {
        int v = (**p == '1') ? 1 : 0;
        (*p)++;
        return v;
    }
    return 0;
}

static void add_svg_arc(CGMutablePathRef path, float x1, float y1, float rx, float ry,
                        float phi_deg, int large_arc, int sweep, float x2, float y2) {
    if (fabsf(x1 - x2) < 1e-5f && fabsf(y1 - y2) < 1e-5f) return;
    rx = fabsf(rx); ry = fabsf(ry);
    if (rx < 1e-5f || ry < 1e-5f) { CGPathAddLineToPoint(path, NULL, x2, y2); return; }

    double phi = (double)phi_deg * M_PI / 180.0;
    double cphi = cos(phi), sphi = sin(phi);
    double dx2 = (x1 - x2) * 0.5, dy2 = (y1 - y2) * 0.5;
    double x1p = cphi * dx2 + sphi * dy2;
    double y1p = -sphi * dx2 + cphi * dy2;

    double rx2 = (double)rx * rx, ry2 = (double)ry * ry;
    double x1p2 = x1p * x1p, y1p2 = y1p * y1p;
    double lam = x1p2 / rx2 + y1p2 / ry2;
    if (lam > 1.0) {
        double sl = sqrt(lam);
        rx = (float)(rx * sl); ry = (float)(ry * sl);
        rx2 = (double)rx * rx; ry2 = (double)ry * ry;
    }

    double num = rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2;
    double den = rx2 * y1p2 + ry2 * x1p2;
    double sq = (den > 1e-12 && num > 0.0) ? sqrt(num / den) : 0.0;
    if (large_arc == sweep) sq = -sq;

    double cxp = sq * (rx * y1p / ry);
    double cyp = sq * -(ry * x1p / rx);
    double cx = cphi * cxp - sphi * cyp + (x1 + x2) * 0.5;
    double cy = sphi * cxp + cphi * cyp + (y1 + y2) * 0.5;

    double ux = (x1p - cxp) / rx, uy = (y1p - cyp) / ry;
    double vx = (-x1p - cxp) / rx, vy = (-y1p - cyp) / ry;

    double n1 = sqrt(ux * ux + uy * uy);
    double theta1 = acos(fmax(-1.0, fmin(1.0, ux / (n1 > 1e-12 ? n1 : 1.0))));
    if (uy < 0.0) theta1 = -theta1;

    double n2 = sqrt((ux * ux + uy * uy) * (vx * vx + vy * vy));
    double dtheta = acos(fmax(-1.0, fmin(1.0, (ux * vx + uy * vy) / (n2 > 1e-12 ? n2 : 1.0))));
    if (ux * vy - uy * vx < 0.0) dtheta = -dtheta;
    if (!sweep && dtheta > 0.0) dtheta -= 2.0 * M_PI;
    else if (sweep && dtheta < 0.0) dtheta += 2.0 * M_PI;

    int segs = (int)ceil(fabs(dtheta) / (M_PI * 0.5));
    if (segs < 1) segs = 1;
    double delta = dtheta / segs;
    double alpha = (4.0 / 3.0) * tan(delta * 0.25);

    double t1 = theta1;
    for (int i = 0; i < segs; i++) {
        double t2 = t1 + delta;
        double ct1 = cos(t1), st1 = sin(t1);
        double ct2 = cos(t2), st2 = sin(t2);

        double p1x = ct1 - alpha * st1, p1y = st1 + alpha * ct1;
        double p2x = ct2 + alpha * st2, p2y = st2 - alpha * ct2;
        double e2x = ct2, e2y = st2;

        double c1x = cphi * (rx * p1x) - sphi * (ry * p1y) + cx;
        double c1y = sphi * (rx * p1x) + cphi * (ry * p1y) + cy;
        double c2x = cphi * (rx * p2x) - sphi * (ry * p2y) + cx;
        double c2y = sphi * (rx * p2x) + cphi * (ry * p2y) + cy;
        double ex  = cphi * (rx * e2x) - sphi * (ry * e2y) + cx;
        double ey  = sphi * (rx * e2x) + cphi * (ry * e2y) + cy;

        CGPathAddCurveToPoint(path, NULL, (CGFloat)c1x, (CGFloat)c1y, (CGFloat)c2x, (CGFloat)c2y, (CGFloat)ex, (CGFloat)ey);
        t1 = t2;
    }
}

static void add_svg_path_d(CGMutablePathRef path, const char *d) {
    const char *p = d;
    float cx = 0, cy = 0, sx = 0, sy = 0;
    float last_c2x = 0, last_c2y = 0;
    char cmd = 0, prev_cmd = 0;
    while (*p) {
        while (*p && (isspace((unsigned char)*p) || *p == ',')) p++;
        if (!*p) break;
        if (isalpha((unsigned char)*p)) { cmd = *p++; }
        switch (cmd) {
            case 'M': case 'm': {
                float x = parse_num(&p), y = parse_num(&p);
                if (cmd == 'm') { x += cx; y += cy; }
                CGPathMoveToPoint(path, NULL, x, y);
                cx = sx = x; cy = sy = y;
                prev_cmd = cmd;
                cmd = (cmd == 'M') ? 'L' : 'l';
                break;
            }
            case 'L': case 'l': {
                float x = parse_num(&p), y = parse_num(&p);
                if (cmd == 'l') { x += cx; y += cy; }
                CGPathAddLineToPoint(path, NULL, x, y);
                cx = x; cy = y;
                prev_cmd = cmd;
                break;
            }
            case 'H': case 'h': {
                float x = parse_num(&p);
                if (cmd == 'h') x += cx;
                CGPathAddLineToPoint(path, NULL, x, cy);
                cx = x;
                prev_cmd = cmd;
                break;
            }
            case 'V': case 'v': {
                float y = parse_num(&p);
                if (cmd == 'v') y += cy;
                CGPathAddLineToPoint(path, NULL, cx, y);
                cy = y;
                prev_cmd = cmd;
                break;
            }
            case 'C': case 'c': {
                float x1 = parse_num(&p), y1 = parse_num(&p);
                float x2 = parse_num(&p), y2 = parse_num(&p);
                float x = parse_num(&p), y = parse_num(&p);
                if (cmd == 'c') { x1 += cx; y1 += cy; x2 += cx; y2 += cy; x += cx; y += cy; }
                CGPathAddCurveToPoint(path, NULL, x1, y1, x2, y2, x, y);
                last_c2x = x2; last_c2y = y2;
                cx = x; cy = y;
                prev_cmd = cmd;
                break;
            }
            case 'S': case 's': {
                float x1 = (prev_cmd == 'C' || prev_cmd == 'c' || prev_cmd == 'S' || prev_cmd == 's') ? (2.0f * cx - last_c2x) : cx;
                float y1 = (prev_cmd == 'C' || prev_cmd == 'c' || prev_cmd == 'S' || prev_cmd == 's') ? (2.0f * cy - last_c2y) : cy;
                float x2 = parse_num(&p), y2 = parse_num(&p);
                float x = parse_num(&p), y = parse_num(&p);
                if (cmd == 's') { x2 += cx; y2 += cy; x += cx; y += cy; }
                CGPathAddCurveToPoint(path, NULL, x1, y1, x2, y2, x, y);
                last_c2x = x2; last_c2y = y2;
                cx = x; cy = y;
                prev_cmd = cmd;
                break;
            }
            case 'Q': case 'q': {
                float x1 = parse_num(&p), y1 = parse_num(&p);
                float x = parse_num(&p), y = parse_num(&p);
                if (cmd == 'q') { x1 += cx; y1 += cy; x += cx; y += cy; }
                CGPathAddQuadCurveToPoint(path, NULL, x1, y1, x, y);
                cx = x; cy = y;
                prev_cmd = cmd;
                break;
            }
            case 'A': case 'a': {
                float rx = parse_num(&p), ry = parse_num(&p);
                float rot = parse_num(&p);
                int la = parse_flag(&p), sw = parse_flag(&p);
                float x = parse_num(&p), y = parse_num(&p);
                if (cmd == 'a') { x += cx; y += cy; }
                add_svg_arc(path, cx, cy, rx, ry, rot, la, sw, x, y);
                cx = x; cy = y;
                prev_cmd = cmd;
                break;
            }
            case 'Z': case 'z':
                CGPathCloseSubpath(path);
                cx = sx; cy = sy;
                prev_cmd = cmd;
                cmd = 0;
                break;
            default:
                p++;
                break;
        }
    }
}

static int64_t load_svg_icon_from_str_internal(ArcaMetalWin *w, int64_t icon_id, const char *s) {
    if (!w || icon_id < 0 || icon_id >= ICON_MAX || !s) return 0;
    @autoreleasepool {
        // Parse optional viewBox="minX minY vbW vbH" (defaults to Tabler 0 0 24 24)
        float vb_x = 0.0f, vb_y = 0.0f, vb_w = 24.0f, vb_h = 24.0f;
        const char *vbp = strstr(s, "viewBox=\"");
        if (vbp) {
            const char *vp = vbp + 9;
            float a = parse_num(&vp), b = parse_num(&vp), c = parse_num(&vp), d = parse_num(&vp);
            if (c > 0.0f && d > 0.0f) { vb_x = a; vb_y = b; vb_w = c; vb_h = d; }
        }
        int svg_filled = (strstr(s, "fill=\"currentColor\"") != NULL) ||
                         (strstr(s, "fill=\"#") != NULL && strstr(s, "stroke=\"currentColor\"") == NULL);

        CGMutablePathRef stroke_path = CGPathCreateMutable();
        CGMutablePathRef fill_path = CGPathCreateMutable();
        const char *cur = s;
        while ((cur = strstr(cur, "<path")) != NULL) {
            const char *end = strchr(cur, '>');
            if (!end) break;
            const char *snone = strstr(cur, "stroke=\"none\"");
            const char *pfill_cur = strstr(cur, "fill=\"currentColor\"");
            int is_fill_only = (pfill_cur && pfill_cur < end) || (svg_filled && (!strstr(cur, "fill=\"none\"") || strstr(cur, "fill=\"none\"") > end));
            int skip_stroke = (snone && snone < end);
            const char *dp = strstr(cur, "d=\"");
            if (dp && dp < end) {
                dp += 3;
                const char *de = strchr(dp, '"');
                if (de && de < end) {
                    size_t n = (size_t)(de - dp);
                    char *tmp = (char *)malloc(n + 1);
                    memcpy(tmp, dp, n); tmp[n] = '\0';
                    if (is_fill_only) add_svg_path_d(fill_path, tmp);
                    if (!skip_stroke && !svg_filled) add_svg_path_d(stroke_path, tmp);
                    free(tmp);
                }
            }
            cur = end + 1;
        }
        cur = s;
        while ((cur = strstr(cur, "<circle")) != NULL) {
            const char *end = strchr(cur, '>'); if (!end) break;
            const char *cxp = strstr(cur, "cx=\""); const char *cyp = strstr(cur, "cy=\""); const char *rp = strstr(cur, "r=\"");
            if (cxp && cyp && rp && cxp < end && cyp < end && rp < end) {
                float cx = strtof(cxp + 4, NULL), cy = strtof(cyp + 4, NULL), r = strtof(rp + 3, NULL);
                CGPathAddEllipseInRect(svg_filled ? fill_path : stroke_path, NULL, CGRectMake(cx - r, cy - r, r * 2, r * 2));
            }
            cur = end + 1;
        }
        cur = s;
        while ((cur = strstr(cur, "<rect")) != NULL) {
            const char *end = strchr(cur, '>'); if (!end) break;
            const char *xp = strstr(cur, "x=\""); const char *yp = strstr(cur, "y=\"");
            const char *wp = strstr(cur, "width=\""); const char *hp = strstr(cur, "height=\"");
            const char *rxp = strstr(cur, "rx=\"");
            if (xp && yp && wp && hp && xp < end && yp < end && wp < end && hp < end) {
                float rx_v = strtof(xp + 3, NULL), ry_v = strtof(yp + 3, NULL);
                float rw_v = strtof(wp + 7, NULL), rh_v = strtof(hp + 8, NULL);
                float rad = (rxp && rxp < end) ? strtof(rxp + 4, NULL) : 0.0f;
                CGMutablePathRef tgt = svg_filled ? fill_path : stroke_path;
                if (rad > 0.0f) {
                    CGPathAddRoundedRect(tgt, NULL, CGRectMake(rx_v, ry_v, rw_v, rh_v), rad, rad);
                } else {
                    CGPathAddRect(tgt, NULL, CGRectMake(rx_v, ry_v, rw_v, rh_v));
                }
            }
            cur = end + 1;
        }
        cur = s;
        while ((cur = strstr(cur, "<polyline")) != NULL) {
            const char *end = strchr(cur, '>'); if (!end) break;
            const char *pp = strstr(cur, "points=\"");
            if (pp && pp < end) {
                const char *p = pp + 8;
                int first = 1;
                while (p < end && *p != '"') {
                    float px = parse_num(&p);
                    float py = parse_num(&p);
                    if (first) { CGPathMoveToPoint(stroke_path, NULL, px, py); first = 0; }
                    else { CGPathAddLineToPoint(stroke_path, NULL, px, py); }
                    while (p < end && (isspace((unsigned char)*p) || *p == ',')) p++;
                }
            }
            cur = end + 1;
        }
        cur = s;
        while ((cur = strstr(cur, "<line")) != NULL) {
            const char *end = strchr(cur, '>'); if (!end) break;
            const char *x1p = strstr(cur, "x1=\""); const char *y1p = strstr(cur, "y1=\"");
            const char *x2p = strstr(cur, "x2=\""); const char *y2p = strstr(cur, "y2=\"");
            if (x1p && y1p && x2p && y2p && x1p < end && y1p < end && x2p < end && y2p < end) {
                CGPathMoveToPoint(stroke_path, NULL, strtof(x1p + 4, NULL), strtof(y1p + 4, NULL));
                CGPathAddLineToPoint(stroke_path, NULL, strtof(x2p + 4, NULL), strtof(y2p + 4, NULL));
            }
            cur = end + 1;
        }

        uint8_t *buf = (uint8_t *)calloc(ICON_TILE * ICON_TILE, 1);
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceGray();
        CGContextRef ctx = CGBitmapContextCreate(buf, ICON_TILE, ICON_TILE, 8, ICON_TILE, cs, (CGBitmapInfo)kCGImageAlphaNone);
        CGContextSetAllowsAntialiasing(ctx, true);
        CGContextSetShouldAntialias(ctx, true);
        float vb_max = fmaxf(vb_w, vb_h);
        float sc_x = (float)ICON_TILE / vb_max;
        float pad_x = ((vb_max - vb_w) * 0.5f) * sc_x;
        float pad_y = ((vb_max - vb_h) * 0.5f) * sc_x;
        CGContextTranslateCTM(ctx, pad_x, (CGFloat)ICON_TILE - pad_y);
        CGContextScaleCTM(ctx, sc_x, -sc_x);
        CGContextTranslateCTM(ctx, -vb_x, -vb_y);
        if (!CGPathIsEmpty(fill_path)) {
            CGContextSetGrayFillColor(ctx, 1.0, 1.0);
            CGContextAddPath(ctx, fill_path);
            CGContextFillPath(ctx);
        }
        if (!CGPathIsEmpty(stroke_path)) {
            CGContextSetGrayStrokeColor(ctx, 1.0, 1.0);
            CGContextSetLineWidth(ctx, 1.85 * (vb_max / 24.0f));
            CGContextSetLineCap(ctx, kCGLineCapRound);
            CGContextSetLineJoin(ctx, kCGLineJoinRound);
            CGContextAddPath(ctx, stroke_path);
            CGContextStrokePath(ctx);
        }
        CGContextRelease(ctx);
        CGColorSpaceRelease(cs);
        CGPathRelease(stroke_path);
        CGPathRelease(fill_path);

        int col = (int)(icon_id % 16);
        int row = (int)(icon_id / 16);
        int ox = col * ICON_TILE;
        int oy = row * ICON_TILE;
        MTLRegion reg = MTLRegionMake2D((NSUInteger)ox, (NSUInteger)oy, ICON_TILE, ICON_TILE);
        [w->icon_atlas replaceRegion:reg mipmapLevel:0 withBytes:buf bytesPerRow:ICON_TILE];
        free(buf);

        IconSlot *slot = &w->icons[icon_id];
        slot->loaded = 1;
        slot->u0 = (float)ox / (float)ICON_ATLAS_W;
        slot->v0 = (float)oy / (float)ICON_ATLAS_H;
        slot->u1 = (float)(ox + ICON_TILE) / (float)ICON_ATLAS_W;
        slot->v1 = (float)(oy + ICON_TILE) / (float)ICON_ATLAS_H;
        return 1;
    }
}

int64_t arca_native_load_svg_icon_str(int64_t handle, int64_t icon_id, const char *svg_str) {
    return load_svg_icon_from_str_internal((ArcaMetalWin *)(intptr_t)handle, icon_id, svg_str);
}

int64_t arca_native_load_svg_icon(int64_t handle, int64_t icon_id, const char *svg_path) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || icon_id < 0 || icon_id >= ICON_MAX || !svg_path) return 0;
    @autoreleasepool {
        NSString *svg = [NSString stringWithContentsOfFile:[NSString stringWithUTF8String:svg_path]
                                                  encoding:NSUTF8StringEncoding error:nil];
        if (!svg) return 0;
        return load_svg_icon_from_str_internal(w, icon_id, [svg UTF8String]);
    }
}

// ─── Public C ABI for Arca `pkg/native` ──────────────────────────────────────

int64_t arca_native_metal_available(void) {
    @autoreleasepool {
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        return dev ? 1 : 0;
    }
}

int64_t arca_native_window_open(const char *title, int64_t width, int64_t height) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
        [NSApp setAppearance:[NSAppearance appearanceNamed:NSAppearanceNameDarkAqua]];

        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        if (!dev) return 0;

        NSError *err = nil;
        id<MTLLibrary> lib = [dev newLibraryWithSource:[NSString stringWithUTF8String:ARCA_UI_MSL] options:nil error:&err];
        if (!lib) { fprintf(stderr, "MSL compile error: %s\n", [[err localizedDescription] UTF8String]); return 0; }

        MTLRenderPipelineDescriptor *qd = [[MTLRenderPipelineDescriptor alloc] init];
        qd.vertexFunction = [lib newFunctionWithName:@"vs_quad"];
        qd.fragmentFunction = [lib newFunctionWithName:@"fs_quad"];
        qd.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
        qd.colorAttachments[0].blendingEnabled = YES;
        qd.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        qd.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        qd.colorAttachments[0].sourceAlphaBlendFactor = MTLBlendFactorOne;
        qd.colorAttachments[0].destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        id<MTLRenderPipelineState> qpipe = [dev newRenderPipelineStateWithDescriptor:qd error:&err];
        if (!qpipe) return 0;

        MTLRenderPipelineDescriptor *gd = [[MTLRenderPipelineDescriptor alloc] init];
        gd.vertexFunction = [lib newFunctionWithName:@"vs_glyph"];
        gd.fragmentFunction = [lib newFunctionWithName:@"fs_glyph"];
        gd.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
        gd.colorAttachments[0].blendingEnabled = YES;
        gd.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        gd.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        gd.colorAttachments[0].sourceAlphaBlendFactor = MTLBlendFactorOne;
        gd.colorAttachments[0].destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        id<MTLRenderPipelineState> gpipe = [dev newRenderPipelineStateWithDescriptor:gd error:&err];
        if (!gpipe) return 0;

        MTLRenderPipelineDescriptor *td = [[MTLRenderPipelineDescriptor alloc] init];
        td.vertexFunction = [lib newFunctionWithName:@"vs_glyph"];
        td.fragmentFunction = [lib newFunctionWithName:@"fs_tex"];
        td.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
        td.colorAttachments[0].blendingEnabled = YES;
        td.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        td.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        td.colorAttachments[0].sourceAlphaBlendFactor = MTLBlendFactorOne;
        td.colorAttachments[0].destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        id<MTLRenderPipelineState> tpipe = [dev newRenderPipelineStateWithDescriptor:td error:&err];
        if (!tpipe) return 0;

        NSRect frame = NSMakeRect(0, 0, (CGFloat)width, (CGFloat)height);
        NSWindowStyleMask style = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                                  NSWindowStyleMaskMiniaturizable | NSWindowStyleMaskResizable |
                                  NSWindowStyleMaskFullSizeContentView;
        NSWindow *win = [[NSWindow alloc] initWithContentRect:frame styleMask:style backing:NSBackingStoreBuffered defer:NO];
        [win setTitle:[NSString stringWithUTF8String:(title ? title : "Arca")]];
        win.titleVisibility = NSWindowTitleHidden;
        win.titlebarAppearsTransparent = YES;
        win.acceptsMouseMovedEvents = YES;
        win.minSize = NSMakeSize(640, 480);
        [win center];

        NSView *cv = win.contentView;
        CGFloat scale = win.backingScaleFactor > 0 ? win.backingScaleFactor : 2.0;
        CAMetalLayer *layer = [CAMetalLayer layer];
        layer.device = dev;
        layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
        layer.framebufferOnly = YES;
        layer.maximumDrawableCount = 3;
        layer.presentsWithTransaction = NO;
        layer.contentsScale = scale;
        layer.contentsGravity = kCAGravityTopLeft;
        layer.autoresizingMask = kCALayerWidthSizable | kCALayerHeightSizable;
        layer.frame = cv.bounds;
        layer.drawableSize = CGSizeMake(cv.bounds.size.width * scale, cv.bounds.size.height * scale);
        cv.layer = layer;
        cv.wantsLayer = YES;

        MTLTextureDescriptor *atd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatR8Unorm
                                                                                       width:ATLAS_W height:ATLAS_H mipmapped:NO];
        atd.usage = MTLTextureUsageShaderRead;
        id<MTLTexture> gatlas = [dev newTextureWithDescriptor:atd];

        MTLTextureDescriptor *itd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatR8Unorm
                                                                                       width:ICON_ATLAS_W height:ICON_ATLAS_H mipmapped:NO];
        itd.usage = MTLTextureUsageShaderRead;
        id<MTLTexture> iatlas = [dev newTextureWithDescriptor:itd];

        id<MTLBuffer> qbuf = [dev newBufferWithLength:MAX_QUADS * sizeof(QuadInst) options:MTLResourceStorageModeShared];
        id<MTLBuffer> gbuf = [dev newBufferWithLength:MAX_GLYPHS * sizeof(GlyphInst) options:MTLResourceStorageModeShared];
        id<MTLBuffer> ibuf = [dev newBufferWithLength:MAX_ICONS_FRAME * sizeof(GlyphInst) options:MTLResourceStorageModeShared];
        id<MTLBuffer> tbuf = [dev newBufferWithLength:MAX_TEX_INSTS * sizeof(GlyphInst) options:MTLResourceStorageModeShared];

        [win makeKeyAndOrderFront:nil];
        [NSApp activateIgnoringOtherApps:YES];

        ArcaMetalWin *w = (ArcaMetalWin *)calloc(1, sizeof(ArcaMetalWin));
        w->window = win;
        w->layer = layer;
        w->device = dev;
        w->queue = [dev newCommandQueue];
        w->quad_pipe = qpipe;
        w->glyph_pipe = gpipe;
        w->tex_pipe = tpipe;
        w->glyph_atlas = gatlas;
        w->icon_atlas = iatlas;
        w->quad_buf = qbuf;
        w->glyph_buf = gbuf;
        w->icon_buf = ibuf;
        w->tex_buf = tbuf;
        w->shelf_x = 1; w->shelf_y = 1; w->shelf_h = 0;
        w->width = (float)cv.bounds.size.width;
        w->height = (float)cv.bounds.size.height;
        w->scale = (float)scale;
        w->layer_w = w->width;
        w->layer_h = w->height;
        w->layer_scale = w->scale;
        w->needs_resize = 0;
        ArcaWindowDelegate *del = [[ArcaWindowDelegate alloc] init];
        del.win = w;
        w->delegate = del;
        win.delegate = del;
        w->frame_cursor = 0;
        w->last_cursor = -1;
        return (int64_t)(intptr_t)w;
    }
}

double arca_native_win_width(int64_t h) { ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)h; return w ? (double)w->width : 0.0; }
double arca_native_win_height(int64_t h) { ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)h; return w ? (double)w->height : 0.0; }

void arca_native_begin_frame(int64_t handle, int64_t clear_rgba) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w) return;
    arca_scratch_begin();
    w->quad_count = 0;
    w->glyph_count = 0;
    w->icon_inst_count = 0;
    w->tex_inst_count = 0;
    w->op_count = 0;
    w->clip_depth = 0;
    w->frame_cursor = 0;
    w->anim_active = 0;
    w->caret_active = 0;
    w->link_hit_count = 0;
    w->clear_rgba = (uint32_t)clear_rgba;
    NSRect b = w->window.contentView.bounds;
    float sc = w->window.backingScaleFactor > 0 ? (float)w->window.backingScaleFactor : 2.0f;
    float nw = (float)b.size.width;
    float nh = (float)b.size.height;
    w->width = nw;
    w->height = nh;
    w->scale = sc;
    if (fabsf(nw - w->layer_w) > 0.5f || fabsf(nh - w->layer_h) > 0.5f || fabsf(sc - w->layer_scale) > 0.01f) {
        [CATransaction begin];
        [CATransaction setDisableActions:YES];
        w->layer.contentsScale = sc;
        w->layer.frame = b;
        w->layer.drawableSize = CGSizeMake(b.size.width * sc, b.size.height * sc);
        [CATransaction commit];
        w->layer_w = nw;
        w->layer_h = nh;
        w->layer_scale = sc;
    }
}

void arca_native_push_quad_ex(int64_t handle, double x, double y, double ww, double hh, double radius, double border_w, int64_t fill_rgba, int64_t border_rgba) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || w->quad_count >= MAX_QUADS || ww <= 0.0 || hh <= 0.0) return;
    uint32_t idx = w->quad_count++;
    QuadInst *q = &w->quads[idx];
    q->rect[0] = (float)x; q->rect[1] = (float)y; q->rect[2] = (float)ww; q->rect[3] = (float)hh;
    q->radius = (float)radius; q->border_w = (float)border_w;
    q->fill_rgba = (uint32_t)fill_rgba; q->border_rgba = (uint32_t)border_rgba;
    memset(q->_pad, 0, sizeof(q->_pad));
    push_op_batch(w, OP_QUAD, idx);
}

void arca_native_push_quad(int64_t handle, double x, double y, double ww, double hh, double radius, int64_t rgba) {
    arca_native_push_quad_ex(handle, x, y, ww, hh, radius, 0.0, rgba, 0);
}

void arca_native_push_clip(int64_t handle, double x, double y, double ww, double hh) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || w->clip_depth >= MAX_CLIP_STACK || w->op_count >= MAX_DRAW_OPS) return;
    float nx = (float)x, ny = (float)y, nw = (float)ww, nh = (float)hh;
    if (w->clip_depth > 0) {
        float *p = w->clip_stack[w->clip_depth - 1];
        float x1 = fmaxf(nx, p[0]), y1 = fmaxf(ny, p[1]);
        float x2 = fminf(nx + nw, p[0] + p[2]), y2 = fminf(ny + nh, p[1] + p[3]);
        nx = x1; ny = y1; nw = fmaxf(0.0f, x2 - x1); nh = fmaxf(0.0f, y2 - y1);
    }
    w->clip_stack[w->clip_depth][0] = nx; w->clip_stack[w->clip_depth][1] = ny;
    w->clip_stack[w->clip_depth][2] = nw; w->clip_stack[w->clip_depth][3] = nh;
    w->clip_depth++;
    DrawOp *op = &w->ops[w->op_count++];
    op->kind = OP_CLIP; op->cx = nx; op->cy = ny; op->cw = nw; op->ch = nh;
}

void arca_native_pop_clip(int64_t handle) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || w->clip_depth <= 0 || w->op_count >= MAX_DRAW_OPS) return;
    w->clip_depth--;
    DrawOp *op = &w->ops[w->op_count++];
    op->kind = OP_CLIP;
    if (w->clip_depth > 0) {
        float *p = w->clip_stack[w->clip_depth - 1];
        op->cx = p[0]; op->cy = p[1]; op->cw = p[2]; op->ch = p[3];
    } else {
        op->cx = 0; op->cy = 0; op->cw = w->width; op->ch = w->height;
    }
}

void arca_native_draw_icon(int64_t handle, int64_t icon_id, double x, double y, double size, int64_t rgba) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || icon_id < 0 || icon_id >= ICON_MAX || !w->icons[icon_id].loaded || w->icon_inst_count >= MAX_ICONS_FRAME) return;
    IconSlot *s = &w->icons[icon_id];
    uint32_t idx = w->icon_inst_count++;
    GlyphInst *g = &w->icon_insts[idx];
    g->rect[0] = (float)x; g->rect[1] = (float)y; g->rect[2] = (float)size; g->rect[3] = (float)size;
    g->uv[0] = s->u0; g->uv[1] = s->v0; g->uv[2] = s->u1; g->uv[3] = s->v1;
    g->rgba = (uint32_t)rgba; g->_p0 = g->_p1 = g->_p2 = 0;
    push_op_batch(w, OP_ICON, idx);
}

static void emit_ctline(ArcaMetalWin *w, CTLineRef line, int face, int size_slot, float x, float baseline_y, uint32_t rgba) {
    CFArrayRef runs = CTLineGetGlyphRuns(line);
    CFIndex runCount = CFArrayGetCount(runs);
    float sc = w->scale;
    // First pass: emit subtle rounded pill backgrounds for inline `code` runs & track/underline hovered Markdown links
    for (CFIndex r = 0; r < runCount; r++) {
        CTRunRef run = (CTRunRef)CFArrayGetValueAtIndex(runs, r);
        NSDictionary *attrs = (__bridge NSDictionary *)CTRunGetAttributes(run);
        NSNumber *isCode = attrs[@"ArcaCodeBg"];
        if (isCode && [isCode intValue] > 0) {
            CGFloat asc = 0, desc = 0, lead = 0;
            double rw = CTRunGetTypographicBounds(run, CFRangeMake(0, 0), &asc, &desc, &lead);
            CGPoint pt = CGPointZero;
            CTRunGetPositions(run, CFRangeMake(0, 1), &pt);
            int is_light_pill = ([isCode intValue] == 2);
            int64_t p_fill = is_light_pill ? (int64_t)0xEBEAE7FF : (int64_t)0x26253BFF;
            int64_t p_bord = is_light_pill ? (int64_t)0xD6D3D1FF : (int64_t)0x383652FF;
            arca_native_push_quad_ex(
                (int64_t)(intptr_t)w,
                (double)(x + (float)pt.x) - 2.5,
                (double)(baseline_y - (float)asc) - 1.0,
                rw + 5.0,
                (double)(asc + desc) + 2.0,
                4.0, 1.0, p_fill, p_bord
            );
        }
        NSString *linkUrl = attrs[@"ArcaLinkURL"];
        if (linkUrl && linkUrl.length > 0) {
            CGFloat asc = 0, desc = 0, lead = 0;
            double rw = CTRunGetTypographicBounds(run, CFRangeMake(0, 0), &asc, &desc, &lead);
            CGPoint pt = CGPointZero;
            CTRunGetPositions(run, CFRangeMake(0, 1), &pt);
            float lx = x + (float)pt.x;
            float ly = baseline_y - (float)asc - 1.0f;
            float lw = (float)rw;
            float lh = (float)(asc + desc) + 2.0f;
            float cx0 = lx, cy0 = ly, cx1 = lx + lw, cy1 = ly + lh;
            if (w->clip_depth > 0) {
                float *cp = w->clip_stack[w->clip_depth - 1];
                if (cx0 < cp[0]) cx0 = cp[0];
                if (cy0 < cp[1]) cy0 = cp[1];
                if (cx1 > cp[0] + cp[2]) cx1 = cp[0] + cp[2];
                if (cy1 > cp[1] + cp[3]) cy1 = cp[1] + cp[3];
            }
            if (cx1 > cx0 && cy1 > cy0) {
                if (w->link_hit_count < MAX_LINK_HITS) {
                    LinkHit *lh_slot = &w->link_hits[w->link_hit_count++];
                    lh_slot->x = cx0; lh_slot->y = cy0;
                    lh_slot->w = cx1 - cx0; lh_slot->h = cy1 - cy0;
                    const char *u8 = [linkUrl UTF8String];
                    if (u8) { strncpy(lh_slot->url, u8, sizeof(lh_slot->url) - 1); lh_slot->url[sizeof(lh_slot->url) - 1] = '\0'; }
                    else { lh_slot->url[0] = '\0'; }
                }
                if (w->ev_x >= cx0 && w->ev_x <= cx1 && w->ev_y >= cy0 && w->ev_y <= cy1) {
                    NSNumber *colNum = attrs[@"ArcaRGBA"];
                    uint32_t ucol = colNum ? (uint32_t)[colNum unsignedIntValue] : rgba;
                    arca_native_push_quad((int64_t)(intptr_t)w, (double)lx, (double)(baseline_y + 1.5f), (double)lw, 1.0, 0.0, (int64_t)ucol);
                    w->frame_cursor = 1;
                }
            }
        }
    }
    // Second pass: emit glyphs
    for (CFIndex r = 0; r < runCount; r++) {
        CTRunRef run = (CTRunRef)CFArrayGetValueAtIndex(runs, r);
        CFDictionaryRef attrs = CTRunGetAttributes(run);
        NSDictionary *nsAttrs = (__bridge NSDictionary *)attrs;
        NSNumber *faceNum = nsAttrs[@"ArcaFace"];
        NSNumber *colNum = nsAttrs[@"ArcaRGBA"];
        int runFace = faceNum ? [faceNum intValue] : face;
        uint32_t runRgba = colNum ? (uint32_t)[colNum unsignedIntValue] : rgba;
        CTFontRef runFont = (CTFontRef)CFDictionaryGetValue(attrs, kCTFontAttributeName);
        if (!runFont) runFont = get_font(w, runFace, (double)size_slot * 0.5);
        int runSlot = runFont ? size_to_half_slot(CTFontGetSize(runFont)) : size_slot;
        CFIndex n = CTRunGetGlyphCount(run);
        if (n <= 0) continue;
        CGGlyph *gs = (CGGlyph *)malloc((size_t)n * sizeof(CGGlyph));
        CGPoint *ps = (CGPoint *)malloc((size_t)n * sizeof(CGPoint));
        CTRunGetGlyphs(run, CFRangeMake(0, n), gs);
        CTRunGetPositions(run, CFRangeMake(0, n), ps);
        for (CFIndex i = 0; i < n; i++) {
            if (w->glyph_count >= MAX_GLYPHS) break;
            GlyphEntry *e = lookup_or_raster_glyph(w, runFont, runFace, runSlot, gs[i]);
            if (!e || e->w == 0 || e->h == 0) continue;
            uint32_t idx = w->glyph_count++;
            GlyphInst *inst = &w->glyphs[idx];
            float gx = x + (float)ps[i].x + (float)e->bx / sc;
            float gy = baseline_y - ((float)e->by + (float)e->h) / sc;
            inst->rect[0] = gx; inst->rect[1] = gy;
            inst->rect[2] = (float)e->w / sc; inst->rect[3] = (float)e->h / sc;
            inst->uv[0] = (float)e->ax / (float)ATLAS_W;
            inst->uv[1] = (float)e->ay / (float)ATLAS_H;
            inst->uv[2] = (float)(e->ax + e->w) / (float)ATLAS_W;
            inst->uv[3] = (float)(e->ay + e->h) / (float)ATLAS_H;
            inst->rgba = runRgba; inst->_p0 = inst->_p1 = inst->_p2 = 0;
            push_op_batch(w, OP_GLYPH, idx);
        }
        free(gs); free(ps);
    }
}

void arca_native_draw_text(int64_t handle, const char *text, double x, double y, double size, int64_t face, int64_t rgba) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || !text || !text[0]) return;
    @autoreleasepool {
        int slot = size_to_half_slot(size);
        CTFontRef font = get_font(w, (int)face, size);
        NSString *ns = [NSString stringWithUTF8String:text];
        if (!ns) return;
        NSDictionary *attrs = @{ (id)kCTFontAttributeName: (__bridge id)font };
        NSAttributedString *as = [[NSAttributedString alloc] initWithString:ns attributes:attrs];
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)as);
        CGFloat ascent = CTFontGetAscent(font);
        emit_ctline(w, line, (int)face, slot, (float)x, (float)y + (float)ascent, (uint32_t)rgba);
        CFRelease(line);
    }
}

double arca_native_draw_text_advance(int64_t handle, const char *text, double x, double y, double size, int64_t face, int64_t rgba) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || !text || !text[0]) return 0.0;
    @autoreleasepool {
        int slot = size_to_half_slot(size);
        CTFontRef font = get_font(w, (int)face, size);
        NSString *ns = [NSString stringWithUTF8String:text];
        if (!ns) return 0.0;
        NSDictionary *attrs = @{ (id)kCTFontAttributeName: (__bridge id)font };
        NSAttributedString *as = [[NSAttributedString alloc] initWithString:ns attributes:attrs];
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)as);
        CGFloat ascent = CTFontGetAscent(font);
        double adv = CTLineGetTypographicBounds(line, NULL, NULL, NULL);
        emit_ctline(w, line, (int)face, slot, (float)x, (float)y + (float)ascent, (uint32_t)rgba);
        CFRelease(line);
        return adv;
    }
}

static double layout_text_wrapped_internal(ArcaMetalWin *w, const char *text, double x, double y,
                                           double max_w, double size, int64_t face, double line_h,
                                           uint32_t rgba, int do_draw) {
    if (!w || !text || !text[0] || max_w <= 10.0) return 0.0;
    @autoreleasepool {
        int slot = size_to_half_slot(size);
        CTFontRef font = get_font(w, (int)face, size);
        NSString *ns = [NSString stringWithUTF8String:text];
        if (!ns) return 0.0;
        NSArray<NSString *> *paras = [ns componentsSeparatedByString:@"\n"];
        NSDictionary *attrs = @{ (id)kCTFontAttributeName: (__bridge id)font };
        CGFloat ascent = CTFontGetAscent(font);
        float cur_y = (float)y;

        for (NSString *para in paras) {
            if (do_draw && cur_y > w->height + line_h * 2.0) break;
            if (para.length == 0) {
                cur_y += (float)line_h;
                continue;
            }
            NSAttributedString *as = [[NSAttributedString alloc] initWithString:para attributes:attrs];
            CTTypesetterRef ts = CTTypesetterCreateWithAttributedString((__bridge CFAttributedStringRef)as);
            CFIndex len = (CFIndex)para.length;
            CFIndex pos = 0;
            while (pos < len) {
                if (do_draw && cur_y > w->height + line_h * 2.0) break;
                CFIndex cnt = CTTypesetterSuggestLineBreak(ts, pos, max_w);
                if (cnt <= 0) cnt = 1;
                if (do_draw && cur_y > -line_h * 2.0 && cur_y < w->height + line_h * 2.0) {
                    CTLineRef line = CTTypesetterCreateLine(ts, CFRangeMake(pos, cnt));
                    emit_ctline(w, line, (int)face, slot, (float)x, cur_y + (float)ascent, rgba);
                    CFRelease(line);
                }
                pos += cnt;
                cur_y += (float)line_h;
            }
            CFRelease(ts);
        }
        return (double)(cur_y - (float)y);
    }
}

static NSAttributedString *build_rich_md_para(ArcaMetalWin *w, NSString *work, double effSize, int baseFace, uint32_t baseRgba, int headingMode) {
    uint32_t br = (baseRgba >> 24) & 255u;
    uint32_t bg = (baseRgba >> 16) & 255u;
    uint32_t bb = (baseRgba >> 8) & 255u;
    uint32_t luma = (br * 299u + bg * 587u + bb * 114u) / 1000u;
    int isLight = (luma < 128u);

    uint32_t boldRgba   = isLight ? 0x111114FFu : 0xF5F5FAFFu;
    uint32_t italicRgba = isLight ? 0x57534EFFu : 0xC8C7DBFFu;
    uint32_t codeRgba   = isLight ? 0x1E293BFFu : 0xE2E8F0FFu;
    uint32_t linkRgba   = isLight ? 0x2563EBFFu : 0x60A5FAFFu;
    int codeBgMode      = isLight ? 2 : 1;

    CTFontRef regFont = get_font(w, headingMode ? 4 : baseFace, effSize);
    CTFontRef boldFont = get_font(w, 4, effSize);
    CTFontRef italicFont = get_font(w, 6, effSize);
    CTFontRef monoFont = get_font(w, 3, effSize * 0.90);
    NSDictionary *regAttrs = @{
        (id)kCTFontAttributeName: (__bridge id)regFont,
        @"ArcaFace": @(headingMode ? 4 : baseFace),
        @"ArcaRGBA": @(headingMode ? boldRgba : baseRgba)
    };
    NSDictionary *boldAttrs = @{
        (id)kCTFontAttributeName: (__bridge id)boldFont,
        @"ArcaFace": @(4),
        @"ArcaRGBA": @(boldRgba)
    };
    NSDictionary *italicAttrs = @{
        (id)kCTFontAttributeName: (__bridge id)italicFont,
        @"ArcaFace": @(6),
        @"ArcaRGBA": @(italicRgba)
    };
    NSDictionary *boldItalicAttrs = @{
        (id)kCTFontAttributeName: (__bridge id)italicFont,
        @"ArcaFace": @(6),
        @"ArcaRGBA": @(boldRgba)
    };
    NSDictionary *codeAttrs = @{
        (id)kCTFontAttributeName: (__bridge id)monoFont,
        @"ArcaFace": @(3),
        @"ArcaRGBA": @(codeRgba),
        @"ArcaCodeBg": @(codeBgMode)
    };
    NSDictionary *linkAttrs = @{
        (id)kCTFontAttributeName: (__bridge id)get_font(w, 1, effSize),
        @"ArcaFace": @(1),
        @"ArcaRGBA": @(linkRgba)
    };

    NSMutableAttributedString *out = [[NSMutableAttributedString alloc] init];
    NSUInteger len = work.length;
    NSUInteger i = 0;
    NSMutableString *buf = [NSMutableString string];
    int inBold = 0;
    int inItalic = 0;
    int inCode = 0;

    #define FLUSH_MD_BUF() do { \
        if (buf.length > 0) { \
            NSDictionary *a = inCode ? codeAttrs : ((inBold && inItalic) ? boldItalicAttrs : (inBold ? boldAttrs : (inItalic ? italicAttrs : regAttrs))); \
            [out appendAttributedString:[[NSAttributedString alloc] initWithString:buf attributes:a]]; \
            [buf setString:@""]; \
        } \
    } while (0)

    while (i < len) {
        unichar c = [work characterAtIndex:i];
        // Markdown link: [label](url) -> render clean blue `label`
        if (!inCode && c == '[') {
            NSRange closeB = [work rangeOfString:@"](" options:0 range:NSMakeRange(i + 1, len - (i + 1))];
            if (closeB.location != NSNotFound) {
                NSUInteger urlStart = closeB.location + 2;
                NSRange closeP = [work rangeOfString:@")" options:0 range:NSMakeRange(urlStart, len - urlStart)];
                if (closeP.location != NSNotFound && closeB.location > i + 1) {
                    FLUSH_MD_BUF();
                    NSString *lbl = [work substringWithRange:NSMakeRange(i + 1, closeB.location - (i + 1))];
                    NSString *urlStr = [work substringWithRange:NSMakeRange(urlStart, closeP.location - urlStart)];
                    // Strip backticks inside link label cleanly
                    if (lbl.length >= 2 && [lbl hasPrefix:@"`"] && [lbl hasSuffix:@"`"]) {
                        lbl = [lbl substringWithRange:NSMakeRange(1, lbl.length - 2)];
                    }
                    NSMutableDictionary *la = [linkAttrs mutableCopy];
                    la[@"ArcaLinkURL"] = urlStr;
                    [out appendAttributedString:[[NSAttributedString alloc] initWithString:lbl attributes:la]];
                    i = closeP.location + 1;
                    continue;
                }
            }
        }
        // Bold toggle: **
        if (!inCode && c == '*' && i + 1 < len && [work characterAtIndex:i + 1] == '*') {
            FLUSH_MD_BUF();
            inBold = !inBold;
            i += 2;
            continue;
        }
        // Italic toggle: * (works standalone AND nested inside bold, e.g. **1. Title *(note)***)
        if (!inCode && c == '*') {
            int nextNonSpace = (i + 1 < len && [work characterAtIndex:i + 1] != ' ');
            int prevNonSpace = (i > 0 && [work characterAtIndex:i - 1] != ' ');
            if (inItalic ? prevNonSpace : nextNonSpace) {
                FLUSH_MD_BUF();
                inItalic = !inItalic;
                i += 1;
                continue;
            }
        }
        // Inline code toggle: `
        if (c == '`') {
            FLUSH_MD_BUF();
            inCode = !inCode;
            i += 1;
            continue;
        }
        [buf appendFormat:@"%C", c];
        i += 1;
    }
    FLUSH_MD_BUF();
    #undef FLUSH_MD_BUF
    return out;
}

double arca_native_draw_rich_text_wrapped(int64_t handle, const char *text, double x, double y, double max_w, double size, int64_t face, double line_h, int64_t rgba) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || !text || !text[0] || max_w <= 10.0) return 0.0;
    @autoreleasepool {
        uint32_t ucol = (uint32_t)rgba;
        uint32_t luma = (((ucol >> 24) & 255u) * 299u + ((ucol >> 16) & 255u) * 587u + ((ucol >> 8) & 255u) * 114u) / 1000u;
        int isLight = (luma < 128u);
        int64_t hrRgba = isLight ? (int64_t)0xE2E0DBFF : (int64_t)0x2E2C44FF;
        int64_t bqRgba = isLight ? (int64_t)0x6366F199 : (int64_t)0x6366F1BB;
        int64_t dotRgba = isLight ? (int64_t)0x78716CFF : (int64_t)0x94A3B8CC;

        int slot = size_to_half_slot(size);
        CTFontRef baseFont = get_font(w, (int)face, size);
        NSString *ns = [NSString stringWithUTF8String:text];
        if (!ns) return 0.0;
        NSArray<NSString *> *paras = [ns componentsSeparatedByString:@"\n"];
        CGFloat baseAscent = CTFontGetAscent(baseFont);
        float cur_y = (float)y;

        for (NSString *para in paras) {
            if (cur_y > w->height + line_h * 2.0) break;
            NSString *trimmed = [para stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceCharacterSet]];
            if (trimmed.length == 0) {
                cur_y += (float)(line_h * 0.62);
                continue;
            }
            // Horizontal rule: --- / *** / ___
            if ([trimmed isEqualToString:@"---"] || [trimmed isEqualToString:@"***"] || [trimmed isEqualToString:@"___"]) {
                if (cur_y > -line_h && cur_y < w->height + line_h) {
                    arca_native_push_quad(handle, x, (double)cur_y + line_h * 0.36, max_w, 1.0, 0.0, hrRgba);
                }
                cur_y += (float)(line_h * 0.78);
                continue;
            }

            // Detect leading indentation, headings, blockquotes, and bullet lists
            NSUInteger leadSpaces = 0;
            while (leadSpaces < para.length && ([para characterAtIndex:leadSpaces] == ' ' || [para characterAtIndex:leadSpaces] == '\t')) {
                leadSpaces++;
            }
            NSString *work = [para substringFromIndex:leadSpaces];
            int headingMode = 0;
            double effSize = size;
            double effLineH = line_h;
            double indentX = 0.0;
            int bulletKind = 0; // 1 = filled dot, 2 = hollow circle, 3 = unchecked box, 4 = checked box
            int isQuote = 0;

            if ([work hasPrefix:@"#### "]) { work = [work substringFromIndex:5]; headingMode = 1; effSize = size + 1.0; effLineH = line_h + 2.0; }
            else if ([work hasPrefix:@"### "]) { work = [work substringFromIndex:4]; headingMode = 1; effSize = size + 1.5; effLineH = line_h + 3.0; }
            else if ([work hasPrefix:@"## "]) { work = [work substringFromIndex:3]; headingMode = 1; effSize = size + 2.5; effLineH = line_h + 4.5; }
            else if ([work hasPrefix:@"# "]) { work = [work substringFromIndex:2]; headingMode = 1; effSize = size + 4.0; effLineH = line_h + 6.0; }
            else if ([work hasPrefix:@"> "]) { work = [work substringFromIndex:2]; isQuote = 1; indentX = 14.0; }
            else if ([work hasPrefix:@"- [ ] "] || [work hasPrefix:@"* [ ] "] || [work hasPrefix:@"• [ ] "]) {
                work = [work substringFromIndex:6];
                bulletKind = 3;
                indentX = (leadSpaces >= 2) ? 38.0 : 22.0;
            } else if ([work hasPrefix:@"- [x] "] || [work hasPrefix:@"- [X] "] || [work hasPrefix:@"* [x] "] || [work hasPrefix:@"* [X] "]) {
                work = [work substringFromIndex:6];
                bulletKind = 4;
                indentX = (leadSpaces >= 2) ? 38.0 : 22.0;
            } else if ([work hasPrefix:@"- "] || [work hasPrefix:@"* "] || [work hasPrefix:@"• "]) {
                work = [work substringFromIndex:2];
                if (leadSpaces >= 2) { bulletKind = 2; indentX = 36.0; }
                else { bulletKind = 1; indentX = 18.0; }
            }

            if (headingMode && cur_y > (float)y + 2.0f) {
                cur_y += 3.0f;
            }

            double effMaxW = max_w - indentX;
            if (effMaxW < 30.0) effMaxW = 30.0;
            CTFontRef lineFont = get_font(w, headingMode ? 4 : (int)face, effSize);
            CGFloat ascent = headingMode ? CTFontGetAscent(lineFont) : baseAscent;
            int effSlot = headingMode ? size_to_half_slot(effSize) : slot;

            NSAttributedString *as = build_rich_md_para(w, work, effSize, (int)face, ucol, headingMode);
            CTTypesetterRef ts = CTTypesetterCreateWithAttributedString((__bridge CFAttributedStringRef)as);
            CFIndex len = (CFIndex)as.length;
            CFIndex pos = 0;
            float paraStartY = cur_y;
            int firstLine = 1;
            while (pos < len) {
                if (cur_y > w->height + effLineH * 2.0) break;
                CFIndex cnt = CTTypesetterSuggestLineBreak(ts, pos, effMaxW);
                if (cnt <= 0) cnt = 1;
                if (cur_y > -effLineH * 2.0) {
                    if (firstLine && bulletKind == 1) {
                        arca_native_push_quad(handle, x + 6.0, (double)cur_y + effLineH * 0.38, 4.2, 4.2, 2.1, dotRgba);
                    } else if (firstLine && bulletKind == 2) {
                        arca_native_push_quad_ex(handle, x + 23.0, (double)cur_y + effLineH * 0.38, 4.5, 4.5, 2.25, 1.1, 0, dotRgba);
                    } else if (firstLine && bulletKind == 3) {
                        double cbx = x + ((leadSpaces >= 2) ? 20.0 : 4.0);
                        arca_native_push_quad_ex(handle, cbx, (double)cur_y + effLineH * 0.22, 11.5, 11.5, 2.5, 1.1, 0, dotRgba);
                    } else if (firstLine && bulletKind == 4) {
                        double cbx = x + ((leadSpaces >= 2) ? 20.0 : 4.0);
                        arca_native_push_quad_ex(handle, cbx, (double)cur_y + effLineH * 0.22, 11.5, 11.5, 2.5, 1.0, (int64_t)0x6366F1FF, (int64_t)0x818CF8FF);
                        arca_native_push_quad(handle, cbx + 3.2, (double)cur_y + effLineH * 0.22 + 5.0, 5.0, 1.6, 0.8, (int64_t)0xFFFFFFFF);
                    }
                    CTLineRef line = CTTypesetterCreateLine(ts, CFRangeMake(pos, cnt));
                    emit_ctline(w, line, headingMode ? 4 : (int)face, effSlot, (float)(x + indentX), cur_y + (float)ascent, ucol);
                    CFRelease(line);
                }
                firstLine = 0;
                pos += cnt;
                cur_y += (float)effLineH;
            }
            if (isQuote && cur_y > paraStartY && cur_y > -effLineH && paraStartY < w->height + effLineH) {
                arca_native_push_quad(handle, x + 2.0, (double)paraStartY + 2.0, 2.5, (double)(cur_y - paraStartY) - 4.0, 1.25, bqRgba);
            }
            CFRelease(ts);
        }
        return (double)(cur_y - (float)y);
    }
}

static int is_code_keyword(const char *s, size_t n) {
    static const char *kws[] = {
        "import", "from", "export", "function", "fn", "const", "let", "var", "mut",
        "if", "else", "while", "for", "return", "struct", "class", "interface", "enum",
        "extend", "impl", "pub", "match", "switch", "case", "default", "break", "continue",
        "async", "await", "try", "catch", "throw", "new", "this", "self", "needs",
        "true", "false", "null", "nil", "none", "package", "func", "type", "defer",
        "go", "chan", "select", "def", "in", "not", "and", "or", "as", "extern", "static"
    };
    size_t cnt = sizeof(kws) / sizeof(kws[0]);
    for (size_t i = 0; i < cnt; i++) {
        if (strlen(kws[i]) == n && memcmp(s, kws[i], n) == 0) return 1;
    }
    return 0;
}

static int is_code_prim_type(const char *s, size_t n) {
    static const char *tys[] = {
        "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "f32", "f64",
        "bool", "string", "void", "any", "int", "float", "char", "usize", "isize", "byte"
    };
    size_t cnt = sizeof(tys) / sizeof(tys[0]);
    for (size_t i = 0; i < cnt; i++) {
        if (strlen(tys[i]) == n && memcmp(s, tys[i], n) == 0) return 1;
    }
    return 0;
}

static NSAttributedString *build_syntax_code_line(ArcaMetalWin *w, const char *line_utf8, double size, int isLight) {
    uint32_t c_ident   = isLight ? 0x1C1917FFu : 0xE2E8F0FFu;
    uint32_t c_kw      = isLight ? 0x7E22CEFFu : 0xC678DDFFu;
    uint32_t c_str     = isLight ? 0x15803DFFu : 0x98C379FFu;
    uint32_t c_comment = isLight ? 0x78716CFFu : 0x6E738DFFu;
    uint32_t c_type    = isLight ? 0xB45309FFu : 0xE5C07BFFu;
    uint32_t c_fn      = isLight ? 0x1D4ED8FFu : 0x61AFEFFFu;
    uint32_t c_num     = isLight ? 0xC2410CFFu : 0xD19A66FFu;
    uint32_t c_punct   = isLight ? 0x57534EFFu : 0x94A3B8FFu;

    CTFontRef monoFont = get_font(w, 3, size);
    NSMutableAttributedString *out = [[NSMutableAttributedString alloc] init];
    if (!line_utf8 || !line_utf8[0]) return out;

    size_t len = strlen(line_utf8);
    size_t i = 0;
    while (i < len) {
        size_t start = i;
        uint32_t col = c_ident;
        char c = line_utf8[i];

        if ((c == '/' && i + 1 < len && (line_utf8[i + 1] == '/' || line_utf8[i + 1] == '*')) ||
            (c == '#' && (i == 0 || line_utf8[i - 1] == ' ' || line_utf8[i - 1] == '\t'))) {
            col = c_comment;
            i = len;
        } else if (c == '"' || c == '\'' || c == '`') {
            char q = c;
            i++;
            while (i < len) {
                if (line_utf8[i] == '\\' && i + 1 < len) { i += 2; continue; }
                if (line_utf8[i] == q) { i++; break; }
                i++;
            }
            col = c_str;
        } else if (isdigit((unsigned char)c)) {
            i++;
            while (i < len && (isalnum((unsigned char)line_utf8[i]) || line_utf8[i] == '.' || line_utf8[i] == '_')) i++;
            col = c_num;
        } else if (isalpha((unsigned char)c) || c == '_') {
            i++;
            while (i < len && (isalnum((unsigned char)line_utf8[i]) || line_utf8[i] == '_')) i++;
            size_t tlen = i - start;
            if (is_code_keyword(line_utf8 + start, tlen)) {
                col = c_kw;
            } else if (is_code_prim_type(line_utf8 + start, tlen) || (isupper((unsigned char)c) && tlen > 1)) {
                col = c_type;
            } else {
                size_t k = i;
                while (k < len && line_utf8[k] == ' ') k++;
                if (k < len && line_utf8[k] == '(') col = c_fn;
                else col = c_ident;
            }
        } else if (isspace((unsigned char)c)) {
            while (i < len && isspace((unsigned char)line_utf8[i])) i++;
            col = c_ident;
        } else {
            i++;
            while (i < len && !isalnum((unsigned char)line_utf8[i]) && line_utf8[i] != '_' &&
                   !isspace((unsigned char)line_utf8[i]) && line_utf8[i] != '"' && line_utf8[i] != '\'' &&
                   line_utf8[i] != '`' && !(line_utf8[i] == '/' && i + 1 < len && (line_utf8[i + 1] == '/' || line_utf8[i + 1] == '*'))) {
                i++;
            }
            col = c_punct;
        }

        NSString *seg = [[NSString alloc] initWithBytes:(line_utf8 + start) length:(i - start) encoding:NSUTF8StringEncoding];
        if (seg && seg.length > 0) {
            NSDictionary *attrs = @{
                (id)kCTFontAttributeName: (__bridge id)monoFont,
                @"ArcaFace": @(3),
                @"ArcaRGBA": @(col)
            };
            [out appendAttributedString:[[NSAttributedString alloc] initWithString:seg attributes:attrs]];
        }
    }
    return out;
}

void arca_native_draw_code_line(int64_t handle, const char *text, double x, double y, double size, int64_t is_dark) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || !text || !text[0]) return;
    @autoreleasepool {
        int slot = size_to_half_slot(size);
        CTFontRef font = get_font(w, 3, size);
        NSAttributedString *as = build_syntax_code_line(w, text, size, is_dark ? 0 : 1);
        if (as.length == 0) return;
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)as);
        CGFloat ascent = CTFontGetAscent(font);
        emit_ctline(w, line, 3, slot, (float)x, (float)y + (float)ascent, is_dark ? 0xE2E8F0FFu : 0x1C1917FFu);
        CFRelease(line);
    }
}

double arca_native_draw_code_wrapped(int64_t handle, const char *text, double x, double y, double max_w, double size, double line_h, int64_t is_dark) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || !text || !text[0] || max_w <= 10.0) return 0.0;
    @autoreleasepool {
        int slot = size_to_half_slot(size);
        CTFontRef font = get_font(w, 3, size);
        NSString *ns = [NSString stringWithUTF8String:text];
        if (!ns) return 0.0;
        NSArray<NSString *> *paras = [ns componentsSeparatedByString:@"\n"];
        CGFloat ascent = CTFontGetAscent(font);
        float cur_y = (float)y;
        uint32_t defCol = is_dark ? 0xE2E8F0FFu : 0x1C1917FFu;
        for (NSString *para in paras) {
            if (cur_y > w->height + line_h * 2.0) break;
            if (para.length == 0) { cur_y += (float)line_h; continue; }
            NSAttributedString *as = build_syntax_code_line(w, [para UTF8String], size, is_dark ? 0 : 1);
            CTTypesetterRef ts = CTTypesetterCreateWithAttributedString((__bridge CFAttributedStringRef)as);
            CFIndex len = (CFIndex)as.length;
            CFIndex pos = 0;
            while (pos < len) {
                if (cur_y > w->height + line_h * 2.0) break;
                CFIndex cnt = CTTypesetterSuggestLineBreak(ts, pos, max_w);
                if (cnt <= 0) cnt = 1;
                if (cur_y > -line_h * 2.0) {
                    CTLineRef line = CTTypesetterCreateLine(ts, CFRangeMake(pos, cnt));
                    emit_ctline(w, line, 3, slot, (float)x, cur_y + (float)ascent, defCol);
                    CFRelease(line);
                }
                pos += cnt;
                cur_y += (float)line_h;
            }
            CFRelease(ts);
        }
        return (double)(cur_y - (float)y);
    }
}

double arca_native_draw_text_wrapped(int64_t handle, const char *text, double x, double y, double max_w, double size, int64_t face, double line_h, int64_t rgba) {
    return layout_text_wrapped_internal((ArcaMetalWin *)(intptr_t)handle, text, x, y, max_w, size, face, line_h, (uint32_t)rgba, 1);
}

double arca_native_measure_text_wrapped(int64_t handle, const char *text, double max_w, double size, int64_t face, double line_h) {
    return layout_text_wrapped_internal((ArcaMetalWin *)(intptr_t)handle, text, 0.0, 0.0, max_w, size, face, line_h, 0, 0);
}

double arca_native_measure_text_width_face(int64_t handle, const char *text, double font_size, int64_t face) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || !text || !text[0]) return 0.0;
    @autoreleasepool {
        CTFontRef font = get_font(w, (int)face, font_size);
        NSString *ns = [NSString stringWithUTF8String:text];
        if (!ns) return 0.0;
        NSDictionary *attrs = @{ (id)kCTFontAttributeName: (__bridge id)font };
        NSAttributedString *as = [[NSAttributedString alloc] initWithString:ns attributes:attrs];
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)as);
        double width = CTLineGetTypographicBounds(line, NULL, NULL, NULL);
        CFRelease(line);
        return width;
    }
}

double arca_native_measure_text_width(const char *text, double font_size) {
    @autoreleasepool {
        if (!text || !text[0]) return 0.0;
        CTFontRef custom = g_sans_family[0] ? create_custom_ctfont(g_sans_family, font_size, 400.0, 0) : NULL;
        NSString *ns = [NSString stringWithUTF8String:text];
        if (!ns) { if (custom) CFRelease(custom); return 0.0; }
        NSDictionary *attrs = custom
            ? @{ (id)kCTFontAttributeName: (__bridge id)custom }
            : @{ NSFontAttributeName: [NSFont systemFontOfSize:(CGFloat)font_size weight:NSFontWeightRegular] };
        NSAttributedString *as = [[NSAttributedString alloc] initWithString:ns attributes:attrs];
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)as);
        double width = CTLineGetTypographicBounds(line, NULL, NULL, NULL);
        CFRelease(line);
        if (custom) CFRelease(custom);
        return width;
    }
}

void arca_native_set_cursor(int64_t kind);

static void encode_frame_into_texture(ArcaMetalWin *w, id<MTLCommandBuffer> cmd, id<MTLTexture> tex) {
    if (w->quad_count > 0) {
        memcpy([w->quad_buf contents], w->quads, w->quad_count * sizeof(QuadInst));
    }
    if (w->glyph_count > 0) {
        memcpy([w->glyph_buf contents], w->glyphs, w->glyph_count * sizeof(GlyphInst));
    }
    if (w->icon_inst_count > 0) {
        memcpy([w->icon_buf contents], w->icon_insts, w->icon_inst_count * sizeof(GlyphInst));
    }
    if (w->tex_inst_count > 0) {
        memcpy([w->tex_buf contents], w->tex_insts, w->tex_inst_count * sizeof(GlyphInst));
    }
    MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
    rp.colorAttachments[0].texture = tex;
    rp.colorAttachments[0].loadAction = MTLLoadActionClear;
    rp.colorAttachments[0].storeAction = MTLStoreActionStore;
    uint32_t c = w->clear_rgba;
    rp.colorAttachments[0].clearColor = MTLClearColorMake(
        ((c >> 24) & 255) / 255.0, ((c >> 16) & 255) / 255.0,
        ((c >> 8) & 255) / 255.0, (c & 255) / 255.0
    );
    id<MTLRenderCommandEncoder> enc = [cmd renderCommandEncoderWithDescriptor:rp];
    float vp[2] = { w->width, w->height };
    NSUInteger dw = tex.width;
    NSUInteger dh = tex.height;
    MTLViewport mvp = { 0.0, 0.0, (double)dw, (double)dh, 0.0, 1.0 };
    [enc setViewport:mvp];
    MTLScissorRect full_sr = { 0, 0, dw, dh };
    [enc setScissorRect:full_sr];
    float sx_scale = (w->width > 0.5f) ? ((float)dw / w->width) : w->scale;
    float sy_scale = (w->height > 0.5f) ? ((float)dh / w->height) : w->scale;
    int clip_empty = 0;

    for (uint32_t i = 0; i < w->op_count; i++) {
        DrawOp *op = &w->ops[i];
        if (op->kind == OP_CLIP) {
            NSInteger sx = (NSInteger)floorf(op->cx * sx_scale);
            NSInteger sy = (NSInteger)floorf(op->cy * sy_scale);
            NSInteger sw = (NSInteger)ceilf(op->cw * sx_scale);
            NSInteger sh = (NSInteger)ceilf(op->ch * sy_scale);
            if (sx < 0) { sw += sx; sx = 0; }
            if (sy < 0) { sh += sy; sy = 0; }
            if (sx + sw > (NSInteger)dw) sw = (NSInteger)dw - sx;
            if (sy + sh > (NSInteger)dh) sh = (NSInteger)dh - sy;
            if (sw <= 0 || sh <= 0 || sx >= (NSInteger)dw || sy >= (NSInteger)dh) {
                clip_empty = 1;
            } else {
                clip_empty = 0;
                MTLScissorRect sr = { (NSUInteger)sx, (NSUInteger)sy, (NSUInteger)sw, (NSUInteger)sh };
                [enc setScissorRect:sr];
            }
        } else if (!clip_empty && op->kind == OP_QUAD) {
            [enc setRenderPipelineState:w->quad_pipe];
            [enc setVertexBuffer:w->quad_buf offset:(NSUInteger)op->start * sizeof(QuadInst) atIndex:0];
            [enc setVertexBytes:vp length:sizeof(vp) atIndex:1];
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:op->count];
        } else if (!clip_empty && op->kind == OP_GLYPH) {
            [enc setRenderPipelineState:w->glyph_pipe];
            [enc setVertexBuffer:w->glyph_buf offset:(NSUInteger)op->start * sizeof(GlyphInst) atIndex:0];
            [enc setVertexBytes:vp length:sizeof(vp) atIndex:1];
            [enc setFragmentTexture:w->glyph_atlas atIndex:0];
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:op->count];
        } else if (!clip_empty && op->kind == OP_ICON) {
            [enc setRenderPipelineState:w->glyph_pipe];
            [enc setVertexBuffer:w->icon_buf offset:(NSUInteger)op->start * sizeof(GlyphInst) atIndex:0];
            [enc setVertexBytes:vp length:sizeof(vp) atIndex:1];
            [enc setFragmentTexture:w->icon_atlas atIndex:0];
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:op->count];
        } else if (!clip_empty && op->kind == OP_TEX) {
            if (op->tex_slot > 0 && op->tex_slot < TEX_MAX && w->textures[op->tex_slot]) {
                [enc setRenderPipelineState:w->tex_pipe];
                [enc setVertexBuffer:w->tex_buf offset:(NSUInteger)op->start * sizeof(GlyphInst) atIndex:0];
                [enc setVertexBytes:vp length:sizeof(vp) atIndex:1];
                [enc setFragmentTexture:w->textures[op->tex_slot] atIndex:0];
                [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:op->count];
            }
        }
    }
    [enc endEncoding];
}

int64_t arca_native_render_png(int64_t handle, const char *path) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || !path || !path[0]) { arca_scratch_end(); return 0; }
    int64_t ok = 0;
    @autoreleasepool {
        NSUInteger pw = (NSUInteger)fmaxf(1.0f, roundf(w->width * w->scale));
        NSUInteger ph = (NSUInteger)fmaxf(1.0f, roundf(w->height * w->scale));
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:pw height:ph mipmapped:NO];
        td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
        td.storageMode = MTLStorageModeShared;
        id<MTLTexture> off = [w->device newTextureWithDescriptor:td];
        if (off) {
            id<MTLCommandBuffer> cmd = [w->queue commandBuffer];
            encode_frame_into_texture(w, cmd, off);
            [cmd commit];
            [cmd waitUntilCompleted];
            size_t bpr = pw * 4;
            uint8_t *bgra = (uint8_t *)malloc(bpr * ph);
            if (bgra) {
                [off getBytes:bgra bytesPerRow:bpr fromRegion:MTLRegionMake2D(0, 0, pw, ph) mipmapLevel:0];
                CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
                CGContextRef ctx = CGBitmapContextCreate(bgra, pw, ph, 8, bpr, cs,
                    (CGBitmapInfo)(kCGBitmapByteOrder32Little | kCGImageAlphaNoneSkipFirst));
                if (ctx) {
                    CGImageRef img = CGBitmapContextCreateImage(ctx);
                    if (img) {
                        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
                        CGImageDestinationRef dst = CGImageDestinationCreateWithURL((__bridge CFURLRef)url, (__bridge CFStringRef)@"public.png", 1, NULL);
                        if (dst) {
                            CGImageDestinationAddImage(dst, img, NULL);
                            ok = CGImageDestinationFinalize(dst) ? 1 : 0;
                            CFRelease(dst);
                        }
                        CGImageRelease(img);
                    }
                    CGContextRelease(ctx);
                }
                CGColorSpaceRelease(cs);
                free(bgra);
            }
        }
    }
    arca_scratch_end();
    return ok;
}

void arca_native_end_frame(int64_t handle) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w) return;
    if (w->frame_cursor != w->last_cursor) {
        w->last_cursor = w->frame_cursor;
        arca_native_set_cursor(w->frame_cursor);
    }
    @autoreleasepool {
        id<CAMetalDrawable> drawable = [w->layer nextDrawable];
        if (!drawable) { arca_scratch_end(); return; }
        id<MTLCommandBuffer> cmd = [w->queue commandBuffer];
        encode_frame_into_texture(w, cmd, drawable.texture);
        [cmd presentDrawable:drawable];
        [cmd commit];
    }
    arca_scratch_end();
}

void arca_native_request_anim_frame(int64_t handle) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (w) w->anim_active = 1;
}

void arca_native_want_caret_blink(int64_t handle) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (w) w->caret_active = 1;
}

const char *arca_native_hit_link(int64_t handle, double mx, double my) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w) return "";
    for (int i = w->link_hit_count - 1; i >= 0; i--) {
        LinkHit *lh = &w->link_hits[i];
        if (mx >= lh->x && mx <= lh->x + lh->w && my >= lh->y && my <= lh->y + lh->h) {
            return lh->url;
        }
    }
    return "";
}

// Event kinds: 0=wake/anim_tick, 1=close, 2=mouse_down, 3=mouse_up, 4=mouse_move, 5=scroll, 6=key_down, 7=resize, 8=mouse_drag, 9=right_mouse_down
int64_t arca_native_poll_event(int64_t handle) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || w->closed) return 1;
    @autoreleasepool {
        w->ev_dx = 0; w->ev_dy = 0; w->ev_key = 0; w->ev_mods = 0; w->ev_clicks = 1; w->ev_text[0] = '\0';
        if (w->needs_resize) {
            w->needs_resize = 0;
            return 7;
        }
        float prev_w = w->width, prev_h = w->height;
        NSDate *deadline = w->anim_active
            ? [NSDate dateWithTimeIntervalSinceNow:0.012]
            : (w->caret_active ? [NSDate dateWithTimeIntervalSinceNow:0.50] : [NSDate distantFuture]);
        while (1) {
            NSEvent *ev = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:deadline inMode:NSDefaultRunLoopMode dequeue:YES];
            if (!ev) return 0;

            NSEventType t = ev.type;
            if (t == NSEventTypeApplicationDefined) {
                if (w->needs_resize) { w->needs_resize = 0; return 7; }
                return 0; // Async HTTP stream wakeup
            }

            NSPoint pt = [ev locationInWindow];
            float ch = (float)w->window.contentView.bounds.size.height;
            if (t == NSEventTypeMouseMoved || t == NSEventTypeLeftMouseDown || t == NSEventTypeLeftMouseUp ||
                t == NSEventTypeLeftMouseDragged || t == NSEventTypeRightMouseDown || t == NSEventTypeScrollWheel) {
                w->ev_x = pt.x;
                w->ev_y = ch - pt.y;
            }
            if (t == NSEventTypeKeyDown) {
                NSEventModifierFlags f = ev.modifierFlags;
                int64_t mods = 0;
                if (f & NSEventModifierFlagCommand) mods |= 1;
                if (f & NSEventModifierFlagShift)   mods |= 2;
                if (f & NSEventModifierFlagOption)  mods |= 4;
                if (f & NSEventModifierFlagControl) mods |= 8;
                w->ev_mods = mods;
                w->ev_key = (int64_t)ev.keyCode;
                if ((mods & 1) && ev.keyCode == 12) { w->closed = 1; return 1; } // Cmd+Q
                NSString *chars = ev.characters;
                if (chars && chars.length > 0 && !(mods & 1) && !(mods & 8)) {
                    unichar c0 = [chars characterAtIndex:0];
                    if (c0 >= 0x20 && c0 != 0x7F && (c0 < 0xF700 || c0 > 0xF8FF)) {
                        const char *u = [chars UTF8String];
                        if (u) { strncpy(w->ev_text, u, sizeof(w->ev_text) - 1); w->ev_text[sizeof(w->ev_text) - 1] = '\0'; }
                    }
                }
                return 6;
            }
            [NSApp sendEvent:ev];
            if (![w->window isVisible]) { w->closed = 1; return 1; }
            NSRect b = w->window.contentView.bounds;
            if (w->needs_resize || fabsf((float)b.size.width - prev_w) > 0.5f || fabsf((float)b.size.height - prev_h) > 0.5f) {
                w->width = (float)b.size.width;
                w->height = (float)b.size.height;
                w->needs_resize = 0;
                return 7;
            }
            if (t == NSEventTypeLeftMouseDown) { w->ev_clicks = (int64_t)ev.clickCount; return 2; }
            if (t == NSEventTypeLeftMouseUp)   return 3;
            if (t == NSEventTypeLeftMouseDragged) {
                NSEvent *latest = ev;
                NSEvent *nxt = nil;
                while ((nxt = [NSApp nextEventMatchingMask:NSEventMaskLeftMouseDragged untilDate:[NSDate distantPast] inMode:NSDefaultRunLoopMode dequeue:YES]) != nil) {
                    latest = nxt;
                }
                NSPoint lpt = [latest locationInWindow];
                w->ev_x = lpt.x;
                w->ev_y = ch - lpt.y;
                return 8;
            }
            if (t == NSEventTypeRightMouseDown) { w->ev_clicks = (int64_t)ev.clickCount; return 9; }
            if (t == NSEventTypeMouseMoved) {
                if (![w->window isKeyWindow]) continue;
                // Drain any stacked mouse-moved events so pointer tracking has 0 queue lag
                NSEvent *latest = ev;
                NSEvent *nxt = nil;
                while ((nxt = [NSApp nextEventMatchingMask:NSEventMaskMouseMoved untilDate:[NSDate distantPast] inMode:NSDefaultRunLoopMode dequeue:YES]) != nil) {
                    latest = nxt;
                }
                NSPoint lpt = [latest locationInWindow];
                if (lpt.x < 0 || lpt.y < 0 || lpt.x > w->width || lpt.y > ch) continue;
                w->ev_x = lpt.x;
                w->ev_y = ch - lpt.y;
                double now_ts = latest.timestamp;
                if (now_ts - w->last_move_ts >= 0.008) {
                    w->last_move_ts = now_ts;
                    return 4;
                }
                continue;
            }
            if (t == NSEventTypeScrollWheel) {
                NSEventModifierFlags f = ev.modifierFlags;
                int64_t mods = 0;
                if (f & NSEventModifierFlagCommand) mods |= 1;
                if (f & NSEventModifierFlagShift)   mods |= 2;
                if (f & NSEventModifierFlagOption)  mods |= 4;
                if (f & NSEventModifierFlagControl) mods |= 8;
                w->ev_mods = mods;
                double sc = ev.hasPreciseScrollingDeltas ? 1.0 : 18.0;
                double sum_dx = ev.scrollingDeltaX * sc;
                double sum_dy = ev.scrollingDeltaY * sc;
                // Coalesce queued trackpad scroll events to eliminate scroll queue lag
                NSEvent *nxt = nil;
                while ((nxt = [NSApp nextEventMatchingMask:NSEventMaskScrollWheel untilDate:[NSDate distantPast] inMode:NSDefaultRunLoopMode dequeue:YES]) != nil) {
                    double nsc = nxt.hasPreciseScrollingDeltas ? 1.0 : 18.0;
                    sum_dx += nxt.scrollingDeltaX * nsc;
                    sum_dy += nxt.scrollingDeltaY * nsc;
                }
                w->ev_dx = sum_dx;
                w->ev_dy = sum_dy;
                return 5;
            }
            // Ignore non-actionable AppKit internal events (keeps idle CPU at 0.0%)
        }
    }
}

double arca_native_ev_x(int64_t h) { ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)h; return w ? w->ev_x : 0.0; }
double arca_native_ev_y(int64_t h) { ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)h; return w ? w->ev_y : 0.0; }
double arca_native_ev_dx(int64_t h) { ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)h; return w ? w->ev_dx : 0.0; }
double arca_native_ev_dy(int64_t h) { ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)h; return w ? w->ev_dy : 0.0; }
int64_t arca_native_ev_key(int64_t h) { ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)h; return w ? w->ev_key : 0; }
int64_t arca_native_ev_mods(int64_t h) { ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)h; return w ? w->ev_mods : 0; }
int64_t arca_native_ev_clicks(int64_t h) { ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)h; return w ? w->ev_clicks : 1; }
const char *arca_native_ev_text(int64_t h) { ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)h; return w ? w->ev_text : ""; }

// ─── Dynamic RGBA8 GPU Textures, Image Loading, PNG Export, Cursor & NSWindow Bridge ───

void *arca_native_get_nswindow(int64_t handle) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    return w ? (__bridge void *)w->window : NULL;
}

int64_t arca_native_tex_create(int64_t handle, int64_t tw, int64_t th) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || tw <= 0 || th <= 0 || tw > 4096 || th > 4096) return 0;
    @autoreleasepool {
        int slot = 0;
        for (int i = 1; i < TEX_MAX; i++) {
            if (!w->textures[i]) { slot = i; break; }
        }
        if (slot == 0) return 0;
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm
                                                                                      width:(NSUInteger)tw
                                                                                     height:(NSUInteger)th
                                                                                  mipmapped:NO];
        td.usage = MTLTextureUsageShaderRead;
        id<MTLTexture> tex = [w->device newTextureWithDescriptor:td];
        if (!tex) return 0;
        w->textures[slot] = tex;
        w->tex_w[slot] = (int32_t)tw;
        w->tex_h[slot] = (int32_t)th;
        return (int64_t)slot;
    }
}

int64_t arca_native_tex_upload_bytes(int64_t handle, int64_t tex_id, int64_t raw_ptr, int64_t tw, int64_t th) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || tex_id <= 0 || tex_id >= TEX_MAX || !w->textures[tex_id] || !raw_ptr) return 0;
    if (tw <= 0 || th <= 0 || tw != w->tex_w[tex_id] || th != w->tex_h[tex_id]) return 0;
    @autoreleasepool {
        MTLRegion reg = MTLRegionMake2D(0, 0, (NSUInteger)tw, (NSUInteger)th);
        [w->textures[tex_id] replaceRegion:reg mipmapLevel:0 withBytes:(const void *)(intptr_t)raw_ptr bytesPerRow:(NSUInteger)(tw * 4)];
        return 1;
    }
}

int64_t arca_native_tex_load_file_max(int64_t handle, const char *path, int64_t max_dim) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || !path || !path[0]) return 0;
    size_t lim = (max_dim > 32 && max_dim <= 2048) ? (size_t)max_dim : 2048;
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
        CGImageSourceRef src = CGImageSourceCreateWithURL((__bridge CFURLRef)url, NULL);
        if (!src) return 0;
        CGImageRef img = CGImageSourceCreateImageAtIndex(src, 0, NULL);
        CFRelease(src);
        if (!img) return 0;

        size_t iw = CGImageGetWidth(img);
        size_t ih = CGImageGetHeight(img);
        if (iw == 0 || ih == 0) { CGImageRelease(img); return 0; }
        size_t tw = iw, th = ih;
        if (tw > lim || th > lim) {
            double sc = (double)lim / (double)(tw > th ? tw : th);
            tw = (size_t)(tw * sc); if (tw < 1) tw = 1;
            th = (size_t)(th * sc); if (th < 1) th = 1;
        }
        uint8_t *rgba = (uint8_t *)calloc(tw * th * 4, 1);
        if (!rgba) { CGImageRelease(img); return 0; }

        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        CGContextRef ctx = CGBitmapContextCreate(rgba, tw, th, 8, tw * 4, cs,
                                                 kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big);
        CGContextDrawImage(ctx, CGRectMake(0, 0, (CGFloat)tw, (CGFloat)th), img);
        CGContextRelease(ctx);
        CGColorSpaceRelease(cs);
        CGImageRelease(img);

        int64_t tid = arca_native_tex_create(handle, (int64_t)tw, (int64_t)th);
        if (tid > 0) {
            arca_native_tex_upload_bytes(handle, tid, (int64_t)(intptr_t)rgba, (int64_t)tw, (int64_t)th);
        }
        free(rgba);
        return tid;
    }
}

int64_t arca_native_tex_load_file(int64_t handle, const char *path) {
    return arca_native_tex_load_file_max(handle, path, 2048);
}

int64_t arca_native_tex_width(int64_t handle, int64_t tex_id) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || tex_id <= 0 || tex_id >= TEX_MAX) return 0;
    return (int64_t)w->tex_w[tex_id];
}

int64_t arca_native_tex_height(int64_t handle, int64_t tex_id) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || tex_id <= 0 || tex_id >= TEX_MAX) return 0;
    return (int64_t)w->tex_h[tex_id];
}

void arca_native_draw_tex(int64_t handle, int64_t tex_id, double x, double y, double ww, double hh, int64_t tint_rgba) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || tex_id <= 0 || tex_id >= TEX_MAX || !w->textures[tex_id]) return;
    if (w->tex_inst_count >= MAX_TEX_INSTS || w->op_count >= MAX_DRAW_OPS || ww <= 0.0 || hh <= 0.0) return;
    uint32_t idx = w->tex_inst_count++;
    GlyphInst *g = &w->tex_insts[idx];
    g->rect[0] = (float)x; g->rect[1] = (float)y; g->rect[2] = (float)ww; g->rect[3] = (float)hh;
    g->uv[0] = 0.0f; g->uv[1] = 0.0f; g->uv[2] = 1.0f; g->uv[3] = 1.0f;
    g->rgba = (uint32_t)tint_rgba; g->_p0 = g->_p1 = g->_p2 = 0;
    DrawOp *op = &w->ops[w->op_count++];
    op->kind = OP_TEX; op->start = idx; op->count = 1; op->tex_slot = (uint32_t)tex_id;
}

void arca_native_tex_destroy(int64_t handle, int64_t tex_id) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w || tex_id <= 0 || tex_id >= TEX_MAX) return;
    w->textures[tex_id] = nil;
    w->tex_w[tex_id] = 0;
    w->tex_h[tex_id] = 0;
}

int64_t arca_native_save_png_bytes(const char *path, int64_t raw_ptr, int64_t tw, int64_t th) {
    if (!path || !path[0] || !raw_ptr || tw <= 0 || th <= 0) return 0;
    @autoreleasepool {
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        CGDataProviderRef prov = CGDataProviderCreateWithData(NULL, (const void *)(intptr_t)raw_ptr, (size_t)tw * (size_t)th * 4, NULL);
        CGImageRef img = CGImageCreate((size_t)tw, (size_t)th, 8, 32, (size_t)tw * 4, cs,
                                       kCGImageAlphaLast | kCGBitmapByteOrder32Big, prov, NULL, false, kCGRenderingIntentDefault);
        CGDataProviderRelease(prov);
        CGColorSpaceRelease(cs);
        if (!img) return 0;
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
        CGImageDestinationRef dst = CGImageDestinationCreateWithURL((__bridge CFURLRef)url, CFSTR("public.png"), 1, NULL);
        if (!dst) { CGImageRelease(img); return 0; }
        CGImageDestinationAddImage(dst, img, NULL);
        BOOL ok = CGImageDestinationFinalize(dst);
        CFRelease(dst);
        CGImageRelease(img);
        return ok ? 1 : 0;
    }
}

void arca_native_want_cursor(int64_t handle, int64_t kind) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (w) w->frame_cursor = kind;
}

void arca_native_set_cursor(int64_t kind) {
    @autoreleasepool {
        NSCursor *c = [NSCursor arrowCursor];
        if (kind == 1) c = [NSCursor pointingHandCursor];
        else if (kind == 2) c = [NSCursor IBeamCursor];
        else if (kind == 3) c = [NSCursor crosshairCursor];
        else if (kind == 4) c = [NSCursor resizeLeftRightCursor];
        else if (kind == 5) c = [NSCursor resizeUpDownCursor];
        else if (kind == 6) c = [NSCursor openHandCursor];
        else if (kind == 7) c = [NSCursor operationNotAllowedCursor];
        [c set];
    }
}

void arca_native_window_close(int64_t handle) {
    ArcaMetalWin *w = (ArcaMetalWin *)(intptr_t)handle;
    if (!w) return;
    @autoreleasepool {
        for (int i = 1; i < TEX_MAX; i++) w->textures[i] = nil;
        for (int f = 0; f < FONT_FACES; f++) for (int s = 0; s < FONT_SIZE_SLOTS; s++) if (w->font_cache[f][s]) CFRelease(w->font_cache[f][s]);
        w->window.delegate = nil;
        w->delegate = nil;
        [w->window close];
        free(w);
    }
}
