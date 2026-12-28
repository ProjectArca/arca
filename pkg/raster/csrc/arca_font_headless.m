/* Headless CoreText font engine & ImageIO PNG/JPEG/WebP codec for Arca pkg/raster.
 * Zero NSWindow / zero AppKit — runs in pure headless CLI & multi-process workers!
 */
#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreText/CoreText.h>
#import <ImageIO/ImageIO.h>
#include "arca_raster.h"
#include <math.h>
#include <stdint.h>
#include <string.h>

#define MAX_CUSTOM_FONTS 64
#define TEXT_CACHE_SLOTS 256
#define CTFONT_CACHE_SLOTS 64
#define MEASURE_CACHE_SLOTS 512

typedef struct {
    char family[128];
    int weight;
    CGFontRef cg_font;
    char postscript[128];
} CustomFontEntry;

typedef struct {
    uint64_t key;
    CTFontRef font;
} CtFontCacheEntry;

typedef struct {
    uint64_t key;
    double width;
    int valid;
} MeasureCacheEntry;

typedef struct {
    uint64_t key_hash;
    int w, h;
    double ascent;
    double advance;
    uint8_t *alpha_mask;
    uint64_t lru_tick;
} TextCacheEntry;

static CustomFontEntry g_custom_fonts[MAX_CUSTOM_FONTS];
static int g_custom_font_count = 0;

static CtFontCacheEntry g_ctfont_cache[CTFONT_CACHE_SLOTS];
static MeasureCacheEntry g_measure_cache[MEASURE_CACHE_SLOTS];
static TextCacheEntry g_text_cache[TEXT_CACHE_SLOTS];
static uint64_t g_lru_clock = 1;

const char *arca_raster_backend_info(void) {
    return "ARM64 NEON + CoreText + ImageIO";
}

static uint64_t fnv1a_str(uint64_t h, const char *s) {
    if (!s) return h;
    while (*s) {
        h ^= (uint8_t)(*s++);
        h *= 1099511628211ULL;
    }
    return h;
}

static void clean_family(const char *in, char *out, size_t cap) {
    if (!in) { out[0] = '\0'; return; }
    while (*in == ' ' || *in == '\'' || *in == '"') in++;
    size_t k = 0;
    while (*in && *in != ',' && *in != '\'' && *in != '"' && k + 1 < cap) {
        out[k++] = (char)tolower((unsigned char)*in++);
    }
    while (k > 0 && out[k - 1] == ' ') k--;
    out[k] = '\0';
}

int64_t arca_font_register(const char *path, const char *family_alias, int64_t weight) {
    @autoreleasepool {
        if (!path || !path[0]) return 0;
        NSString *nsPath = [NSString stringWithUTF8String:path];
        NSURL *url = [NSURL fileURLWithPath:nsPath];
        if (!url) return 0;

        /* Register with CoreText process scope (handles TTF/OTF/TTC) */
        CFErrorRef err = NULL;
        CTFontManagerRegisterFontsForURL((__bridge CFURLRef)url, kCTFontManagerScopeProcess, &err);
        if (err) CFRelease(err);

        CGDataProviderRef prov = CGDataProviderCreateWithURL((__bridge CFURLRef)url);
        if (!prov) return 0;
        CGFontRef cgf = CGFontCreateWithDataProvider(prov);
        CGDataProviderRelease(prov);
        if (!cgf) return 0;

        if (g_custom_font_count < MAX_CUSTOM_FONTS) {
            CustomFontEntry *e = &g_custom_fonts[g_custom_font_count++];
            clean_family(family_alias && family_alias[0] ? family_alias : "", e->family, sizeof(e->family));
            e->weight = (int)(weight > 0 ? weight : 400);
            e->cg_font = cgf;
            CFStringRef ps = CGFontCopyPostScriptName(cgf);
            if (ps) {
                CFStringGetCString(ps, e->postscript, (CFIndex)sizeof(e->postscript), kCFStringEncodingUTF8);
                CFRelease(ps);
            } else {
                e->postscript[0] = '\0';
            }
            return 1;
        }
        CGFontRelease(cgf);
        return 0;
    }
}

