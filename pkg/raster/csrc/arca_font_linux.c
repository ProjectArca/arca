/* Portable headless TrueType font engine & PNG/JPEG/WebP-fallback image codec for Linux/POSIX.
 * Uses single-header stb_truetype + stb_image + stb_image_write (zero external apt/pkg-config deps).
 */
#include "arca_raster.h"
#include <ctype.h>
#include <dirent.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>

#define STB_TRUETYPE_IMPLEMENTATION
#define STBTT_STATIC
#include "stb_truetype.h"

#define STB_IMAGE_IMPLEMENTATION
#define STBI_NO_FAILURE_STRINGS
#include "stb_image.h"

#define STB_IMAGE_WRITE_IMPLEMENTATION
#include "stb_image_write.h"

#define MAX_LOADED_FONTS 64
#define MEASURE_CACHE_SLOTS 512
#define TEXT_CACHE_SLOTS 256

typedef struct {
    char family[128];
    int weight;
    uint8_t *ttf_data;
    stbtt_fontinfo info;
    int valid;
} LoadedFont;

typedef struct {
    uint64_t key;
    double width;
    int valid;
} MeasureCacheEntry;

typedef struct {
    uint64_t key_hash;
    int w, h;
    double advance;
    uint8_t *alpha_mask;
    uint64_t lru_tick;
} TextCacheEntry;

static LoadedFont g_fonts[MAX_LOADED_FONTS];
static int g_font_count = 0;
static int g_sys_fonts_scanned = 0;

static MeasureCacheEntry g_measure_cache[MEASURE_CACHE_SLOTS];
static TextCacheEntry g_text_cache[TEXT_CACHE_SLOTS];
static uint64_t g_lru_clock = 1;

