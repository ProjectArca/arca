// Native Apple Metal 3D PBR + Shadow Map + 4x MSAA + 3D Line/Gizmo + HUD Renderer
// Consumes Arca3D v2 (`ACD3` v2) binary command buffers zero-copy from 64-bit Arca linear memory.

#import <Cocoa/Cocoa.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreText/CoreText.h>
#import <ImageIO/ImageIO.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#include <mach/mach_time.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define ARCA3D_MAGIC          0x33444341u
#define ARCA3D_V2             2u
#define OP_CLEAR              1u
#define OP_SET_CAMERA         2u
#define OP_SET_LIGHTS         3u
#define OP_UPLOAD_MESH        4u
#define OP_UPLOAD_TEXTURE     5u
#define OP_UPLOAD_MATERIALS   6u
#define OP_DRAW_INSTANCED_PBR 7u
#define OP_DRAW_LINES         8u
#define OP_UPLOAD_SKIN        9u
#define OP_SET_BONES          10u

#define MAX_MESHES            512
#define MAX_TEXTURES          256
#define MAX_BONES             128
#define MAX_MATERIALS         256
#define MAX_DRAWS_FRAME       1024
#define MAX_HUD_QUADS         256
#define MAX_HUD_GLYPHS        4096
#define SHADOW_MAP_SIZE       2048
#define HUD_ATLAS_W           1024
#define HUD_ATLAS_H           512
#define HUD_HASH_CAP          2048
#define EV_CAP                256

static inline void *ptr64_from_words(const uint32_t *w, uint32_t idx) {
    uint64_t lo = (uint64_t)w[idx];
    uint64_t hi = (uint64_t)w[idx + 1];
    return (void *)(uintptr_t)((hi << 32) | lo);
}

typedef struct __attribute__((aligned(16))) {
    float pos_radius[4];
    float col_intensity[4];
} PointLightGPU;

typedef struct __attribute__((aligned(16))) {
    float view_proj[16];
    float light_vp[16];
    float cam_pos_near[4];
    float sun_dir_int[4];
    float sun_col_fogd[4];
    float sky_col_pcnt[4];
    float gnd_col_bias[4];
    float fog_col_far[4];
    PointLightGPU points[8];
} FrameUniforms;

typedef struct __attribute__((aligned(16))) {
    float albedo[4];
    float metallic;
    float roughness;
    float ao;
    uint32_t flags;
    float emissive[4];
} PbrMaterialGPU;
_Static_assert(sizeof(PbrMaterialGPU) == 48, "PbrMaterialGPU must be 48 bytes");

typedef struct __attribute__((aligned(16))) {
    float rect[4];
    float radius;
    float _p0;
    uint32_t fill_rgba;
    uint32_t border_rgba;
    float _pad[4];
} HudQuadGPU;
_Static_assert(sizeof(HudQuadGPU) == 48, "HudQuadGPU must be 48 bytes");

typedef struct __attribute__((aligned(16))) {
    float rect[4];
    float uv[4];
    uint32_t rgba;
    uint32_t _p0, _p1, _p2;
} HudGlyphGPU;
_Static_assert(sizeof(HudGlyphGPU) == 48, "HudGlyphGPU must be 48 bytes");

