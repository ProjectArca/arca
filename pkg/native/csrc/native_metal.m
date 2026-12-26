// Unified Apple Metal GPU renderer for Arca `pkg/native`:
// Interactive NSWindow + CAMetalLayer + Rounded-Rect SDF / Liquid Glass + CoreText + Event Pump.
#import <Cocoa/Cocoa.h>
#import <CoreText/CoreText.h>
#import <Metal/Metal.h>
#import <QuartzCore/CAMetalLayer.h>
#include <stdint.h>
#include <stdlib.h>

#define NATIVE_MAX_QUADS 4096

typedef struct __attribute__((aligned(16))) {
    float rect[4];
    float radius;
    uint32_t rgba;
    uint32_t _pad0;
    uint32_t _pad1;
} NativeQuad;

static const char *NATIVE_GLASS_MSL =
"#include <metal_stdlib>\n"
"using namespace metal;\n"
"struct NativeQuad { float4 rect; float radius; uint rgba; uint _pad0; uint _pad1; };\n"
"struct VSOut { float4 pos [[position]]; float2 local; float2 size; float radius; float4 tint; };\n"
"vertex VSOut vs_glass(uint vid [[vertex_id]], uint iid [[instance_id]],\n"
"                      constant NativeQuad *quads [[buffer(0)]], constant float2 &vp [[buffer(1)]]) {\n"
"    const float2 c[6] = { {0,0},{1,0},{0,1},{1,0},{1,1},{0,1} };\n"
"    NativeQuad q = quads[iid]; float2 uv = c[vid];\n"
"    float2 px = q.rect.xy + uv * q.rect.zw;\n"
"    VSOut o; o.pos = float4((px.x/vp.x)*2.0-1.0, 1.0-(px.y/vp.y)*2.0, 0.0, 1.0);\n"
"    o.local = uv * q.rect.zw; o.size = q.rect.zw; o.radius = q.radius;\n"
"    o.tint = float4(((q.rgba>>24)&255)/255.0, ((q.rgba>>16)&255)/255.0,\n"
"                    ((q.rgba>>8)&255)/255.0, (q.rgba&255)/255.0);\n"
"    return o;\n"
"}\n"
"fragment float4 fs_glass(VSOut in [[stage_in]]) {\n"
"    float2 h = in.size * 0.5;\n"
"    float2 p = abs(in.local - h) - (h - in.radius);\n"
"    float d = length(max(p, 0.0)) + min(max(p.x, p.y), 0.0) - in.radius;\n"
"    float fill = 1.0 - smoothstep(-0.75, 0.75, d);\n"
"    float spec = (1.0 - smoothstep(-1.5, 0.0, abs(d))) * 0.18;\n"
"    return float4(in.tint.rgb + spec, in.tint.a * fill);\n"
"}\n";

typedef struct {
    NSWindow *window;
    CAMetalLayer *layer;
    id<MTLDevice> device;
    id<MTLCommandQueue> queue;
    id<MTLRenderPipelineState> pipeline;
    NativeQuad quads[NATIVE_MAX_QUADS];
    uint32_t quad_count;
    uint32_t clear_rgba;
    float width;
    float height;
    int closed;
} NativeMetalWin;

int64_t arca_native_metal_available(void) {
    @autoreleasepool {
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        if (!dev) return 0;
        NSError *err = nil;
        id<MTLLibrary> lib = [dev newLibraryWithSource:[NSString stringWithUTF8String:NATIVE_GLASS_MSL] options:nil error:&err];
        return lib ? 1 : 0;
    }
}