const char *arca_raster_backend_info(void) {
#if defined(__ARM_NEON) || defined(__aarch64__)
    return "ARM64 NEON + stb_truetype + stb_image (portable)";
#else
    return "Portable C + stb_truetype + stb_image";
#endif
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

/* Decode one UTF-8 codepoint, advancing *p */
static uint32_t utf8_next(const char **p) {
    const unsigned char *s = (const unsigned char *)(*p);
    if (!s || !*s) return 0;
    uint32_t c = s[0];
    if (c < 0x80) {
        *p += 1;
        return c;
    }
    if ((c & 0xE0) == 0xC0 && (s[1] & 0xC0) == 0x80) {
        *p += 2;
        return ((c & 0x1F) << 6) | (s[1] & 0x3F);
    }
    if ((c & 0xF0) == 0xE0 && (s[1] & 0xC0) == 0x80 && (s[2] & 0xC0) == 0x80) {
        *p += 3;
        return ((c & 0x0F) << 12) | ((s[1] & 0x3F) << 6) | (s[2] & 0x3F);
    }
    if ((c & 0xF8) == 0xF0 && (s[1] & 0xC0) == 0x80 && (s[2] & 0xC0) == 0x80 && (s[3] & 0xC0) == 0x80) {
        *p += 4;
        return ((c & 0x07) << 18) | ((s[1] & 0x3F) << 12) | ((s[2] & 0x3F) << 6) | (s[3] & 0x3F);
    }
    *p += 1;
    return '?';
}

static int load_font_file(const char *path, const char *family_alias, int weight) {
    if (!path || !path[0] || g_font_count >= MAX_LOADED_FONTS) return 0;
    FILE *f = fopen(path, "rb");
    if (!f) return 0;
    fseek(f, 0, SEEK_END);
    long sz = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (sz <= 0 || sz > 32 * 1024 * 1024) { fclose(f); return 0; }

    uint8_t *data = (uint8_t *)malloc((size_t)sz);
    if (!data) { fclose(f); return 0; }
    size_t rd = fread(data, 1, (size_t)sz, f);
    fclose(f);
    if ((long)rd != sz) { free(data); return 0; }

    int offset = stbtt_GetFontOffsetForIndex(data, 0);
    if (offset < 0) { free(data); return 0; }

    LoadedFont *lf = &g_fonts[g_font_count];
    memset(lf, 0, sizeof(*lf));
    if (!stbtt_InitFont(&lf->info, data, offset)) {
        free(data);
        return 0;
    }
    clean_family(family_alias && family_alias[0] ? family_alias : "sans-serif", lf->family, sizeof(lf->family));
    lf->weight = weight > 0 ? weight : 400;
    lf->ttf_data = data;
    lf->valid = 1;
    g_font_count++;
    return 1;
}

static int try_load_any(const char **candidates, const char *alias, int weight) {
    for (int i = 0; candidates[i]; i++) {
        if (load_font_file(candidates[i], alias, weight)) return 1;
    }
    return 0;
}

static int scan_dir_for_ttf(const char *dir_path, int depth, const char *alias, int weight) {
    if (depth > 4) return 0;
    DIR *d = opendir(dir_path);
    if (!d) return 0;
    struct dirent *ent;
    char full[1024];
    while ((ent = readdir(d)) != NULL) {
        if (ent->d_name[0] == '.') continue;
        snprintf(full, sizeof(full), "%s/%s", dir_path, ent->d_name);
        struct stat st;
        if (stat(full, &st) != 0) continue;
        if (S_ISDIR(st.st_mode)) {
            if (scan_dir_for_ttf(full, depth + 1, alias, weight)) {
                closedir(d);
                return 1;
            }
        } else if (S_ISREG(st.st_mode)) {
            size_t l = strlen(ent->d_name);
            if (l > 4 && (strcasecmp(ent->d_name + l - 4, ".ttf") == 0 ||
                          strcasecmp(ent->d_name + l - 4, ".otf") == 0)) {
                if (load_font_file(full, alias, weight)) {
                    closedir(d);
                    return 1;
                }
            }
        }
    }
    closedir(d);
    return 0;
}

static void ensure_system_fonts(void) {
    if (g_sys_fonts_scanned) return;
    g_sys_fonts_scanned = 1;

    static const char *sans_reg[] = {
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
        "/usr/share/fonts/liberation-sans/LiberationSans-Regular.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
        NULL
    };
    static const char *sans_bold[] = {
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationSans-Bold.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSansBold.ttf",
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/liberation-sans/LiberationSans-Bold.ttf",
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        NULL
    };
    static const char *mono_reg[] = {
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
        "/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf",
        "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
        "/System/Library/Fonts/Supplemental/Courier New.ttf",
        NULL
    };
    static const char *mono_bold[] = {
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf",
        "/usr/share/fonts/TTF/DejaVuSansMono-Bold.ttf",
        "/System/Library/Fonts/Supplemental/Courier New Bold.ttf",
        NULL
    };
    static const char *serif_reg[] = {
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
        "/usr/share/fonts/TTF/DejaVuSerif.ttf",
        "/System/Library/Fonts/Supplemental/Georgia.ttf",
        NULL
    };
    static const char *serif_bold[] = {
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
        "/usr/share/fonts/TTF/DejaVuSerif-Bold.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Bold.ttf",
        NULL
    };

    int got_sans = try_load_any(sans_reg, "sans-serif", 400);
    try_load_any(sans_bold, "sans-serif", 700);
    try_load_any(mono_reg, "monospace", 400);
    try_load_any(mono_bold, "monospace", 700);
    try_load_any(serif_reg, "serif", 400);
    try_load_any(serif_bold, "serif", 700);

    if (!got_sans) {
        if (!scan_dir_for_ttf("/usr/share/fonts", 0, "sans-serif", 400)) {
            scan_dir_for_ttf("/usr/local/share/fonts", 0, "sans-serif", 400);
        }
    }
}

int64_t arca_font_register(const char *path, const char *family_alias, int64_t weight) {
    ensure_system_fonts();
    return (int64_t)load_font_file(path, family_alias, (int)(weight > 0 ? weight : 400));
}

static LoadedFont *resolve_font(const char *family, int64_t weight) {
    ensure_system_fonts();
    if (g_font_count == 0) return NULL;
    char fam[128];
    clean_family(family ? family : "sans-serif", fam, sizeof(fam));
    int w = (int)(weight > 0 ? weight : 400);

    /* 1. Exact family match (closest weight) */
    int best = -1, best_diff = 999999;
    for (int i = 0; i < g_font_count; i++) {
        if (strcmp(g_fonts[i].family, fam) == 0) {
            int diff = abs(g_fonts[i].weight - w);
            if (diff < best_diff) { best_diff = diff; best = i; }
        }
    }
    if (best >= 0) return &g_fonts[best];

    /* 2. Generic CSS family mapping */
    const char *want = "sans-serif";
    if (strstr(fam, "mono") || strstr(fam, "code") || strstr(fam, "courier") || strstr(fam, "menlo")) {
        want = "monospace";
    } else if (strstr(fam, "serif") && !strstr(fam, "sans")) {
        want = "serif";
    }
    for (int i = 0; i < g_font_count; i++) {
        if (strcmp(g_fonts[i].family, want) == 0) {
            int diff = abs(g_fonts[i].weight - w);
            if (diff < best_diff) { best_diff = diff; best = i; }
        }
    }
    if (best >= 0) return &g_fonts[best];

    /* 3. Any loaded font fallback */
    return &g_fonts[0];
}

double arca_font_measure(const char *text, const char *family, double size, int64_t weight, double letter_spacing) {
    if (!text || !text[0]) return 0.0;
    double sz = size > 1.0 ? size : 16.0;

    uint64_t mk = 14695981039346656037ULL;
    mk = fnv1a_str(mk, text);
    mk = fnv1a_str(mk, family ? family : "");
    mk ^= (uint64_t)((int)round(sz * 4.0)) * 2654435761ULL;
    mk ^= (uint64_t)weight * 11400714819323198485ULL;
    mk ^= (uint64_t)((int)round(letter_spacing * 10.0)) * 40503ULL;
    int mslot = (int)(mk & (MEASURE_CACHE_SLOTS - 1));
    if (g_measure_cache[mslot].valid && g_measure_cache[mslot].key == mk) {
        return g_measure_cache[mslot].width;
    }

    LoadedFont *lf = resolve_font(family, weight);
    double adv_total = 0.0;
    if (!lf) {
        adv_total = (double)strlen(text) * (sz * 0.56 + letter_spacing);
    } else {
        float scale = stbtt_ScaleForPixelHeight(&lf->info, (float)sz);
        const char *p = text;
        uint32_t prev_cp = 0;
        while (*p) {
            uint32_t cp = utf8_next(&p);
            if (cp == 0) break;
            int adv = 0, lsb = 0;
            stbtt_GetCodepointHMetrics(&lf->info, (int)cp, &adv, &lsb);
            if (prev_cp) {
                adv_total += (double)stbtt_GetCodepointKernAdvance(&lf->info, (int)prev_cp, (int)cp) * (double)scale;
                adv_total += letter_spacing;
            }
            adv_total += (double)adv * (double)scale;
            prev_cp = cp;
        }
    }

    g_measure_cache[mslot].key = mk;
    g_measure_cache[mslot].width = adv_total;
    g_measure_cache[mslot].valid = 1;
    return adv_total;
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
    double eff_size = (size > 1.0 ? size : 16.0) * (sx > 0.05 ? sx : 1.0);
    double eff_ls = letter_spacing * (sx > 0.05 ? sx : 1.0);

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
        LoadedFont *lf = resolve_font(family, weight);
        if (!lf) return;
        float scale = stbtt_ScaleForPixelHeight(&lf->info, (float)eff_size);
        int asc_i = 0, desc_i = 0, gap_i = 0;
        stbtt_GetFontVMetrics(&lf->info, &asc_i, &desc_i, &gap_i);
        double asc = (double)asc_i * (double)scale;
        double desc = (double)(-desc_i) * (double)scale;
        double adv_total = arca_font_measure(text, family, eff_size, weight, eff_ls);

        int bw = (int)ceil(adv_total) + 12;
        int bh = (int)ceil(asc + desc) + 12;
        if (bw < 2) bw = 2;
        if (bh < 2) bh = 2;
        if (bw > 4096) bw = 4096;
        if (bh > 1024) bh = 1024;

        uint8_t *mask = (uint8_t *)calloc((size_t)bw * (size_t)bh, 1);
        if (!mask) return;

        double pen_x = 3.0;
        double baseline_y = asc + 3.0;
        const char *p = text;
        uint32_t prev_cp = 0;
        while (*p) {
            uint32_t cp = utf8_next(&p);
            if (cp == 0) break;
            if (prev_cp) {
                pen_x += (double)stbtt_GetCodepointKernAdvance(&lf->info, (int)prev_cp, (int)cp) * (double)scale;
                pen_x += eff_ls;
            }
            int adv = 0, lsb = 0;
            stbtt_GetCodepointHMetrics(&lf->info, (int)cp, &adv, &lsb);
            float shift_x = (float)(pen_x - floor(pen_x));
            int ix0 = 0, iy0 = 0, ix1 = 0, iy1 = 0;
            stbtt_GetCodepointBitmapBoxSubpixel(&lf->info, (int)cp, scale, scale, shift_x, 0.0f, &ix0, &iy0, &ix1, &iy1);
            int gw = ix1 - ix0;
            int gh = iy1 - iy0;
            if (gw > 0 && gh > 0) {
                uint8_t *gbuf = (uint8_t *)malloc((size_t)gw * (size_t)gh);
                if (gbuf) {
                    stbtt_MakeCodepointBitmapSubpixel(&lf->info, gbuf, gw, gh, gw, scale, scale, shift_x, 0.0f, (int)cp);
                    int ox = (int)floor(pen_x) + ix0;
                    int oy = (int)round(baseline_y) + iy0;
                    for (int gy = 0; gy < gh; gy++) {
                        int my = oy + gy;
                        if (my < 0 || my >= bh) continue;
                        uint8_t *mrow = mask + (size_t)my * (size_t)bw;
                        const uint8_t *grow = gbuf + (size_t)gy * (size_t)gw;
                        for (int gx = 0; gx < gw; gx++) {
                            int mx = ox + gx;
                            if (mx < 0 || mx >= bw) continue;
                            uint32_t v = (uint32_t)mrow[mx] + (uint32_t)grow[gx];
                            mrow[mx] = (uint8_t)(v > 255 ? 255 : v);
                        }
                    }
                    free(gbuf);
                }
            }
            pen_x += (double)adv * (double)scale;
            prev_cp = cp;
        }

        free(victim->alpha_mask);
        victim->key_hash = kh;
        victim->w = bw;
        victim->h = bh;
        victim->advance = adv_total;
        victim->alpha_mask = mask;
        victim->lru_tick = ++g_lru_clock;
        hit = victim;
    }

    if (!hit || !hit->alpha_mask) return;

    double tx = b->state.a * x + b->state.c * y + b->state.tx;
    double ty = b->state.b * x + b->state.d * y + b->state.ty;
    if (align == 1 && max_w > 0) tx += (max_w * sx - hit->advance) * 0.5;
    else if (align == 2 && max_w > 0) tx += (max_w * sx - hit->advance);

    int dst_x0 = (int)round(tx) - 3;
    int dst_y0 = (int)round(ty) - 3;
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

int64_t arca_raster_load_image(const char *path) {
    if (!path || !path[0]) return 0;
    int w = 0, h = 0, comp = 0;
    unsigned char *px = stbi_load(path, &w, &h, &comp, 4);
    if (!px || w <= 0 || h <= 0) {
        if (px) stbi_image_free(px);
        return 0;
    }
    int64_t bh = arca_raster_alloc_buf(w, h);
    ArcaPixelBuf *b = arca_raster_get_buf(bh);
    if (!b) {
        stbi_image_free(px);
        return 0;
    }
    memcpy(b->pixels, px, (size_t)w * (size_t)h * 4);
    stbi_image_free(px);
    return bh;
}

int64_t arca_raster_save_png(int64_t buf_h, const char *path) {
    ArcaPixelBuf *b = arca_raster_get_buf(buf_h);
    if (!b || !path || !path[0]) return 0;
    int ok = stbi_write_png(path, b->width, b->height, 4, b->pixels, b->width * 4);
    return ok ? 1 : 0;
}