static const char *ARCA3D_MSL =
"#include <metal_stdlib>\n"
"using namespace metal;\n"
"\n"
"struct MeshVert { float px, py, pz, nx, ny, nz, u, v; };\n"
"struct SkinVert { float4 joints; float4 weights; };\n"
"struct LineVert { float px, py, pz; uint rgba; };\n"
"struct PointLight { float4 pos_radius; float4 col_intensity; };\n"
"struct FrameUniforms {\n"
"    float4x4 view_proj;\n"
"    float4x4 light_vp;\n"
"    float4 cam_pos_near;\n"
"    float4 sun_dir_int;\n"
"    float4 sun_col_fogd;\n"
"    float4 sky_col_pcnt;\n"
"    float4 gnd_col_bias;\n"
"    float4 fog_col_far;\n"
"    PointLight points[8];\n"
"};\n"
"struct PbrMat { float4 albedo; float metallic; float roughness; float ao; uint flags; float4 emissive; };\n"
"\n"
"static float4 unpack_rgba(uint c) {\n"
"    return float4(((c>>24)&255)/255.0, ((c>>16)&255)/255.0, ((c>>8)&255)/255.0, (c&255)/255.0);\n"
"}\n"
"\n"
"static float4x4 eval_skin_mat(SkinVert sv, constant float4x4 *bones) {\n"
"    uint j0 = min(uint(sv.joints.x), 127u), j1 = min(uint(sv.joints.y), 127u);\n"
"    uint j2 = min(uint(sv.joints.z), 127u), j3 = min(uint(sv.joints.w), 127u);\n"
"    float4x4 sm = bones[j0] * sv.weights.x + bones[j1] * sv.weights.y + bones[j2] * sv.weights.z + bones[j3] * sv.weights.w;\n"
"    return sm;\n"
"}\n"
"\n"
"// --- Pass 1: Directional Shadow Map Vertex Shader (with optional GPU Skeletal Skinning) ---\n"
"vertex float4 vs_shadow(uint vid [[vertex_id]], uint iid [[instance_id]],\n"
"                        constant MeshVert *verts [[buffer(0)]],\n"
"                        constant float4x4 *mats [[buffer(1)]],\n"
"                        constant FrameUniforms &u [[buffer(2)]],\n"
"                        constant SkinVert *skins [[buffer(3)]],\n"
"                        constant float4x4 *bones [[buffer(4)]],\n"
"                        constant uint &use_skin [[buffer(5)]]) {\n"
"    MeshVert v = verts[vid];\n"
"    float4 lp = float4(v.px, v.py, v.pz, 1.0);\n"
"    if (use_skin != 0u) lp = eval_skin_mat(skins[vid], bones) * lp;\n"
"    float4 wp = mats[iid] * lp;\n"
"    return u.light_vp * wp;\n"
"}\n"
"\n"
"// --- Pass 2: Cook-Torrance GGX PBR + PCF Soft Shadows + Textures + GPU Skinning ---\n"
"struct PbrVSOut {\n"
"    float4 pos [[position]];\n"
"    float3 world_pos;\n"
"    float3 world_nrm;\n"
"    float4 shadow_pos;\n"
"    float4 tint;\n"
"    float2 uv;\n"
"};\n"
"\n"
"vertex PbrVSOut vs_pbr(uint vid [[vertex_id]], uint iid [[instance_id]],\n"
"                       constant MeshVert *verts [[buffer(0)]],\n"
"                       constant float4x4 *mats [[buffer(1)]],\n"
"                       constant float4 *cols [[buffer(2)]],\n"
"                       constant FrameUniforms &u [[buffer(3)]],\n"
"                       constant SkinVert *skins [[buffer(4)]],\n"
"                       constant float4x4 *bones [[buffer(5)]],\n"
"                       constant uint &use_skin [[buffer(6)]]) {\n"
"    MeshVert v = verts[vid];\n"
"    float4 lp = float4(v.px, v.py, v.pz, 1.0);\n"
"    float3 ln = float3(v.nx, v.ny, v.nz);\n"
"    if (use_skin != 0u) {\n"
"        float4x4 sm = eval_skin_mat(skins[vid], bones);\n"
"        lp = sm * lp;\n"
"        ln = normalize((sm * float4(ln, 0.0)).xyz);\n"
"    }\n"
"    float4x4 m = mats[iid];\n"
"    float4 wp = m * lp;\n"
"    float3 c0 = m[0].xyz, c1 = m[1].xyz, c2 = m[2].xyz;\n"
"    float3x3 nrm_m = float3x3(c0 / max(dot(c0, c0), 1e-6), c1 / max(dot(c1, c1), 1e-6), c2 / max(dot(c2, c2), 1e-6));\n"
"    PbrVSOut o;\n"
"    o.pos = u.view_proj * wp;\n"
"    o.world_pos = wp.xyz;\n"
"    o.world_nrm = normalize(nrm_m * ln);\n"
"    o.shadow_pos = u.light_vp * wp;\n"
"    o.tint = cols[iid];\n"
"    o.uv = float2(v.u, v.v);\n"
"    return o;\n"
"}\n"
"\n"
"static float dist_ggx(float ndh, float rough) {\n"
"    float a = rough * rough;\n"
"    float a2 = a * a;\n"
"    float d = ndh * ndh * (a2 - 1.0) + 1.0;\n"
"    return a2 / max(3.14159265 * d * d, 0.0001);\n"
"}\n"
"static float geom_schlick(float ndv, float rough) {\n"
"    float r = rough + 1.0;\n"
"    float k = (r * r) / 8.0;\n"
"    return ndv / max(ndv * (1.0 - k) + k, 0.0001);\n"
"}\n"
"static float3 fresnel_schlick(float ct, float3 f0) {\n"
"    return f0 + (1.0 - f0) * pow(clamp(1.0 - ct, 0.0, 1.0), 5.0);\n"
"}\n"
"static float3 eval_pbr_light(float3 N, float3 V, float3 L, float3 rad, float3 albedo, float metallic, float rough, float3 f0) {\n"
"    float ndl = max(dot(N, L), 0.0);\n"
"    if (ndl <= 0.0001) return float3(0.0);\n"
"    float3 H = normalize(V + L);\n"
"    float ndv = max(dot(N, V), 0.001);\n"
"    float ndh = max(dot(N, H), 0.0);\n"
"    float hdv = max(dot(H, V), 0.0);\n"
"    float D = dist_ggx(ndh, rough);\n"
"    float G = geom_schlick(ndv, rough) * geom_schlick(ndl, rough);\n"
"    float3 F = fresnel_schlick(hdv, f0);\n"
"    float3 spec = (D * G * F) / max(4.0 * ndv * ndl, 0.001);\n"
"    float3 kd = (1.0 - F) * (1.0 - metallic);\n"
"    return (kd * albedo / 3.14159265 + spec) * rad * ndl;\n"
"}\n"
"static float hash21(float2 p) {\n"
"    p = fract(p * float2(123.34, 456.21));\n"
"    p += dot(p, p + 45.32);\n"
"    return fract(p.x * p.y);\n"
"}\n"
"static float vnoise2(float2 p) {\n"
"    float2 i = floor(p); float2 f = fract(p);\n"
"    f = f * f * (3.0 - 2.0 * f);\n"
"    float a = hash21(i), b = hash21(i + float2(1.0, 0.0));\n"
"    float c = hash21(i + float2(0.0, 1.0)), d = hash21(i + float2(1.0, 1.0));\n"
"    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);\n"
"}\n"
"static float fbm2(float2 p) {\n"
"    float v = 0.0, a = 0.5;\n"
"    for (int i = 0; i < 4; i++) { v += a * vnoise2(p); p = p * 2.07 + float2(17.1, 31.7); a *= 0.5; }\n"
"    return v;\n"
"}\n"
"static float3 perturb_bump(float3 N, float3 wp, float h, float amp) {\n"
"    float3 dpdx = dfdx(wp); float3 dpdy = dfdy(wp);\n"
"    float dhdx = dfdx(h); float dhdy = dfdy(h);\n"
"    float3 r1 = cross(dpdy, N); float3 r2 = cross(N, dpdx);\n"
"    float det = dot(dpdx, r1);\n"
"    if (abs(det) < 1e-8) return N;\n"
"    float3 grad = ((det > 0.0 ? 1.0 : -1.0) * (dhdx * r1 + dhdy * r2)) / max(abs(det), 1e-6);\n"
"    float gl = length(grad);\n"
"    if (gl > 1.0) grad /= gl;\n"
"    return normalize(N - amp * grad);\n"
"}\n"
"\n"
"static float3 apply_normal_map(float3 N, float3 wp, float2 uv, float3 map_n) {\n"
"    float3 dp1 = dfdx(wp); float3 dp2 = dfdy(wp);\n"
"    float2 duv1 = dfdx(uv); float2 duv2 = dfdy(uv);\n"
"    float3 dp2perp = cross(dp2, N);\n"
"    float3 dp1perp = cross(N, dp1);\n"
"    float3 T = dp2perp * duv1.x + dp1perp * duv2.x;\n"
"    float3 B = dp2perp * duv1.y + dp1perp * duv2.y;\n"
"    float invmax = rsqrt(max(dot(T, T), dot(B, B)) + 1e-8);\n"
"    float3x3 TBN = float3x3(T * invmax, B * invmax, N);\n"
"    return normalize(TBN * map_n);\n"
"}\n"
"\n"
"fragment float4 fs_pbr(PbrVSOut in [[stage_in]],\n"
"                       bool is_front [[front_facing]],\n"
"                       constant FrameUniforms &u [[buffer(0)]],\n"
"                       constant PbrMat &mat [[buffer(1)]],\n"
"                       depth2d<float> shadow_map [[texture(0)]],\n"
"                       texture2d<float> albedo_tex [[texture(1)]],\n"
"                       texture2d<float> normal_tex [[texture(2)]]) {\n"
"    float3 N = normalize(in.world_nrm);\n"
"    if (!is_front && (mat.flags & 1u) != 0u) N = -N;\n"
"    float3 V = normalize(u.cam_pos_near.xyz - in.world_pos);\n"
"    float3 base = mat.albedo.rgb * in.tint.rgb;\n"
"    float alpha = mat.albedo.a * in.tint.a;\n"
"    constexpr sampler tex_s(coord::normalized, address::repeat, filter::linear, mip_filter::linear);\n"
"    if (((mat.flags >> 12u) & 255u) != 0u) {\n"
"        float4 ts = albedo_tex.sample(tex_s, in.uv);\n"
"        base *= pow(max(ts.rgb, float3(0.0)), float3(2.2));\n"
"        alpha *= ts.a;\n"
"    }\n"
"    if (((mat.flags >> 20u) & 255u) != 0u) {\n"
"        float3 mn = normal_tex.sample(tex_s, in.uv).xyz * 2.0 - 1.0;\n"
"        N = apply_normal_map(N, in.world_pos, in.uv, mn);\n"
"    }\n"
"    if ((mat.flags & 2u) != 0u) return float4(base + mat.emissive.rgb * mat.emissive.w, alpha);\n"
"\n"
"    // Crisp anti-aliased infinite CAD studio grid on ground plane\n"
"    if ((mat.flags & 16u) != 0u) {\n"
"        float2 coord = in.world_pos.xz;\n"
"        float2 g1 = abs(fract(coord - 0.5) - 0.5) / max(fwidth(coord), float2(0.0005));\n"
"        float minor = 1.0 - min(min(g1.x, g1.y), 1.0);\n"
"        float2 g5 = abs(fract(coord * 0.2 - 0.5) - 0.5) / max(fwidth(coord * 0.2), float2(0.0005));\n"
"        float major = 1.0 - min(min(g5.x, g5.y), 1.0);\n"
"        float d_orig = length(coord);\n"
"        float fade = exp(-d_orig * 0.025);\n"
"        base += float3(0.07, 0.12, 0.20) * minor * 0.45 * fade;\n"
"        base += float3(0.14, 0.28, 0.48) * major * 0.85 * fade;\n"
"        float ax_x = 1.0 - smoothstep(0.0, max(fwidth(coord.y) * 1.4, 0.015), abs(coord.y));\n"
"        float ax_z = 1.0 - smoothstep(0.0, max(fwidth(coord.x) * 1.4, 0.015), abs(coord.x));\n"
"        base = mix(base, float3(0.65, 0.20, 0.24), ax_x * 0.55 * fade);\n"
"        base = mix(base, float3(0.20, 0.44, 0.78), ax_z * 0.55 * fade);\n"
"    }\n"
"\n"
"    float metallic = clamp(mat.metallic, 0.0, 1.0);\n"
"    float rough = clamp(mat.roughness, 0.05, 1.0);\n"
"    float ao_mod = mat.ao;\n"
"    float3 extra_emissive = float3(0.0);\n"
"    float sss_amt = 0.0;\n"
"    uint surf_mode = (mat.flags >> 8u) & 15u;\n"
"    if (surf_mode > 0u) {\n"
"        float2 uv = in.uv;\n"
"        float2 wp2 = in.world_pos.xy * 11.0 + in.world_pos.zy * 7.0;\n"
"        if (surf_mode == 1u || surf_mode == 7u) {\n"
"            // Realistic Human Skin + subtle pores + warm tone variation + SSS wrap\n"
"            float pores = vnoise2(uv * 85.0) * 0.55 + vnoise2(wp2 * 14.0) * 0.45;\n"
"            float blotch = fbm2(wp2 * 2.0);\n"
"            base *= mix(float3(0.95, 0.91, 0.89), float3(1.03, 1.01, 0.99), blotch);\n"
"            rough = clamp(rough + (pores - 0.5) * 0.10, 0.34, 0.72);\n"
"            N = perturb_bump(N, in.world_pos, pores, 0.035);\n"
"            sss_amt = 0.46;\n"
"            if (surf_mode == 7u) {\n"
"                // Glowing molten Norse diamond/rune lattice on bare muscular forearms!\n"
"                float2 ruv = float2(uv.x * 4.0, uv.y * 2.2);\n"
"                float d1 = abs(fract(ruv.x + ruv.y) - 0.5);\n"
"                float d2 = abs(fract(ruv.x - ruv.y) - 0.5);\n"
"                float jitter = (vnoise2(uv * 16.0) - 0.5) * 0.04;\n"
"                float line = max(1.0 - smoothstep(0.018, 0.056, d1 + jitter), 1.0 - smoothstep(0.018, 0.056, d2 - jitter));\n"
"                float mask = smoothstep(0.10, 0.24, uv.y) * (1.0 - smoothstep(0.76, 0.90, uv.y));\n"
"                float glow = line * mask;\n"
"                float core = smoothstep(0.55, 0.95, glow);\n"
"                float3 rcol = mix(float3(1.0, 0.36, 0.04), float3(1.0, 0.88, 0.42), core);\n"
"                float r_int = max(mat.emissive.w, 1.0);\n"
"                extra_emissive += rcol * glow * 1.75 * r_int;\n"
"                base = mix(base, float3(0.92, 0.48, 0.18), glow * 0.40);\n"
"            }\n"
"        } else if (surf_mode == 2u) {\n"
"            // Hammered Forged Viking Steel (smooth isotropic hammered fBM + subtle patina)\n"
"            float hammer = fbm2(wp2 * 2.1);\n"
"            float micro = fbm2(wp2 * 5.8 + float2(4.2, 9.1));\n"
"            float edge_wear = smoothstep(0.56, 0.78, hammer);\n"
"            float h = hammer * 0.72 + micro * 0.28;\n"
"            base *= mix(0.74, 1.18, h);\n"
"            base = mix(base, base * float3(1.14, 1.12, 1.08), edge_wear * 0.35);\n"
"            rough = clamp(rough + (0.52 - hammer) * 0.26 - edge_wear * 0.12, 0.16, 0.62);\n"
"            ao_mod *= mix(0.84, 1.04, hammer);\n"
"            N = perturb_bump(N, in.world_pos, h, 0.065);\n"
"        } else if (surf_mode == 3u) {\n"
"            // Weathered Grain Leather (belts, boots, bracers, corset)\n"
"            float grain = fbm2(wp2 * 5.2);\n"
"            float wear = fbm2(wp2 * 1.9);\n"
"            base *= mix(0.78, 1.16, wear * 0.70 + grain * 0.30);\n"
"            rough = clamp(rough + (grain - 0.5) * 0.16 - (wear - 0.5) * 0.12, 0.38, 0.84);\n"
"            N = perturb_bump(N, in.world_pos, grain * 0.6 + wear * 0.4, 0.07);\n"
"        } else if (surf_mode == 4u) {\n"
"            // Herringbone & Nordic Braided Textile Weave (trousers & center tabard)\n"
"            float2 tw = uv * float2(26.0, 34.0);\n"
"            float col_alt = floor(tw.x);\n"
"            float dir = (fract(col_alt * 0.5) > 0.25) ? 1.0 : -1.0;\n"
"            float chev = 0.5 + 0.5 * sin((tw.y + dir * fract(tw.x) * 2.2) * 6.28318);\n"
"            float weave = mix(0.78, 1.14, chev) * mix(0.92, 1.06, vnoise2(tw * 0.6));\n"
"            base *= weave;\n"
"            rough = clamp(rough + (0.5 - chev) * 0.14, 0.60, 0.95);\n"
"            N = perturb_bump(N, in.world_pos, chev, 0.16);\n"
"        } else if (surf_mode == 5u) {\n"
"            // Multi-Tone Wolf Fur & Anisotropic Hair Strands (root uv.y=0 -> tip uv.y=1)\n"
"            float strand = vnoise2(float2(uv.x * 42.0, uv.y * 4.0));\n"
"            float fine = vnoise2(float2(uv.x * 96.0, uv.y * 7.0));\n"
"            float tip_grad = smoothstep(0.08, 0.92, uv.y);\n"
"            float3 root_col = base * float3(0.48, 0.46, 0.44);\n"
"            float3 tip_col = base * float3(1.24, 1.22, 1.18);\n"
"            base = mix(root_col, tip_col, tip_grad * 0.78 + strand * 0.22);\n"
"            base *= mix(0.84, 1.12, fine);\n"
"            rough = clamp(rough + (0.5 - strand) * 0.16, 0.40, 0.84);\n"
"            N = perturb_bump(N, in.world_pos, strand * 0.7 + fine * 0.3, 0.11);\n"
"        } else if (surf_mode == 6u) {\n"
"            // Ridged Ram Horn: annular growth rings (uv.y) + keratin flutes (uv.x)\n"
"            float ring = 0.5 + 0.5 * sin(uv.y * 26.0 * 6.28318 + fbm2(uv * 8.0) * 1.8);\n"
"            float flute = vnoise2(float2(uv.x * 32.0, uv.y * 5.0));\n"
"            float dark_root = smoothstep(0.0, 0.25, uv.y);\n"
"            base *= mix(0.64, 1.12, ring * 0.50 + flute * 0.25 + dark_root * 0.25);\n"
"            rough = clamp(rough + (0.5 - ring) * 0.20, 0.32, 0.76);\n"
"            N = perturb_bump(N, in.world_pos, ring * 0.75 + flute * 0.25, 0.18);\n"
"        }\n"
"    }\n"
"    float3 f0 = mix(float3(0.04), base, metallic);\n"
"\n"
"    // 3x3 PCF Directional Shadow sampling\n"
"    float shadow = 1.0;\n"
"    if ((mat.flags & 8u) != 0u) {\n"
"        float3 sp = in.shadow_pos.xyz / max(in.shadow_pos.w, 0.0001);\n"
"        float2 suv = float2(sp.x * 0.5 + 0.5, 0.5 - sp.y * 0.5);\n"
"        if (suv.x > 0.002 && suv.x < 0.998 && suv.y > 0.002 && suv.y < 0.998 && sp.z > 0.0 && sp.z < 1.0) {\n"
"            constexpr sampler sh_s(coord::normalized, address::clamp_to_edge, filter::linear, compare_func::less_equal);\n"
"            float bias = u.gnd_col_bias.w + (1.0 - max(dot(N, normalize(u.sun_dir_int.xyz)), 0.0)) * 0.0022;\n"
"            float texel = 1.0 / 2048.0;\n"
"            float acc = 0.0;\n"
"            for (int oy = -1; oy <= 1; oy++) {\n"
"                for (int ox = -1; ox <= 1; ox++) {\n"
"                    acc += shadow_map.sample_compare(sh_s, suv + float2(ox, oy) * texel * 1.35, sp.z - bias);\n"
"                }\n"
"            }\n"
"            shadow = mix(0.22, 1.0, acc / 9.0);\n"
"        }\n"
"    }\n"
"\n"
"    // Sun directional PBR (or Anime Cel/Toon when mat.flags & 32u)\n"
"    float3 Lsun = normalize(u.sun_dir_int.xyz);\n"
"    float3 col;\n"
"    if ((mat.flags & 32u) != 0u) {\n"
"        float ndl = dot(N, Lsun);\n"
"        float ndv = max(dot(N, V), 0.0);\n"
"        float cel = smoothstep(0.05, 0.14, ndl * shadow);\n"
"        float3 shadow_tint = mix(float3(0.66, 0.65, 0.80), float3(1.06, 1.04, 1.02), cel);\n"
"        float3 H = normalize(V + Lsun);\n"
"        float spec_band = smoothstep(0.72, 0.84, pow(max(dot(N, H), 0.0), mix(18.0, 48.0, 1.0 - rough))) * (0.28 + 0.55 * metallic) * cel;\n"
"        float rim = smoothstep(0.58, 0.80, 1.0 - ndv) * (0.22 + 0.25 * cel);\n"
"        float ink = mix(0.42, 1.0, smoothstep(0.10, 0.24, ndv));\n"
"        float3 pt_sum = float3(0.0);\n"
"        uint pcnt = min(as_type<uint>(u.sky_col_pcnt.w), 8u);\n"
"        for (uint i = 0; i < pcnt; i++) {\n"
"            float3 lp = u.points[i].pos_radius.xyz - in.world_pos;\n"
"            float d = length(lp);\n"
"            float rad_r = max(u.points[i].pos_radius.w, 0.1);\n"
"            if (d < rad_r) {\n"
"                float att = pow(clamp(1.0 - d / rad_r, 0.0, 1.0), 2.0) / (1.0 + 0.2 * d * d);\n"
"                float pndl = smoothstep(0.0, 0.35, max(dot(N, lp / max(d, 0.0001)), 0.0));\n"
"                pt_sum += base * u.points[i].col_intensity.rgb * (u.points[i].col_intensity.w * 0.28 * att * pndl);\n"
"            }\n"
"        }\n"
"        col = (base * shadow_tint * u.sun_col_fogd.rgb + u.sun_col_fogd.rgb * spec_band + u.sky_col_pcnt.rgb * rim + pt_sum) * ink + mat.emissive.rgb * mat.emissive.w;\n"
"    } else {\n"
"        float3 Lo = eval_pbr_light(N, V, Lsun, u.sun_col_fogd.rgb * u.sun_dir_int.w, base, metallic, rough, f0) * shadow;\n"
"        uint pcnt = min(as_type<uint>(u.sky_col_pcnt.w), 8u);\n"
"        for (uint i = 0; i < pcnt; i++) {\n"
"            float3 lp = u.points[i].pos_radius.xyz - in.world_pos;\n"
"            float d = length(lp);\n"
"            float rad_r = max(u.points[i].pos_radius.w, 0.1);\n"
"            if (d < rad_r) {\n"
"                float att = pow(clamp(1.0 - d / rad_r, 0.0, 1.0), 2.0) / (1.0 + 0.15 * d * d);\n"
"                Lo += eval_pbr_light(N, V, lp / max(d, 0.0001), u.points[i].col_intensity.rgb * u.points[i].col_intensity.w * att, base, metallic, rough, f0);\n"
"            }\n"
"        }\n"
"        float hemi = 0.5 + 0.5 * N.y;\n"
"        float3 amb_col = mix(u.gnd_col_bias.rgb, u.sky_col_pcnt.rgb, hemi);\n"
"        float3 R = reflect(-V, N);\n"
"        float3 env_spec = mix(u.gnd_col_bias.rgb * 0.8, u.sky_col_pcnt.rgb * 1.85, clamp(R.y * 0.5 + 0.5, 0.0, 1.0));\n"
"        float3 F_env = fresnel_schlick(max(dot(N, V), 0.0), f0);\n"
"        float3 ambient = ((1.0 - F_env) * (1.0 - metallic) * base * amb_col + F_env * env_spec * (1.0 - rough * 0.72)) * ao_mod;\n"
"        if (sss_amt > 0.01) {\n"
"            float wrap = clamp((dot(N, Lsun) + 0.55) / 1.55, 0.0, 1.0);\n"
"            float term_band = wrap * (1.0 - clamp(dot(N, Lsun), 0.0, 1.0));\n"
"            Lo += base * float3(1.0, 0.44, 0.30) * (term_band * sss_amt * u.sun_dir_int.w * 0.36 * mix(0.45, 1.0, shadow));\n"
"        }\n"
"        if (surf_mode == 5u) {\n"
"            float sheen = pow(1.0 - max(dot(N, V), 0.0), 3.0);\n"
"            ambient += base * u.sky_col_pcnt.rgb * (sheen * 0.55);\n"
"        }\n"
"        col = ambient + Lo + mat.emissive.rgb * mat.emissive.w + extra_emissive;\n"
"    }\n"
"\n"
"    // Exponential atmospheric fog\n"
"    float dist = length(u.cam_pos_near.xyz - in.world_pos);\n"
"    float fog_d = u.sun_col_fogd.w;\n"
"    float fog = 1.0 - exp(-dist * dist * fog_d * fog_d);\n"
"    col = mix(col, u.fog_col_far.rgb, clamp(fog, 0.0, 1.0));\n"
"\n"
"    // ACES Filmic tone mapping + gamma\n"
"    col = (col * (2.51 * col + 0.03)) / (col * (2.43 * col + 0.59) + 0.14);\n"
"    col = pow(clamp(col, 0.0, 1.0), float3(1.0 / 2.2));\n"
"    return float4(col, alpha);\n"
"}\n"
"\n"
"// --- 3D Line / Gizmo Pipeline ---\n"
"struct LineVSOut { float4 pos [[position]]; float4 col; };\n"
"vertex LineVSOut vs_line(uint vid [[vertex_id]],\n"
"                         constant LineVert *verts [[buffer(0)]],\n"
"                         constant FrameUniforms &u [[buffer(1)]]) {\n"
"    LineVert v = verts[vid];\n"
"    LineVSOut o;\n"
"    o.pos = u.view_proj * float4(v.px, v.py, v.pz, 1.0);\n"
"    o.col = unpack_rgba(v.rgba);\n"
"    return o;\n"
"}\n"
"fragment float4 fs_line(LineVSOut in [[stage_in]]) { return in.col; }\n"
"\n"
"// --- 2D Native HUD Overlay (SDF glass panels + CoreText glyph atlas) ---\n"
"struct HudQuad { float4 rect; float radius; float _p0; uint fill_rgba; uint border_rgba; float4 _pad; };\n"
"struct HudGlyph { float4 rect; float4 uv; uint rgba; uint _p0, _p1, _p2; };\n"
"struct HudQuadVS { float4 pos [[position]]; float2 local; float2 size; float radius; float4 fill; float4 border; };\n"
"vertex HudQuadVS vs_hud_quad(uint vid [[vertex_id]], uint iid [[instance_id]],\n"
"                             constant HudQuad *qs [[buffer(0)]], constant float2 &vp [[buffer(1)]]) {\n"
"    const float2 c[6] = { {0,0},{1,0},{0,1},{1,0},{1,1},{0,1} };\n"
"    HudQuad q = qs[iid]; float2 uv = c[vid];\n"
"    float2 px = q.rect.xy + uv * q.rect.zw;\n"
"    HudQuadVS o;\n"
"    o.pos = float4((px.x/vp.x)*2.0 - 1.0, 1.0 - (px.y/vp.y)*2.0, 0.0, 1.0);\n"
"    o.local = uv * q.rect.zw; o.size = q.rect.zw; o.radius = q.radius;\n"
"    o.fill = unpack_rgba(q.fill_rgba); o.border = unpack_rgba(q.border_rgba);\n"
"    return o;\n"
"}\n"
"fragment float4 fs_hud_quad(HudQuadVS in [[stage_in]]) {\n"
"    float2 h = in.size * 0.5;\n"
"    float r = min(in.radius, min(h.x, h.y));\n"
"    float2 p = abs(in.local - h) - (h - r);\n"
"    float d = length(max(p, 0.0)) + min(max(p.x, p.y), 0.0) - r;\n"
"    float outer = 1.0 - smoothstep(-0.6, 0.6, d);\n"
"    float inner = 1.0 - smoothstep(-0.6, 0.6, d + 1.0);\n"
"    float bmask = clamp(outer - inner, 0.0, 1.0);\n"
"    float4 col = mix(in.fill, in.border, bmask * in.border.a);\n"
"    return float4(col.rgb, max(in.fill.a * inner, in.border.a * bmask));\n"
"}\n"
"struct HudGlyphVS { float4 pos [[position]]; float2 uv; float4 col; };\n"
"vertex HudGlyphVS vs_hud_glyph(uint vid [[vertex_id]], uint iid [[instance_id]],\n"
"                               constant HudGlyph *gs [[buffer(0)]], constant float2 &vp [[buffer(1)]]) {\n"
"    const float2 c[6] = { {0,0},{1,0},{0,1},{1,0},{1,1},{0,1} };\n"
"    HudGlyph g = gs[iid]; float2 k = c[vid];\n"
"    float2 px = g.rect.xy + k * g.rect.zw;\n"
"    HudGlyphVS o;\n"
"    o.pos = float4((px.x/vp.x)*2.0 - 1.0, 1.0 - (px.y/vp.y)*2.0, 0.0, 1.0);\n"
"    o.uv = mix(g.uv.xy, g.uv.zw, k);\n"
"    o.col = unpack_rgba(g.rgba);\n"
"    return o;\n"
"}\n"
"fragment float4 fs_hud_glyph(HudGlyphVS in [[stage_in]], texture2d<float> atlas [[texture(0)]]) {\n"
"    constexpr sampler s(mag_filter::linear, min_filter::linear);\n"
"    float a = atlas.sample(s, in.uv).r;\n"
"    return float4(in.col.rgb, in.col.a * a);\n"
"}\n";