static CTFontRef resolve_ct_font(const char *family, double size, int64_t weight) {
    char fam[128];
    clean_family(family ? family : "sans-serif", fam, sizeof(fam));
    double sz = size > 1.0 ? size : 16.0;
    int w = (int)(weight > 0 ? weight : 400);

    uint64_t fk = fnv1a_str(14695981039346656037ULL, fam);
    fk ^= (uint64_t)((int)round(sz * 4.0)) * 2654435761ULL;
    fk ^= (uint64_t)w * 11400714819323198485ULL;
    fk ^= (uint64_t)g_custom_font_count * 40503ULL;
    int slot = (int)(fk & (CTFONT_CACHE_SLOTS - 1));
    if (g_ctfont_cache[slot].font && g_ctfont_cache[slot].key == fk) {
        CFRetain(g_ctfont_cache[slot].font);
        return g_ctfont_cache[slot].font;
    }

    CTFontRef ct = NULL;
    /* 1. Check @font-face registered fonts by closest weight */
    int best_idx = -1, best_diff = 99999;
    for (int i = 0; i < g_custom_font_count; i++) {
        if (strcmp(g_custom_fonts[i].family, fam) == 0) {
            int diff = abs(g_custom_fonts[i].weight - w);
            if (diff < best_diff) { best_diff = diff; best_idx = i; }
        }
    }
    if (best_idx >= 0) {
        ct = CTFontCreateWithGraphicsFont(g_custom_fonts[best_idx].cg_font, (CGFloat)sz, NULL, NULL);
    } else {
        /* 2. System font fallback matching CSS generic families */
        NSString *fontName = @"HelveticaNeue";
        if (strstr(fam, "mono") || strstr(fam, "code") || strstr(fam, "courier") || strstr(fam, "menlo")) {
            fontName = w >= 600 ? @"Menlo-Bold" : @"Menlo-Regular";
        } else if (strstr(fam, "serif") && !strstr(fam, "sans")) {
            fontName = w >= 600 ? @"Georgia-Bold" : @"Georgia";
        } else if (strstr(fam, "unbounded") || strstr(fam, "display") || strstr(fam, "impact")) {
            fontName = w >= 700 ? @"AvenirNext-Heavy" : @"AvenirNext-Bold";
        } else {
            if (w >= 800) fontName = @"HelveticaNeue-CondensedBlack";
            else if (w >= 700) fontName = @"HelveticaNeue-Bold";
            else if (w >= 600) fontName = @"HelveticaNeue-Medium";
            else if (w <= 300) fontName = @"HelveticaNeue-Light";
            else fontName = @"HelveticaNeue";
        }
        ct = CTFontCreateWithName((__bridge CFStringRef)fontName, (CGFloat)sz, NULL);
        if (!ct) ct = CTFontCreateUIFontForLanguage(kCTFontUIFontSystem, (CGFloat)sz, NULL);
    }
    if (ct) {
        if (g_ctfont_cache[slot].font) CFRelease(g_ctfont_cache[slot].font);
        g_ctfont_cache[slot].key = fk;
        g_ctfont_cache[slot].font = (CTFontRef)CFRetain(ct);
    }
    return ct;
}

static CFAttributedStringRef make_attr_str(const char *text, CTFontRef font, double letter_spacing) {
    NSString *nsText = [NSString stringWithUTF8String:(text ? text : "")];
    if (!nsText) nsText = @"";
    NSMutableDictionary *attrs = [NSMutableDictionary dictionary];
    attrs[(id)kCTFontAttributeName] = (__bridge id)font;
    attrs[(id)kCTForegroundColorFromContextAttributeName] = @YES;
    if (fabs(letter_spacing) > 0.01) {
        attrs[(id)kCTKernAttributeName] = @(letter_spacing);
    }
    NSAttributedString *as = [[NSAttributedString alloc] initWithString:nsText attributes:attrs];
    return (__bridge_retained CFAttributedStringRef)as;
}

double arca_font_measure(const char *text, const char *family, double size, int64_t weight, double letter_spacing) {
    if (!text || !text[0]) return 0.0;
    uint64_t mk = 14695981039346656037ULL;
    mk = fnv1a_str(mk, text);
    mk = fnv1a_str(mk, family ? family : "");
    mk ^= (uint64_t)((int)round(size * 4.0)) * 2654435761ULL;
    mk ^= (uint64_t)weight * 11400714819323198485ULL;
    mk ^= (uint64_t)((int)round(letter_spacing * 10.0)) * 40503ULL;
    int mslot = (int)(mk & (MEASURE_CACHE_SLOTS - 1));
    if (g_measure_cache[mslot].valid && g_measure_cache[mslot].key == mk) {
        return g_measure_cache[mslot].width;
    }
    @autoreleasepool {
        CTFontRef font = resolve_ct_font(family, size, weight);
        CFAttributedStringRef as = make_attr_str(text, font, letter_spacing);
        CTLineRef line = CTLineCreateWithAttributedString(as);
        double adv = CTLineGetTypographicBounds(line, NULL, NULL, NULL);
        CFRelease(line);
        CFRelease(as);
        CFRelease(font);
        g_measure_cache[mslot].key = mk;
        g_measure_cache[mslot].width = adv;
        g_measure_cache[mslot].valid = 1;
        return adv;
    }
}