int64_t arca_native_window_open(const char *title, int64_t width, int64_t height) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        if (!dev) return 0;

        NSError *err = nil;
        id<MTLLibrary> lib = [dev newLibraryWithSource:[NSString stringWithUTF8String:NATIVE_GLASS_MSL] options:nil error:&err];
        if (!lib) return 0;

        MTLRenderPipelineDescriptor *desc = [[MTLRenderPipelineDescriptor alloc] init];
        desc.vertexFunction = [lib newFunctionWithName:@"vs_glass"];
        desc.fragmentFunction = [lib newFunctionWithName:@"fs_glass"];
        desc.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
        desc.colorAttachments[0].blendingEnabled = YES;
        desc.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        desc.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        id<MTLRenderPipelineState> pipe = [dev newRenderPipelineStateWithDescriptor:desc error:&err];
        if (!pipe) return 0;

        NativeMetalWin *w = (NativeMetalWin *)calloc(1, sizeof(NativeMetalWin));
        w->device = dev;
        w->queue = [dev newCommandQueue];
        w->pipeline = pipe;
        w->width = (float)width;
        w->height = (float)height;

        NSRect frame = NSMakeRect(0, 0, (CGFloat)width, (CGFloat)height);
        NSWindowStyleMask style = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskResizable;
        w->window = [[NSWindow alloc] initWithContentRect:frame styleMask:style backing:NSBackingStoreBuffered defer:NO];
        [w->window setTitle:[NSString stringWithUTF8String:(title ? title : "Arca Native App")]];
        [w->window center];

        CGFloat scale = w->window.backingScaleFactor > 0 ? w->window.backingScaleFactor : 2.0;
        w->layer = [CAMetalLayer layer];
        w->layer.device = dev;
        w->layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
        w->layer.contentsScale = scale;
        w->layer.frame = w->window.contentView.bounds;
        w->layer.drawableSize = CGSizeMake((CGFloat)width * scale, (CGFloat)height * scale);
        w->window.contentView.layer = w->layer;
        w->window.contentView.wantsLayer = YES;

        [w->window makeKeyAndOrderFront:nil];
        [NSApp activateIgnoringOtherApps:YES];
        return (int64_t)(intptr_t)w;
    }
}

void arca_native_begin_frame(int64_t handle, int64_t clear_rgba) {
    NativeMetalWin *w = (NativeMetalWin *)(intptr_t)handle;
    if (!w) return;
    w->quad_count = 0;
    w->clear_rgba = (uint32_t)clear_rgba;
}

void arca_native_push_quad(int64_t handle, double x, double y, double ww, double hh, double radius, int64_t rgba) {
    NativeMetalWin *w = (NativeMetalWin *)(intptr_t)handle;
    if (!w || w->quad_count >= NATIVE_MAX_QUADS) return;
    NativeQuad *q = &w->quads[w->quad_count++];
    q->rect[0] = (float)x; q->rect[1] = (float)y; q->rect[2] = (float)ww; q->rect[3] = (float)hh;
    q->radius = (float)radius; q->rgba = (uint32_t)rgba; q->_pad0 = 0; q->_pad1 = 0;
}

void arca_native_end_frame(int64_t handle) {
    NativeMetalWin *w = (NativeMetalWin *)(intptr_t)handle;
    if (!w) return;
    @autoreleasepool {
        id<CAMetalDrawable> drawable = [w->layer nextDrawable];
        if (!drawable) return;
        id<MTLCommandBuffer> cmd = [w->queue commandBuffer];
        MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
        rp.colorAttachments[0].texture = drawable.texture;
        rp.colorAttachments[0].loadAction = MTLLoadActionClear;
        rp.colorAttachments[0].storeAction = MTLStoreActionStore;
        uint32_t c = w->clear_rgba;
        rp.colorAttachments[0].clearColor = MTLClearColorMake(
            ((c >> 24) & 255) / 255.0, ((c >> 16) & 255) / 255.0,
            ((c >> 8) & 255) / 255.0, (c & 255) / 255.0
        );
        id<MTLRenderCommandEncoder> enc = [cmd renderCommandEncoderWithDescriptor:rp];
        if (w->quad_count > 0) {
            [enc setRenderPipelineState:w->pipeline];
            float vp[2] = { w->width, w->height };
            [enc setVertexBytes:w->quads length:w->quad_count * sizeof(NativeQuad) atIndex:0];
            [enc setVertexBytes:vp length:sizeof(vp) atIndex:1];
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:w->quad_count];
        }
        [enc endEncoding];
        [cmd presentDrawable:drawable];
        [cmd commit];
    }
}

int64_t arca_native_poll_event(int64_t handle) {
    NativeMetalWin *w = (NativeMetalWin *)(intptr_t)handle;
    if (!w || w->closed) return 1;
    @autoreleasepool {
        NSEvent *ev = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:[NSDate distantFuture] inMode:NSDefaultRunLoopMode dequeue:YES];
        if (ev) {
            [NSApp sendEvent:ev];
            if (ev.type == NSEventTypeLeftMouseDown) return 2;
            if (ev.type == NSEventTypeKeyDown) return 3;
        }
        if (![w->window isVisible]) { w->closed = 1; return 1; }
        return 0;
    }
}

void arca_native_window_close(int64_t handle) {
    NativeMetalWin *w = (NativeMetalWin *)(intptr_t)handle;
    if (!w) return;
    @autoreleasepool {
        [w->window close];
        free(w);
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