typedef struct {
    int64_t id;
    id<MTLBuffer> vbuf;
    id<MTLBuffer> ibuf;
    id<MTLBuffer> sbuf; // optional GPU skinning vertex buffer (32 bytes/vert)
    uint32_t idx_count;
} GpuMesh;

typedef struct {
    uint32_t mesh_id;
    uint32_t mat_id;
    uint32_t inst_count;
    uint32_t draw_flags;
    const void *mats_ptr;
    const void *cols_ptr;
    uint32_t bone_count;
    uint32_t bone_offset;
} PbrDrawCmd;

typedef struct {
    int64_t kind;
    int64_t code;
    double x, y;
} InputEv;

typedef struct {
    uint64_t key;
    uint16_t ax, ay, w, h;
    int16_t bx, by;
    uint8_t used;
} HudGlyphEntry;

typedef struct {
    NSWindow *window;
    CAMetalLayer *layer;
    id<MTLDevice> device;
    id<MTLCommandQueue> queue;
    id<MTLRenderPipelineState> shadow_pipe;
    id<MTLRenderPipelineState> pbr_pipe;
    id<MTLRenderPipelineState> line_pipe;
    id<MTLRenderPipelineState> hud_quad_pipe;
    id<MTLRenderPipelineState> hud_glyph_pipe;
    id<MTLDepthStencilState> depth_state;
    id<MTLDepthStencilState> depth_off;

    id<MTLTexture> shadow_tex;
    id<MTLTexture> msaa_color;
    id<MTLTexture> msaa_depth;
    id<MTLTexture> offscreen_resolve;
    id<MTLTexture> hud_atlas;

    uint32_t rt_w, rt_h;
    double logical_w, logical_h;
    double scale;
    int headless;
    int is_open;

    GpuMesh meshes[MAX_MESHES];
    int mesh_count;
    id<MTLTexture> textures[MAX_TEXTURES];
    id<MTLTexture> default_white_tex;
    id<MTLTexture> default_normal_tex;
    id<MTLBuffer> dummy_skin_buf;
    id<MTLBuffer> bones_buf;
    PbrMaterialGPU materials[MAX_MATERIALS];
    int mat_count;

    id<MTLBuffer> inst_mat_buf;
    size_t inst_mat_cap;
    id<MTLBuffer> inst_col_buf;
    size_t inst_col_cap;
    id<MTLBuffer> line_buf;
    size_t line_cap;
    id<MTLBuffer> hud_quad_buf;
    id<MTLBuffer> hud_glyph_buf;

    HudQuadGPU hud_quads[MAX_HUD_QUADS];
    int hud_quad_count;
    HudGlyphGPU hud_glyphs[MAX_HUD_GLYPHS];
    int hud_glyph_count;
    HudGlyphEntry glyph_cache[HUD_HASH_CAP];
    int atlas_x, atlas_y, atlas_row_h;

    InputEv evs[EV_CAP];
    int ev_head, ev_tail;
    InputEv last_ev;
} Arca3DMetalCtx;