void arca_font_draw(int64_t buf_h, const char *text, double x, double y,
                    const char *family, double size, int64_t weight,
                    int64_t rgba, double letter_spacing, double max_w, int64_t align) {
    ArcaPixelBuf *b = arca_raster_get_buf(buf_h);
    if (!b || !text || !text[0]) return;
    uint8_t sr = (uint8_t)((rgba >> 24) & 0xFF);
    uint8_t sg = (uint8_t)((rgba >> 16) & 0xFF);
    uint8_t sb = (uint8_t)((rgba >> 8) & 0xFF);
    uint8_t sa0 = (uint8_t)(rgba & 0xFF);
    uint8_t sa = (uint8_t)((double)sa0 * b->state.alpha + 0.5);
    if (sa == 0) return;

    double sx = fabs(b->state.a);
    double eff_size = size * (sx > 0.05 ? sx : 1.0);
    double eff_ls = letter_spacing * (sx > 0.05 ? sx : 1.0);

    /* Lookup LRU glyph-run cache */
    uint64_t kh = 14695981039346656037ULL;
    kh = fnv1a_str(kh, text);
    kh = fnv1a_str(kh, family ? family : "");
    kh ^= (uint64_t)((int)round(eff_size * 4.0)) * 2654435761ULL;
    kh ^= (uint64_t)weight * 11400714819323198485ULL;
    kh ^= (uint64_t)((int)round(eff_ls * 10.0)) * 40503ULL;

    TextCacheEntry *hit = NULL;
    TextCacheEntry *victim = &g_text_cache[0];
    for (int i = 0; i < TEXT_CACHE_SLOTS; i++) {
        if (g_text_cache[i].alpha_mask && g_text_cache[i].key_hash == kh) {
            hit = &g_text_cache[i];
            hit->lru_tick = ++g_lru_clock;
            break;
        }
        if (!g_text_cache[i].alpha_mask || g_text_cache[i].lru_tick < victim->lru_tick) {
            victim = &g_text_cache[i];
        }
    }

    if (!hit) {
        @autoreleasepool {
            CTFontRef font = resolve_ct_font(family, eff_size, weight);
            CFAttributedStringRef as = make_attr_str(text, font, eff_ls);
            CTLineRef line = CTLineCreateWithAttributedString(as);
            CGFloat asc = 0, desc = 0, lead = 0;
            double adv = CTLineGetTypographicBounds(line, &asc, &desc, &lead);
            int bw = (int)ceil(adv) + 8;
            int bh = (int)ceil(asc + desc + lead) + 8;
            if (bw < 2) bw = 2;
            if (bh < 2) bh = 2;
            if (bw > 4096) bw = 4096;
            if (bh > 1024) bh = 1024;

            uint8_t *mask = (uint8_t *)calloc((size_t)bw * (size_t)bh, 1);
            if (mask) {
                CGColorSpaceRef cs = CGColorSpaceCreateDeviceGray();
                CGContextRef cg = CGBitmapContextCreate(mask, (size_t)bw, (size_t)bh, 8, (size_t)bw, cs, (CGBitmapInfo)kCGImageAlphaNone);
                CGColorSpaceRelease(cs);
                if (cg) {
                    CGContextSetAllowsAntialiasing(cg, true);
                    CGContextSetShouldAntialias(cg, true);
                    CGContextSetShouldSmoothFonts(cg, false);
                    CGContextSetGrayFillColor(cg, 1.0, 1.0);
                    CGContextSetTextPosition(cg, 2.0, desc + 3.0);
                    CTLineDraw(line, cg);
                    CGContextRelease(cg);
                }
                free(victim->alpha_mask);
                victim->key_hash = kh;
                victim->w = bw;
                victim->h = bh;
                victim->ascent = asc;
                victim->advance = adv;
                victim->alpha_mask = mask;
                victim->lru_tick = ++g_lru_clock;
                hit = victim;
            }
            CFRelease(line);
            CFRelease(as);
            CFRelease(font);
        }
    }
    if (!hit || !hit->alpha_mask) return;

    double tx = b->state.a * x + b->state.c * y + b->state.tx;
    double ty = b->state.b * x + b->state.d * y + b->state.ty;
    if (align == 1 && max_w > 0) tx += (max_w * sx - hit->advance) * 0.5;
    else if (align == 2 && max_w > 0) tx += (max_w * sx - hit->advance);

    int dst_x0 = (int)round(tx) - 2;
    int dst_y0 = (int)round(ty) - 2;

    int cx0 = b->state.clip_x0, cy0 = b->state.clip_y0;
    int cx1 = b->state.clip_x1, cy1 = b->state.clip_y1;

    for (int gy = 0; gy < hit->h; gy++) {
        int py = dst_y0 + gy;
        if (py < cy0 || py >= cy1) continue;
        uint8_t *drow = b->pixels + (size_t)py * (size_t)b->width * 4;
        const uint8_t *mrow = hit->alpha_mask + (size_t)gy * (size_t)hit->w;
        for (int gx = 0; gx < hit->w; gx++) {
            uint8_t m = mrow[gx];
            if (m == 0) continue;
            int px = dst_x0 + gx;
            if (px < cx0 || px >= cx1) continue;
            uint32_t ea = ((uint32_t)sa * (uint32_t)m + 127) / 255;
            if (ea == 0) continue;
            uint8_t *dp = drow + (size_t)px * 4;
            uint32_t inv = 255 - ea;
            dp[0] = (uint8_t)((sr * ea + dp[0] * inv + 127) / 255);
            dp[1] = (uint8_t)((sg * ea + dp[1] * inv + 127) / 255);
            dp[2] = (uint8_t)((sb * ea + dp[2] * inv + 127) / 255);
            uint32_t oa = ea + (dp[3] * inv + 127) / 255;
            dp[3] = (uint8_t)(oa > 255 ? 255 : oa);
        }
    }
}

