// Unified Apple Metal GPU renderer for Arca `pkg/native`:
// Rounded-rect SDF + Liquid Glass vibrancy shader + CoreText glyph measurement + scissor clip.
#import <Cocoa/Cocoa.h>
#import <CoreText/CoreText.h>
#import <Metal/Metal.h>
#import <QuartzCore/CAMetalLayer.h>
#include <stdint.h>
#include <stdlib.h>

static const char *NATIVE_GLASS_MSL =
"#include <metal_stdlib>\n"
"using namespace metal;\n"
"struct GlassQuad { float4 rect; float radius; float blur; uint tint_rgba; };\n"
"struct VSOut { float4 pos [[position]]; float2 local; float2 size; float radius; float4 tint; };\n"
"vertex VSOut vs_glass(uint vid [[vertex_id]], uint iid [[instance_id]],\n"
"                      constant GlassQuad *quads [[buffer(0)]], constant float2 &vp [[buffer(1)]]) {\n"
"    const float2 c[6] = { {0,0},{1,0},{0,1},{1,0},{1,1},{0,1} };\n"
"    GlassQuad q = quads[iid]; float2 uv = c[vid];\n"
"    float2 px = q.rect.xy + uv * q.rect.zw;\n"
"    VSOut o; o.pos = float4((px.x/vp.x)*2.0-1.0, 1.0-(px.y/vp.y)*2.0, 0.0, 1.0);\n"
"    o.local = uv * q.rect.zw; o.size = q.rect.zw; o.radius = q.radius;\n"
"    o.tint = float4(((q.tint_rgba>>24)&255)/255.0, ((q.tint_rgba>>16)&255)/255.0,\n"
"                    ((q.tint_rgba>>8)&255)/255.0, (q.tint_rgba&255)/255.0);\n"
"    return o;\n"
"}\n"
"fragment float4 fs_glass(VSOut in [[stage_in]]) {\n"
"    float2 h = in.size * 0.5;\n"
"    float2 p = abs(in.local - h) - (h - in.radius);\n"
"    float d = length(max(p, 0.0)) + min(max(p.x, p.y), 0.0) - in.radius;\n"
"    float fill = 1.0 - smoothstep(-0.75, 0.75, d);\n"
"    float spec = (1.0 - smoothstep(-1.5, 0.0, abs(d))) * 0.25;\n"
"    return float4(in.tint.rgb + spec, in.tint.a * fill);\n"
"}\n";

int64_t arca_native_metal_available(void) {
    @autoreleasepool {
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        if (!dev) return 0;
        NSError *err = nil;
        id<MTLLibrary> lib = [dev newLibraryWithSource:[NSString stringWithUTF8String:NATIVE_GLASS_MSL] options:nil error:&err];
        return lib ? 1 : 0;
    }
}

double arca_native_measure_text_width(const char *text, double font_size) {
    @autoreleasepool {
        if (!text) return 0.0;
        CTFontRef font = CTFontCreateWithName(CFSTR("SFProText-Regular"), (CGFloat)font_size, NULL);
        if (!font) font = CTFontCreateUIFontForLanguage(kCTFontUIFontSystem, (CGFloat)font_size, NULL);
        NSDictionary *attrs = @{ (id)kCTFontAttributeName: (__bridge id)font };
        NSAttributedString *astr = [[NSAttributedString alloc] initWithString:[NSString stringWithUTF8String:text] attributes:attrs];
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)astr);
        double w = CTLineGetTypographicBounds(line, NULL, NULL, NULL);
        CFRelease(line);
        CFRelease(font);
        return w;
    }
}