static Arca3DMetalCtx *g_ctx_slots[8];

static void push_ev(Arca3DMetalCtx *c, int64_t kind, int64_t code, double x, double y) {
    int next = (c->ev_tail + 1) % EV_CAP;
    if (next == c->ev_head) return;
    c->evs[c->ev_tail] = (InputEv){ kind, code, x, y };
    c->ev_tail = next;
}

static int64_t map_macos_key(unsigned short keyCode, NSString *chars) {
    switch (keyCode) {
        case 48: return 9;  // Tab
        case 49: return 32; // Space
        case 53: return 27; // Esc
        case 56: case 60: return 16; // Shift
        default: break;
    }
    if (chars.length > 0) {
        unichar ch = [chars characterAtIndex:0];
        if (ch >= 'a' && ch <= 'z') return (int64_t)(ch - 32);
        if (ch >= 'A' && ch <= 'Z') return (int64_t)ch;
        if (ch >= '0' && ch <= '9') return (int64_t)ch;
    }
    return 0;
}

@interface Arca3DMetalView : NSView
@property (nonatomic, assign) Arca3DMetalCtx *ctx;
@end

@implementation Arca3DMetalView
- (BOOL)acceptsFirstResponder { return YES; }
- (BOOL)isFlipped { return YES; }
- (void)keyDown:(NSEvent *)e {
    if (self.ctx) push_ev(self.ctx, 2, map_macos_key(e.keyCode, e.charactersIgnoringModifiers), 0, 0);
}
- (void)keyUp:(NSEvent *)e {
    if (self.ctx) push_ev(self.ctx, 3, map_macos_key(e.keyCode, e.charactersIgnoringModifiers), 0, 0);
}
- (void)flagsChanged:(NSEvent *)e {
    if (self.ctx) {
        int down = (e.modifierFlags & NSEventModifierFlagShift) ? 1 : 0;
        push_ev(self.ctx, down ? 2 : 3, 16, 0, 0);
    }
}
- (void)mouseDown:(NSEvent *)e {
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    if (self.ctx) push_ev(self.ctx, 5, 0, p.x, p.y);
}
- (void)mouseUp:(NSEvent *)e {
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    if (self.ctx) push_ev(self.ctx, 6, 0, p.x, p.y);
}
- (void)rightMouseDown:(NSEvent *)e {
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    if (self.ctx) push_ev(self.ctx, 5, 1, p.x, p.y);
}
- (void)rightMouseUp:(NSEvent *)e {
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    if (self.ctx) push_ev(self.ctx, 6, 1, p.x, p.y);
}
- (void)mouseMoved:(NSEvent *)e {
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    if (self.ctx) push_ev(self.ctx, 4, 0, p.x, p.y);
}
- (void)mouseDragged:(NSEvent *)e {
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    if (self.ctx) push_ev(self.ctx, 4, 0, p.x, p.y);
}
- (void)rightMouseDragged:(NSEvent *)e {
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    if (self.ctx) push_ev(self.ctx, 4, 1, p.x, p.y);
}
- (void)scrollWheel:(NSEvent *)e {
    if (self.ctx) push_ev(self.ctx, 7, 0, e.scrollingDeltaX, e.scrollingDeltaY * 0.25);
}
@end

@interface Arca3DWinDelegate : NSObject <NSWindowDelegate>
@property (nonatomic, assign) Arca3DMetalCtx *ctx;
@end
@implementation Arca3DWinDelegate
- (void)windowWillClose:(NSNotification *)n {
    (void)n;
    if (self.ctx) {
        self.ctx->is_open = 0;
        push_ev(self.ctx, 1, 0, 0, 0);
    }
}
- (void)windowDidResize:(NSNotification *)n {
    (void)n;
    if (self.ctx && self.ctx->window) {
        NSRect r = [self.ctx->window.contentView bounds];
        self.ctx->logical_w = fmax(1.0, r.size.width);
        self.ctx->logical_h = fmax(1.0, r.size.height);
        self.ctx->scale = self.ctx->window.backingScaleFactor > 0 ? self.ctx->window.backingScaleFactor : 2.0;
        self.ctx->layer.contentsScale = self.ctx->scale;
        self.ctx->layer.drawableSize = CGSizeMake(self.ctx->logical_w * self.ctx->scale, self.ctx->logical_h * self.ctx->scale);
        push_ev(self.ctx, 8, 0, self.ctx->logical_w, self.ctx->logical_h);
    }
}
@end