/* Headless ImageIO decode (PNG/JPEG/WebP/GIF) -> ArcaPixelBuf handle */
int64_t arca_raster_load_image(const char *path) {
    @autoreleasepool {
        if (!path || !path[0]) return 0;
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
        CGImageSourceRef src = CGImageSourceCreateWithURL((__bridge CFURLRef)url, NULL);
        if (!src) return 0;
        CGImageRef img = CGImageSourceCreateImageAtIndex(src, 0, NULL);
        CFRelease(src);
        if (!img) return 0;

        int w = (int)CGImageGetWidth(img);
        int h = (int)CGImageGetHeight(img);
        int64_t bh = arca_raster_alloc_buf(w, h);
        ArcaPixelBuf *b = arca_raster_get_buf(bh);
        if (!b) { CGImageRelease(img); return 0; }

        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        CGContextRef cg = CGBitmapContextCreate(
            b->pixels, (size_t)w, (size_t)h, 8, (size_t)w * 4, cs,
            kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big
        );
        CGColorSpaceRelease(cs);
        if (cg) {
            CGContextDrawImage(cg, CGRectMake(0, 0, w, h), img);
            CGContextRelease(cg);
            /* Unpremultiply for straight RGBA8 blending */
            size_t n = (size_t)w * (size_t)h;
            uint8_t *p = b->pixels;
            for (size_t i = 0; i < n; i++, p += 4) {
                uint8_t a = p[3];
                if (a > 0 && a < 255) {
                    p[0] = (uint8_t)((p[0] * 255) / a);
                    p[1] = (uint8_t)((p[1] * 255) / a);
                    p[2] = (uint8_t)((p[2] * 255) / a);
                }
            }
        }
        CGImageRelease(img);
        return bh;
    }
}

/* Headless ImageIO PNG writer */
int64_t arca_raster_save_png(int64_t buf_h, const char *path) {
    @autoreleasepool {
        ArcaPixelBuf *b = arca_raster_get_buf(buf_h);
        if (!b || !b->pixels || !path || !path[0]) return 0;
        size_t sz = (size_t)b->width * (size_t)b->height * 4;
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        CGDataProviderRef prov = CGDataProviderCreateWithData(NULL, b->pixels, sz, NULL);
        CGImageRef img = CGImageCreate(
            (size_t)b->width, (size_t)b->height, 8, 32, (size_t)b->width * 4,
            cs, kCGImageAlphaLast | kCGBitmapByteOrder32Big, prov, NULL, false, kCGRenderingIntentDefault
        );
        CGDataProviderRelease(prov);
        CGColorSpaceRelease(cs);
        if (!img) return 0;

        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
        CGImageDestinationRef dst = CGImageDestinationCreateWithURL((__bridge CFURLRef)url, CFSTR("public.png"), 1, NULL);
        if (!dst) { CGImageRelease(img); return 0; }
        CGImageDestinationAddImage(dst, img, NULL);
        bool ok = CGImageDestinationFinalize(dst);
        CFRelease(dst);
        CGImageRelease(img);
        return ok ? 1 : 0;
    }
}