static void ensure_render_targets(Arca3DMetalCtx *c, uint32_t pw, uint32_t ph) {
    if (pw < 1) pw = 1;
    if (ph < 1) ph = 1;
    if (c->rt_w == pw && c->rt_h == ph && c->msaa_color && c->msaa_depth) return;
    c->rt_w = pw;
    c->rt_h = ph;

    MTLTextureDescriptor *cd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:pw height:ph mipmapped:NO];
    cd.textureType = MTLTextureType2DMultisample;
    cd.sampleCount = 4;
    cd.usage = MTLTextureUsageRenderTarget;
    cd.storageMode = MTLStorageModePrivate;
    c->msaa_color = [c->device newTextureWithDescriptor:cd];

    MTLTextureDescriptor *dd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatDepth32Float width:pw height:ph mipmapped:NO];
    dd.textureType = MTLTextureType2DMultisample;
    dd.sampleCount = 4;
    dd.usage = MTLTextureUsageRenderTarget;
    dd.storageMode = MTLStorageModePrivate;
    c->msaa_depth = [c->device newTextureWithDescriptor:dd];

    if (c->headless) {
        MTLTextureDescriptor *od = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:pw height:ph mipmapped:NO];
        od.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
        od.storageMode = MTLStorageModeManaged;
        c->offscreen_resolve = [c->device newTextureWithDescriptor:od];
    }
}

static GpuMesh *find_or_alloc_mesh(Arca3DMetalCtx *c, int64_t id) {
    for (int i = 0; i < c->mesh_count; i++) {
        if (c->meshes[i].id == id) return &c->meshes[i];
    }
    if (c->mesh_count >= MAX_MESHES) return NULL;
    GpuMesh *m = &c->meshes[c->mesh_count++];
    memset(m, 0, sizeof(*m));
    m->id = id;
    return m;
}

static HudGlyphEntry *rasterize_hud_glyph(Arca3DMetalCtx *c, CTFontRef font, uint32_t cp, int sz_key) {
    uint64_t key = ((uint64_t)sz_key << 32) | (uint64_t)cp;
    uint32_t h = (uint32_t)((key ^ (key >> 17)) * 2654435761u) & (HUD_HASH_CAP - 1);
    for (int p = 0; p < HUD_HASH_CAP; p++) {
        HudGlyphEntry *e = &c->glyph_cache[(h + p) & (HUD_HASH_CAP - 1)];
        if (!e->used) {
            UniChar uch = (UniChar)cp;
            CGGlyph gid = 0;
            CTFontGetGlyphsForCharacters(font, &uch, &gid, 1);
            CGRect bb = CTFontGetBoundingRectsForGlyphs(font, kCTFontOrientationDefault, &gid, NULL, 1);
            int bw = (int)ceil(bb.size.width * 2.0) + 4;
            int bh = (int)ceil(bb.size.height * 2.0) + 4;
            if (bw < 2) bw = 2;
            if (bh < 2) bh = 2;
            if (c->atlas_x + bw + 2 >= HUD_ATLAS_W) {
                c->atlas_x = 1;
                c->atlas_y += c->atlas_row_h + 2;
                c->atlas_row_h = 0;
            }
            if (c->atlas_y + bh + 2 >= HUD_ATLAS_H) return NULL;
            uint8_t *buf = (uint8_t *)calloc((size_t)(bw * bh), 1);
            CGColorSpaceRef cs = CGColorSpaceCreateDeviceGray();
            CGContextRef cg = CGBitmapContextCreate(buf, (size_t)bw, (size_t)bh, 8, (size_t)bw, cs, kCGImageAlphaNone);
            CGContextSetAllowsAntialiasing(cg, true);
            CGContextSetGrayFillColor(cg, 1.0, 1.0);
            CGContextScaleCTM(cg, 2.0, 2.0);
            CGPoint pt = CGPointMake(-bb.origin.x + 1.0, -bb.origin.y + 1.0);
            CTFontDrawGlyphs(font, &gid, &pt, 1, cg);
            CGContextRelease(cg);
            CGColorSpaceRelease(cs);

            MTLRegion reg = MTLRegionMake2D((NSUInteger)c->atlas_x, (NSUInteger)c->atlas_y, (NSUInteger)bw, (NSUInteger)bh);
            [c->hud_atlas replaceRegion:reg mipmapLevel:0 withBytes:buf bytesPerRow:(NSUInteger)bw];
            free(buf);

            e->key = key;
            e->ax = (uint16_t)c->atlas_x;
            e->ay = (uint16_t)c->atlas_y;
            e->w = (uint16_t)bw;
            e->h = (uint16_t)bh;
            e->bx = (int16_t)floor(bb.origin.x * 2.0 - 2.0);
            e->by = (int16_t)floor(bb.origin.y * 2.0 - 2.0);
            e->used = 1;
            c->atlas_x += bw + 2;
            if (bh > c->atlas_row_h) c->atlas_row_h = bh;
            return e;
        }
        if (e->key == key) return e;
    }
    return NULL;
}

int64_t arca3d_native_available(void) {
    @autoreleasepool {
        id<MTLDevice> d = MTLCreateSystemDefaultDevice();
        return d ? 1 : 0;
    }
}

double arca3d_native_time_sec(void) {
    static mach_timebase_info_data_t tb = {0, 0};
    if (tb.denom == 0) mach_timebase_info(&tb);
    uint64_t t = mach_absolute_time();
    return (double)t * (double)tb.numer / (double)tb.denom * 1e-9;
}

int64_t arca3d_native_open(const char *title, int64_t width, int64_t height, int64_t headless) {
    @autoreleasepool {
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        if (!dev) return 0;

        int slot = -1;
        for (int i = 1; i < 8; i++) {
            if (!g_ctx_slots[i]) { slot = i; break; }
        }
        if (slot < 0) return 0;

        Arca3DMetalCtx *c = (Arca3DMetalCtx *)calloc(1, sizeof(Arca3DMetalCtx));
        c->device = dev;
        c->queue = [dev newCommandQueue];
        c->logical_w = width > 0 ? (double)width : 1280.0;
        c->logical_h = height > 0 ? (double)height : 720.0;
        c->headless = headless != 0 ? 1 : 0;
        c->scale = c->headless ? 1.0 : 2.0;
        c->is_open = 1;
        c->atlas_x = 1;
        c->atlas_y = 1;

        NSError *err = nil;
        MTLCompileOptions *opts = [MTLCompileOptions new];
        id<MTLLibrary> lib = [dev newLibraryWithSource:[NSString stringWithUTF8String:ARCA3D_MSL] options:opts error:&err];
        if (!lib) {
            fprintf(stderr, "[arca3d_native] MSL compile error: %s\n", err.localizedDescription.UTF8String);
            free(c);
            return 0;
        }

        // 1. Shadow pipeline
        MTLRenderPipelineDescriptor *sd = [MTLRenderPipelineDescriptor new];
        sd.vertexFunction = [lib newFunctionWithName:@"vs_shadow"];
        sd.fragmentFunction = nil;
        sd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
        c->shadow_pipe = [dev newRenderPipelineStateWithDescriptor:sd error:&err];

        // 2. Main 4x MSAA PBR pipeline
        MTLRenderPipelineDescriptor *pd = [MTLRenderPipelineDescriptor new];
        pd.vertexFunction = [lib newFunctionWithName:@"vs_pbr"];
        pd.fragmentFunction = [lib newFunctionWithName:@"fs_pbr"];
        pd.rasterSampleCount = 4;
        pd.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
        pd.colorAttachments[0].blendingEnabled = YES;
        pd.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        pd.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        pd.colorAttachments[0].sourceAlphaBlendFactor = MTLBlendFactorOne;
        pd.colorAttachments[0].destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        pd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
        c->pbr_pipe = [dev newRenderPipelineStateWithDescriptor:pd error:&err];

        // 3. 3D Line / Gizmo pipeline (4x MSAA)
        MTLRenderPipelineDescriptor *ld = [MTLRenderPipelineDescriptor new];
        ld.vertexFunction = [lib newFunctionWithName:@"vs_line"];
        ld.fragmentFunction = [lib newFunctionWithName:@"fs_line"];
        ld.rasterSampleCount = 4;
        ld.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
        ld.colorAttachments[0].blendingEnabled = YES;
        ld.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        ld.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        ld.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
        c->line_pipe = [dev newRenderPipelineStateWithDescriptor:ld error:&err];

        // 4. HUD Quad & Glyph pipelines (4x MSAA, depth off)
        MTLRenderPipelineDescriptor *hqd = [MTLRenderPipelineDescriptor new];
        hqd.vertexFunction = [lib newFunctionWithName:@"vs_hud_quad"];
        hqd.fragmentFunction = [lib newFunctionWithName:@"fs_hud_quad"];
        hqd.rasterSampleCount = 4;
        hqd.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
        hqd.colorAttachments[0].blendingEnabled = YES;
        hqd.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        hqd.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        hqd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
        c->hud_quad_pipe = [dev newRenderPipelineStateWithDescriptor:hqd error:&err];

        MTLRenderPipelineDescriptor *hgd = [MTLRenderPipelineDescriptor new];
        hgd.vertexFunction = [lib newFunctionWithName:@"vs_hud_glyph"];
        hgd.fragmentFunction = [lib newFunctionWithName:@"fs_hud_glyph"];
        hgd.rasterSampleCount = 4;
        hgd.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
        hgd.colorAttachments[0].blendingEnabled = YES;
        hgd.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        hgd.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        hgd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
        c->hud_glyph_pipe = [dev newRenderPipelineStateWithDescriptor:hgd error:&err];

        // Depth states
        MTLDepthStencilDescriptor *dsd = [MTLDepthStencilDescriptor new];
        dsd.depthCompareFunction = MTLCompareFunctionLessEqual;
        dsd.depthWriteEnabled = YES;
        c->depth_state = [dev newDepthStencilStateWithDescriptor:dsd];

        MTLDepthStencilDescriptor *ds_off = [MTLDepthStencilDescriptor new];
        ds_off.depthCompareFunction = MTLCompareFunctionAlways;
        ds_off.depthWriteEnabled = NO;
        c->depth_off = [dev newDepthStencilStateWithDescriptor:ds_off];

        // 2048x2048 Shadow Map texture
        MTLTextureDescriptor *shd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatDepth32Float width:SHADOW_MAP_SIZE height:SHADOW_MAP_SIZE mipmapped:NO];
        shd.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
        shd.storageMode = MTLStorageModePrivate;
        c->shadow_tex = [dev newTextureWithDescriptor:shd];

        // HUD glyph atlas R8
        MTLTextureDescriptor *ad = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatR8Unorm width:HUD_ATLAS_W height:HUD_ATLAS_H mipmapped:NO];
        ad.usage = MTLTextureUsageShaderRead;
        ad.storageMode = MTLStorageModeManaged;
        c->hud_atlas = [dev newTextureWithDescriptor:ad];

        c->hud_quad_buf = [dev newBufferWithLength:sizeof(HudQuadGPU) * MAX_HUD_QUADS options:MTLResourceStorageModeShared];
        c->hud_glyph_buf = [dev newBufferWithLength:sizeof(HudGlyphGPU) * MAX_HUD_GLYPHS options:MTLResourceStorageModeShared];

        // Default 1x1 white & flat-normal textures + dummy skin & bone palette buffers
        MTLTextureDescriptor *t1 = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:1 height:1 mipmapped:NO];
        t1.usage = MTLTextureUsageShaderRead;
        t1.storageMode = MTLStorageModeShared;
        c->default_white_tex = [dev newTextureWithDescriptor:t1];
        uint8_t white_px[4] = { 255, 255, 255, 255 };
        [c->default_white_tex replaceRegion:MTLRegionMake2D(0, 0, 1, 1) mipmapLevel:0 withBytes:white_px bytesPerRow:4];
        c->default_normal_tex = [dev newTextureWithDescriptor:t1];
        uint8_t flat_n_px[4] = { 128, 128, 255, 255 };
        [c->default_normal_tex replaceRegion:MTLRegionMake2D(0, 0, 1, 1) mipmapLevel:0 withBytes:flat_n_px bytesPerRow:4];
        float dummy_skin[8] = { 0, 0, 0, 0, 1, 0, 0, 0 };
        c->dummy_skin_buf = [dev newBufferWithBytes:dummy_skin length:sizeof(dummy_skin) options:MTLResourceStorageModeShared];
        c->bones_buf = [dev newBufferWithLength:sizeof(float) * 16 * MAX_BONES * 8 options:MTLResourceStorageModeShared];
        float *bp = (float *)c->bones_buf.contents;
        memset(bp, 0, sizeof(float) * 16 * MAX_BONES * 8);
        for (int bi = 0; bi < MAX_BONES; bi++) { bp[bi*16+0] = 1; bp[bi*16+5] = 1; bp[bi*16+10] = 1; bp[bi*16+15] = 1; }

        if (!c->headless) {
            [NSApplication sharedApplication];
            [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
            NSRect frame = NSMakeRect(120, 120, c->logical_w, c->logical_h);
            NSWindowStyleMask style = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskMiniaturizable | NSWindowStyleMaskResizable;
            c->window = [[NSWindow alloc] initWithContentRect:frame styleMask:style backing:NSBackingStoreBuffered defer:NO];
            [c->window setTitle:[NSString stringWithUTF8String:(title ? title : "Arca3D")]];
            Arca3DMetalView *view = [[Arca3DMetalView alloc] initWithFrame:frame];
            view.ctx = c;
            view.wantsLayer = YES;
            c->layer = [CAMetalLayer layer];
            c->layer.device = dev;
            c->layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
            c->layer.framebufferOnly = NO;
            c->scale = c->window.backingScaleFactor > 0 ? c->window.backingScaleFactor : 2.0;
            c->layer.contentsScale = c->scale;
            c->layer.drawableSize = CGSizeMake(c->logical_w * c->scale, c->logical_h * c->scale);
            view.layer = c->layer;
            [c->window setContentView:view];
            [c->window setAcceptsMouseMovedEvents:YES];
            Arca3DWinDelegate *del = [Arca3DWinDelegate new];
            del.ctx = c;
            [c->window setDelegate:del];
            [c->window makeKeyAndOrderFront:nil];
            [c->window makeFirstResponder:view];
            [NSApp activateIgnoringOtherApps:YES];
        }

        ensure_render_targets(c, (uint32_t)(c->logical_w * c->scale), (uint32_t)(c->logical_h * c->scale));
        g_ctx_slots[slot] = c;
        return (int64_t)slot;
    }
}

static Arca3DMetalCtx *get_ctx(int64_t h) {
    if (h <= 0 || h >= 8) return NULL;
    return g_ctx_slots[h];
}

double arca3d_native_width(int64_t h) { Arca3DMetalCtx *c = get_ctx(h); return c ? c->logical_w : 0.0; }
double arca3d_native_height(int64_t h) { Arca3DMetalCtx *c = get_ctx(h); return c ? c->logical_h : 0.0; }
int64_t arca3d_native_is_open(int64_t h) { Arca3DMetalCtx *c = get_ctx(h); return (c && c->is_open) ? 1 : 0; }

void arca3d_native_close(int64_t h) {
    @autoreleasepool {
        Arca3DMetalCtx *c = get_ctx(h);
        if (!c) return;
        c->is_open = 0;
        if (c->window) [c->window close];
        g_ctx_slots[h] = NULL;
        free(c);
    }
}

int64_t arca3d_native_poll_event(int64_t h) {
    @autoreleasepool {
        Arca3DMetalCtx *c = get_ctx(h);
        if (!c) return 0;
        if (!c->headless && c->ev_head == c->ev_tail) {
            NSEvent *ev = nil;
            while ((ev = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:[NSDate distantPast] inMode:NSDefaultRunLoopMode dequeue:YES]) != nil) {
                [NSApp sendEvent:ev];
            }
            [NSApp updateWindows];
        }
        if (c->ev_head == c->ev_tail) return 0;
        c->last_ev = c->evs[c->ev_head];
        c->ev_head = (c->ev_head + 1) % EV_CAP;
        return c->last_ev.kind;
    }
}

int64_t arca3d_native_ev_code(int64_t h) { Arca3DMetalCtx *c = get_ctx(h); return c ? c->last_ev.code : 0; }
double arca3d_native_ev_x(int64_t h) { Arca3DMetalCtx *c = get_ctx(h); return c ? c->last_ev.x : 0.0; }
double arca3d_native_ev_y(int64_t h) { Arca3DMetalCtx *c = get_ctx(h); return c ? c->last_ev.y : 0.0; }

void arca3d_native_hud_clear(int64_t h) {
    Arca3DMetalCtx *c = get_ctx(h);
    if (!c) return;
    c->hud_quad_count = 0;
    c->hud_glyph_count = 0;
}

void arca3d_native_hud_rect(int64_t h, double x, double y, double w, double hh, double radius, int64_t fill_rgba, int64_t border_rgba) {
    Arca3DMetalCtx *c = get_ctx(h);
    if (!c || c->hud_quad_count >= MAX_HUD_QUADS) return;
    HudQuadGPU *q = &c->hud_quads[c->hud_quad_count++];
    memset(q, 0, sizeof(*q));
    q->rect[0] = (float)x; q->rect[1] = (float)y; q->rect[2] = (float)w; q->rect[3] = (float)hh;
    q->radius = (float)radius;
    q->fill_rgba = (uint32_t)fill_rgba;
    q->border_rgba = (uint32_t)border_rgba;
}

void arca3d_native_hud_text(int64_t h, const char *text, double x, double y, double size, int64_t rgba) {
    @autoreleasepool {
        Arca3DMetalCtx *c = get_ctx(h);
        if (!c || !text || !*text) return;
        double sz = size > 6.0 ? size : 12.0;
        CTFontRef font = CTFontCreateUIFontForLanguage(kCTFontUIFontSystem, (CGFloat)sz, NULL);
        if (!font) return;
        CGFloat asc = CTFontGetAscent(font);
        double pen_x = x;
        double baseline_y = y + asc;
        int sz_key = (int)llround(sz * 2.0);
        for (const unsigned char *p = (const unsigned char *)text; *p; ) {
            uint32_t cp = *p++;
            if ((cp & 0xE0) == 0xC0 && p[0]) {
                cp = ((cp & 0x1F) << 6) | (p[0] & 0x3F); p += 1;
            } else if ((cp & 0xF0) == 0xE0 && p[0] && p[1]) {
                cp = ((cp & 0x0F) << 12) | ((p[0] & 0x3F) << 6) | (p[1] & 0x3F); p += 2;
            } else if ((cp & 0xF8) == 0xF0 && p[0] && p[1] && p[2]) {
                cp = ((cp & 0x07) << 18) | ((p[0] & 0x3F) << 12) | ((p[1] & 0x3F) << 6) | (p[2] & 0x3F); p += 3;
            }
            if (cp > 0xFFFF) cp = '?';
            UniChar uch = (UniChar)cp;
            CGGlyph gid = 0;
            CTFontGetGlyphsForCharacters(font, &uch, &gid, 1);
            CGSize adv = CGSizeZero;
            CTFontGetAdvancesForGlyphs(font, kCTFontOrientationDefault, &gid, &adv, 1);
            if (cp > 32 && c->hud_glyph_count < MAX_HUD_GLYPHS) {
                HudGlyphEntry *e = rasterize_hud_glyph(c, font, cp, sz_key);
                if (e) {
                    HudGlyphGPU *g = &c->hud_glyphs[c->hud_glyph_count++];
                    g->rect[0] = (float)(pen_x + (double)e->bx * 0.5);
                    g->rect[1] = (float)(baseline_y - ((double)e->by + (double)e->h) * 0.5);
                    g->rect[2] = (float)((double)e->w * 0.5);
                    g->rect[3] = (float)((double)e->h * 0.5);
                    g->uv[0] = (float)e->ax / (float)HUD_ATLAS_W;
                    g->uv[1] = (float)e->ay / (float)HUD_ATLAS_H;
                    g->uv[2] = (float)(e->ax + e->w) / (float)HUD_ATLAS_W;
                    g->uv[3] = (float)(e->ay + e->h) / (float)HUD_ATLAS_H;
                    g->rgba = (uint32_t)rgba;
                }
            }
            pen_x += adv.width;
        }
        CFRelease(font);
    }
}

int64_t arca3d_native_render_cmdbuf(int64_t h, int64_t cmd_ptr) {
    @autoreleasepool {
        Arca3DMetalCtx *c = get_ctx(h);
        if (!c || !cmd_ptr) return 0;

        const uint32_t *u32 = (const uint32_t *)(uintptr_t)cmd_ptr;
        const float *f32 = (const float *)(uintptr_t)cmd_ptr;
        if (u32[0] != ARCA3D_MAGIC || u32[1] != ARCA3D_V2) return 0;

        uint32_t cmd_count = u32[2];
        double clr[4] = { 0.04, 0.055, 0.09, 1.0 };
        FrameUniforms u;
        memset(&u, 0, sizeof(u));
        PbrDrawCmd draws[MAX_DRAWS_FRAME];
        int draw_count = 0;
        const void *line_ptr = NULL;
        uint32_t line_verts = 0;
        uint32_t active_bone_count = 0;
        uint32_t active_bone_off = 0;
        uint32_t next_bone_off = 0;

        // Parse ACD3 v2 command buffer in one zero-alloc linear pass
        uint32_t cur = 8;
        for (uint32_t i = 0; i < cmd_count; i++) {
            uint32_t op = u32[cur];
            if (op == OP_CLEAR) {
                clr[0] = f32[cur + 1]; clr[1] = f32[cur + 2]; clr[2] = f32[cur + 3]; clr[3] = f32[cur + 4];
                cur += 5;
            } else if (op == OP_SET_CAMERA) {
                memcpy(u.view_proj, &f32[cur + 1], 16 * sizeof(float));
                u.cam_pos_near[0] = f32[cur + 17];
                u.cam_pos_near[1] = f32[cur + 18];
                u.cam_pos_near[2] = f32[cur + 19];
                u.cam_pos_near[3] = f32[cur + 20];
                u.fog_col_far[3]  = f32[cur + 21];
                cur += 22;
            } else if (op == OP_SET_LIGHTS) {
                const float *lf = (const float *)ptr64_from_words(u32, cur + 1);
                if (lf) {
                    memcpy(u.sun_dir_int, &lf[0], 4 * sizeof(float));
                    memcpy(u.sun_col_fogd, &lf[4], 4 * sizeof(float));
                    memcpy(u.sky_col_pcnt, &lf[8], 4 * sizeof(float));
                    memcpy(u.gnd_col_bias, &lf[12], 4 * sizeof(float));
                    u.fog_col_far[0] = lf[16]; u.fog_col_far[1] = lf[17]; u.fog_col_far[2] = lf[18];
                    memcpy(u.light_vp, &lf[20], 16 * sizeof(float));
                    memcpy(u.points, &lf[36], 8 * sizeof(PointLightGPU));
                }
                cur += 3;
            } else if (op == OP_UPLOAD_MESH) {
                uint32_t mid = u32[cur + 1];
                const void *vptr = ptr64_from_words(u32, cur + 2);
                uint32_t vbytes = u32[cur + 4];
                const void *iptr = ptr64_from_words(u32, cur + 5);
                uint32_t icount = u32[cur + 7];
                GpuMesh *gm = find_or_alloc_mesh(c, (int64_t)mid);
                if (gm && vptr && iptr && vbytes > 0 && icount > 0) {
                    gm->vbuf = [c->device newBufferWithBytes:vptr length:vbytes options:MTLResourceStorageModeShared];
                    gm->ibuf = [c->device newBufferWithBytes:iptr length:(size_t)icount * 4 options:MTLResourceStorageModeShared];
                    gm->idx_count = icount;
                }
                cur += 8;
            } else if (op == OP_UPLOAD_TEXTURE) {
                uint32_t tid = u32[cur + 1];
                uint32_t tw = u32[cur + 2];
                uint32_t th = u32[cur + 3];
                uint32_t fmt = u32[cur + 4];
                const void *tptr = ptr64_from_words(u32, cur + 5);
                uint32_t tlen = u32[cur + 7];
                if (tid > 0 && tid < MAX_TEXTURES && tptr && tlen > 0) {
                    uint8_t *rgba_owned = NULL;
                    const uint8_t *rgba = NULL;
                    if (fmt == 0 && tw > 0 && th > 0) {
                        rgba = (const uint8_t *)tptr;
                    } else if (fmt == 1) {
                        CFDataRef data = CFDataCreateWithBytesNoCopy(NULL, (const UInt8 *)tptr, (CFIndex)tlen, kCFAllocatorNull);
                        CGImageSourceRef src = data ? CGImageSourceCreateWithData(data, NULL) : NULL;
                        CGImageRef img = src ? CGImageSourceCreateImageAtIndex(src, 0, NULL) : NULL;
                        if (img) {
                            tw = (uint32_t)CGImageGetWidth(img);
                            th = (uint32_t)CGImageGetHeight(img);
                            rgba_owned = (uint8_t *)calloc((size_t)tw * th * 4, 1);
                            CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
                            CGContextRef cg = CGBitmapContextCreate(rgba_owned, tw, th, 8, (size_t)tw * 4, cs,
                                kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big);
                            CGContextDrawImage(cg, CGRectMake(0, 0, tw, th), img);
                            CGContextRelease(cg);
                            CGColorSpaceRelease(cs);
                            CGImageRelease(img);
                            rgba = rgba_owned;
                        }
                        if (src) CFRelease(src);
                        if (data) CFRelease(data);
                    }
                    if (rgba && tw > 0 && th > 0) {
                        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:tw height:th mipmapped:YES];
                        td.usage = MTLTextureUsageShaderRead;
                        td.storageMode = MTLStorageModeShared;
                        id<MTLTexture> tex = [c->device newTextureWithDescriptor:td];
                        [tex replaceRegion:MTLRegionMake2D(0, 0, tw, th) mipmapLevel:0 withBytes:rgba bytesPerRow:(NSUInteger)tw * 4];
                        id<MTLCommandBuffer> mcb = [c->queue commandBuffer];
                        id<MTLBlitCommandEncoder> blit = [mcb blitCommandEncoder];
                        [blit generateMipmapsForTexture:tex];
                        [blit endEncoding];
                        [mcb commit];
                        [mcb waitUntilCompleted];
                        c->textures[tid] = tex;
                    }
                    if (rgba_owned) free(rgba_owned);
                }
                cur += 8;
            } else if (op == OP_UPLOAD_SKIN) {
                uint32_t mid = u32[cur + 1];
                const void *sptr = ptr64_from_words(u32, cur + 2);
                uint32_t sbytes = u32[cur + 4];
                GpuMesh *gm = find_or_alloc_mesh(c, (int64_t)mid);
                if (gm && sptr && sbytes > 0) {
                    gm->sbuf = [c->device newBufferWithBytes:sptr length:sbytes options:MTLResourceStorageModeShared];
                }
                cur += 5;
            } else if (op == OP_SET_BONES) {
                active_bone_count = u32[cur + 1];
                const void *bptr = ptr64_from_words(u32, cur + 2);
                if (active_bone_count > MAX_BONES) active_bone_count = MAX_BONES;
                if (bptr && active_bone_count > 0 && next_bone_off + active_bone_count <= MAX_BONES * 8) {
                    active_bone_off = next_bone_off;
                    memcpy((uint8_t *)c->bones_buf.contents + (size_t)active_bone_off * 64, bptr, (size_t)active_bone_count * 64);
                    next_bone_off += active_bone_count;
                }
                cur += 4;
            } else if (op == OP_UPLOAD_MATERIALS) {
                uint32_t mcnt = u32[cur + 1];
                const void *mptr = ptr64_from_words(u32, cur + 2);
                if (mptr && mcnt > 0) {
                    if (mcnt > MAX_MATERIALS) mcnt = MAX_MATERIALS;
                    memcpy(c->materials, mptr, (size_t)mcnt * sizeof(PbrMaterialGPU));
                    c->mat_count = (int)mcnt;
                }
                cur += 4;
            } else if (op == OP_DRAW_INSTANCED_PBR) {
                if (draw_count < MAX_DRAWS_FRAME) {
                    draws[draw_count++] = (PbrDrawCmd){
                        u32[cur + 1], u32[cur + 2], u32[cur + 3], u32[cur + 4],
                        ptr64_from_words(u32, cur + 5), ptr64_from_words(u32, cur + 7),
                        active_bone_count, active_bone_off
                    };
                }
                cur += 9;
            } else if (op == OP_DRAW_LINES) {
                line_verts = u32[cur + 1];
                line_ptr = ptr64_from_words(u32, cur + 2);
                cur += 4;
            } else {
                break;
            }
        }

        // Pack all instance matrices & colors into shared GPU buffers
        size_t total_inst = 0;
        for (int i = 0; i < draw_count; i++) total_inst += draws[i].inst_count;
        if (total_inst > 0) {
            size_t need_m = total_inst * 64;
            size_t need_c = total_inst * 16;
            if (!c->inst_mat_buf || need_m > c->inst_mat_cap) {
                c->inst_mat_cap = need_m < 65536 ? 65536 : need_m * 2;
                c->inst_mat_buf = [c->device newBufferWithLength:c->inst_mat_cap options:MTLResourceStorageModeShared];
            }
            if (!c->inst_col_buf || need_c > c->inst_col_cap) {
                c->inst_col_cap = need_c < 16384 ? 16384 : need_c * 2;
                c->inst_col_buf = [c->device newBufferWithLength:c->inst_col_cap options:MTLResourceStorageModeShared];
            }
            uint8_t *mp = (uint8_t *)c->inst_mat_buf.contents;
            uint8_t *cp = (uint8_t *)c->inst_col_buf.contents;
            size_t off = 0;
            for (int i = 0; i < draw_count; i++) {
                memcpy(mp + off * 64, draws[i].mats_ptr, draws[i].inst_count * 64);
                memcpy(cp + off * 16, draws[i].cols_ptr, draws[i].inst_count * 16);
                off += draws[i].inst_count;
            }
        }

        id<CAMetalDrawable> drawable = nil;
        id<MTLTexture> resolve_tex = nil;
        if (c->headless) {
            ensure_render_targets(c, (uint32_t)(c->logical_w * c->scale), (uint32_t)(c->logical_h * c->scale));
            resolve_tex = c->offscreen_resolve;
        } else {
            drawable = [c->layer nextDrawable];
            if (!drawable) return 0;
            ensure_render_targets(c, (uint32_t)drawable.texture.width, (uint32_t)drawable.texture.height);
            resolve_tex = drawable.texture;
        }

        id<MTLCommandBuffer> cb = [c->queue commandBuffer];

        // --- Pass 1: 2048x2048 Directional Shadow Map ---
        MTLRenderPassDescriptor *srp = [MTLRenderPassDescriptor renderPassDescriptor];
        srp.depthAttachment.texture = c->shadow_tex;
        srp.depthAttachment.loadAction = MTLLoadActionClear;
        srp.depthAttachment.storeAction = MTLStoreActionStore;
        srp.depthAttachment.clearDepth = 1.0;
        id<MTLRenderCommandEncoder> senc = [cb renderCommandEncoderWithDescriptor:srp];
        [senc setRenderPipelineState:c->shadow_pipe];
        [senc setDepthStencilState:c->depth_state];
        [senc setCullMode:MTLCullModeBack];
        [senc setFrontFacingWinding:MTLWindingCounterClockwise];
        [senc setDepthBias:2.0 slopeScale:2.5 clamp:0.01];
        [senc setVertexBytes:&u length:sizeof(u) atIndex:2];
        [senc setVertexBuffer:c->bones_buf offset:0 atIndex:4];
        size_t inst_off = 0;
        for (int i = 0; i < draw_count; i++) {
            if (draws[i].draw_flags & 1u) {
                GpuMesh *gm = find_or_alloc_mesh(c, (int64_t)draws[i].mesh_id);
                if (gm && gm->vbuf && gm->ibuf) {
                    uint32_t mi = draws[i].mat_id < (uint32_t)c->mat_count ? draws[i].mat_id : 0;
                    uint32_t use_skin = ((c->materials[mi].flags & (1u << 28)) && gm->sbuf && draws[i].bone_count > 0) ? 1u : 0u;
                    [senc setVertexBuffer:gm->vbuf offset:0 atIndex:0];
                    [senc setVertexBuffer:c->inst_mat_buf offset:inst_off * 64 atIndex:1];
                    [senc setVertexBuffer:(use_skin ? gm->sbuf : c->dummy_skin_buf) offset:0 atIndex:3];
                    [senc setVertexBuffer:c->bones_buf offset:(use_skin ? (NSUInteger)draws[i].bone_offset * 64 : 0) atIndex:4];
                    [senc setVertexBytes:&use_skin length:sizeof(uint32_t) atIndex:5];
                    [senc drawIndexedPrimitives:MTLPrimitiveTypeTriangle indexCount:gm->idx_count indexType:MTLIndexTypeUInt32 indexBuffer:gm->ibuf indexBufferOffset:0 instanceCount:draws[i].inst_count];
                }
            }
            inst_off += draws[i].inst_count;
        }
        [senc endEncoding];

        // --- Pass 2: Main 4x MSAA PBR + 3D Lines + Native HUD ---
        MTLRenderPassDescriptor *mrp = [MTLRenderPassDescriptor renderPassDescriptor];
        mrp.colorAttachments[0].texture = c->msaa_color;
        mrp.colorAttachments[0].resolveTexture = resolve_tex;
        mrp.colorAttachments[0].loadAction = MTLLoadActionClear;
        mrp.colorAttachments[0].storeAction = MTLStoreActionMultisampleResolve;
        mrp.colorAttachments[0].clearColor = MTLClearColorMake(clr[0], clr[1], clr[2], clr[3]);
        mrp.depthAttachment.texture = c->msaa_depth;
        mrp.depthAttachment.loadAction = MTLLoadActionClear;
        mrp.depthAttachment.storeAction = MTLStoreActionDontCare;
        mrp.depthAttachment.clearDepth = 1.0;

        id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:mrp];
        [enc setRenderPipelineState:c->pbr_pipe];
        [enc setDepthStencilState:c->depth_state];
        [enc setFrontFacingWinding:MTLWindingCounterClockwise];
        [enc setVertexBytes:&u length:sizeof(u) atIndex:3];
        [enc setVertexBuffer:c->bones_buf offset:0 atIndex:5];
        [enc setFragmentBytes:&u length:sizeof(u) atIndex:0];
        [enc setFragmentTexture:c->shadow_tex atIndex:0];

        inst_off = 0;
        for (int i = 0; i < draw_count; i++) {
            GpuMesh *gm = find_or_alloc_mesh(c, (int64_t)draws[i].mesh_id);
            if (gm && gm->vbuf && gm->ibuf) {
                uint32_t mi = draws[i].mat_id < (uint32_t)c->mat_count ? draws[i].mat_id : 0;
                PbrMaterialGPU mat = c->materials[mi];
                uint32_t use_skin = ((mat.flags & (1u << 28)) && gm->sbuf && draws[i].bone_count > 0) ? 1u : 0u;
                uint32_t atid = (mat.flags >> 12u) & 255u;
                uint32_t ntid = (mat.flags >> 20u) & 255u;
                id<MTLTexture> atex = (atid > 0 && atid < MAX_TEXTURES && c->textures[atid]) ? c->textures[atid] : c->default_white_tex;
                id<MTLTexture> ntex = (ntid > 0 && ntid < MAX_TEXTURES && c->textures[ntid]) ? c->textures[ntid] : c->default_normal_tex;
                [enc setCullMode:(mat.flags & 1u) ? MTLCullModeNone : MTLCullModeBack];
                [enc setTriangleFillMode:(draws[i].draw_flags & 2u) ? MTLTriangleFillModeLines : MTLTriangleFillModeFill];
                [enc setVertexBuffer:gm->vbuf offset:0 atIndex:0];
                [enc setVertexBuffer:c->inst_mat_buf offset:inst_off * 64 atIndex:1];
                [enc setVertexBuffer:c->inst_col_buf offset:inst_off * 16 atIndex:2];
                [enc setVertexBuffer:(use_skin ? gm->sbuf : c->dummy_skin_buf) offset:0 atIndex:4];
                [enc setVertexBuffer:c->bones_buf offset:(use_skin ? (NSUInteger)draws[i].bone_offset * 64 : 0) atIndex:5];
                [enc setVertexBytes:&use_skin length:sizeof(uint32_t) atIndex:6];
                [enc setFragmentBytes:&mat length:sizeof(mat) atIndex:1];
                [enc setFragmentTexture:atex atIndex:1];
                [enc setFragmentTexture:ntex atIndex:2];
                [enc drawIndexedPrimitives:MTLPrimitiveTypeTriangle indexCount:gm->idx_count indexType:MTLIndexTypeUInt32 indexBuffer:gm->ibuf indexBufferOffset:0 instanceCount:draws[i].inst_count];
            }
            inst_off += draws[i].inst_count;
        }
        [enc setTriangleFillMode:MTLTriangleFillModeFill];

        // 3D Lines / Gizmos
        if (line_verts > 0 && line_ptr) {
            size_t lbytes = (size_t)line_verts * 16;
            if (!c->line_buf || lbytes > c->line_cap) {
                c->line_cap = lbytes < 16384 ? 16384 : lbytes * 2;
                c->line_buf = [c->device newBufferWithLength:c->line_cap options:MTLResourceStorageModeShared];
            }
            memcpy(c->line_buf.contents, line_ptr, lbytes);
            [enc setRenderPipelineState:c->line_pipe];
            [enc setDepthStencilState:c->depth_state];
            [enc setCullMode:MTLCullModeNone];
            [enc setVertexBuffer:c->line_buf offset:0 atIndex:0];
            [enc setVertexBytes:&u length:sizeof(u) atIndex:1];
            [enc drawPrimitives:MTLPrimitiveTypeLine vertexStart:0 vertexCount:line_verts];
        }

        // Native 2D HUD Overlay
        float vp2[2] = { (float)c->logical_w, (float)c->logical_h };
        if (c->hud_quad_count > 0) {
            memcpy(c->hud_quad_buf.contents, c->hud_quads, (size_t)c->hud_quad_count * sizeof(HudQuadGPU));
            [enc setRenderPipelineState:c->hud_quad_pipe];
            [enc setDepthStencilState:c->depth_off];
            [enc setCullMode:MTLCullModeNone];
            [enc setVertexBuffer:c->hud_quad_buf offset:0 atIndex:0];
            [enc setVertexBytes:vp2 length:sizeof(vp2) atIndex:1];
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:(NSUInteger)c->hud_quad_count];
        }
        if (c->hud_glyph_count > 0) {
            memcpy(c->hud_glyph_buf.contents, c->hud_glyphs, (size_t)c->hud_glyph_count * sizeof(HudGlyphGPU));
            [enc setRenderPipelineState:c->hud_glyph_pipe];
            [enc setDepthStencilState:c->depth_off];
            [enc setCullMode:MTLCullModeNone];
            [enc setVertexBuffer:c->hud_glyph_buf offset:0 atIndex:0];
            [enc setVertexBytes:vp2 length:sizeof(vp2) atIndex:1];
            [enc setFragmentTexture:c->hud_atlas atIndex:0];
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:(NSUInteger)c->hud_glyph_count];
        }

        [enc endEncoding];

        if (c->headless) {
            id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
            [blit synchronizeResource:c->offscreen_resolve];
            [blit endEncoding];
            [cb commit];
            [cb waitUntilCompleted];
        } else {
            [cb presentDrawable:drawable];
            [cb commit];
        }
        return 1;
    }
}

int64_t arca3d_native_save_png(int64_t h, const char *path) {
    @autoreleasepool {
        Arca3DMetalCtx *c = get_ctx(h);
        if (!c || !path) return 0;
        id<MTLTexture> tex = c->headless ? c->offscreen_resolve : nil;
        if (!tex) return 0;
        NSUInteger w = tex.width, hh = tex.height;
        size_t bpr = w * 4;
        uint8_t *bgra = (uint8_t *)malloc(bpr * hh);
        if (!bgra) return 0;
        [tex getBytes:bgra bytesPerRow:bpr fromRegion:MTLRegionMake2D(0, 0, w, hh) mipmapLevel:0];
        // Convert BGRA -> RGBA for PNG
        for (size_t i = 0; i < w * hh * 4; i += 4) {
            uint8_t b = bgra[i];
            bgra[i] = bgra[i + 2];
            bgra[i + 2] = b;
            bgra[i + 3] = 255;
        }
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        CGContextRef cg = CGBitmapContextCreate(bgra, w, hh, 8, bpr, cs, kCGImageAlphaPremultipliedLast);
        CGImageRef img = CGBitmapContextCreateImage(cg);
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
        CGImageDestinationRef dst = CGImageDestinationCreateWithURL((__bridge CFURLRef)url, CFSTR("public.png"), 1, NULL);
        int ok = 0;
        if (dst && img) {
            CGImageDestinationAddImage(dst, img, NULL);
            ok = CGImageDestinationFinalize(dst) ? 1 : 0;
        }
        if (dst) CFRelease(dst);
        if (img) CGImageRelease(img);
        CGContextRelease(cg);
        CGColorSpaceRelease(cs);
        free(bgra);
        return ok;
    }
}

int64_t arca3d_native_write_file_bytes(const char *path, int64_t ptr, int64_t len) {
    if (!path || !ptr || len <= 0) return 0;
    FILE *f = fopen(path, "wb");
    if (!f) return 0;
    size_t written = fwrite((const void *)(uintptr_t)ptr, 1, (size_t)len, f);
    fclose(f);
    return (int64_t)written == len ? 1 : 0;
}
