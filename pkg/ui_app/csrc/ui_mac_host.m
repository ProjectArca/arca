// Real macOS Cocoa + Metal native GPU host bridge for Arca `pkg/ui_app`.
#import <Cocoa/Cocoa.h>
#import <Metal/Metal.h>
#import <QuartzCore/CAMetalLayer.h>
#include "ui_host_abi.h"
#include <stdlib.h>

#define ARCA_MAX_QUADS 4096

static const char *ARCA_QUAD_MSL =
"#include <metal_stdlib>\n"
"using namespace metal;\n"
"struct Quad { float4 rect; float radius; uint rgba; };\n"
"struct VSOut { float4 pos [[position]]; float2 local; float2 size; float radius; float4 color; };\n"
"vertex VSOut vs_quad(uint vid [[vertex_id]], uint iid [[instance_id]],\n"
"                     constant Quad *quads [[buffer(0)]], constant float2 &viewport [[buffer(1)]]) {\n"
"    const float2 corners[6] = { {0,0}, {1,0}, {0,1}, {1,0}, {1,1}, {0,1} };\n"
"    Quad q = quads[iid];\n"
"    float2 uv = corners[vid];\n"
"    float2 px = q.rect.xy + uv * q.rect.zw;\n"
"    float2 ndc = float2((px.x / viewport.x) * 2.0 - 1.0, 1.0 - (px.y / viewport.y) * 2.0);\n"
"    VSOut out;\n"
"    out.pos = float4(ndc, 0.0, 1.0);\n"
"    out.local = uv * q.rect.zw;\n"
"    out.size = q.rect.zw;\n"
"    out.radius = q.radius;\n"
"    out.color = float4(((q.rgba >> 24) & 255) / 255.0, ((q.rgba >> 16) & 255) / 255.0,\n"
"                       ((q.rgba >> 8) & 255) / 255.0, (q.rgba & 255) / 255.0);\n"
"    return out;\n"
"}\n"
"fragment float4 fs_quad(VSOut in [[stage_in]]) {\n"
"    float2 half_sz = in.size * 0.5;\n"
"    float2 p = abs(in.local - half_sz) - (half_sz - in.radius);\n"
"    float d = length(max(p, 0.0)) + min(max(p.x, p.y), 0.0) - in.radius;\n"
"    float alpha = 1.0 - smoothstep(-0.75, 0.75, d);\n"
"    return float4(in.color.rgb, in.color.a * alpha);\n"
"}\n";

typedef struct {
    NSWindow *window;
    CAMetalLayer *layer;
    id<MTLDevice> device;
    id<MTLCommandQueue> queue;
    id<MTLRenderPipelineState> pipeline;
    ArcaQuad quads[ARCA_MAX_QUADS];
    uint32_t quad_count;
    uint32_t clear_rgba;
    float width;
    float height;
    int closed;
} ArcaMacHost;

int64_t arca_ui_open(const char *title, int64_t width, int64_t height) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];

        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device) return 0;

        ArcaMacHost *host = (ArcaMacHost *)calloc(1, sizeof(ArcaMacHost));
        host->device = device;
        host->queue = [device newCommandQueue];
        host->width = (float)width;
        host->height = (float)height;

        NSError *err = nil;
        NSString *src = [NSString stringWithUTF8String:ARCA_QUAD_MSL];
        id<MTLLibrary> lib = [device newLibraryWithSource:src options:nil error:&err];
        if (!lib) { free(host); return 0; }

        MTLRenderPipelineDescriptor *desc = [[MTLRenderPipelineDescriptor alloc] init];
        desc.vertexFunction = [lib newFunctionWithName:@"vs_quad"];
        desc.fragmentFunction = [lib newFunctionWithName:@"fs_quad"];
        desc.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
        desc.colorAttachments[0].blendingEnabled = YES;
        desc.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        desc.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        host->pipeline = [device newRenderPipelineStateWithDescriptor:desc error:&err];
        if (!host->pipeline) { free(host); return 0; }

        NSRect frame = NSMakeRect(0, 0, (CGFloat)width, (CGFloat)height);
        NSWindowStyleMask style = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskResizable;
        host->window = [[NSWindow alloc] initWithContentRect:frame styleMask:style backing:NSBackingStoreBuffered defer:NO];
        [host->window setTitle:[NSString stringWithUTF8String:(title ? title : "Arca App")]];
        [host->window center];

        host->layer = [CAMetalLayer layer];
        host->layer.device = device;
        host->layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
        host->layer.frame = frame;
        host->window.contentView.wantsLayer = YES;
        host->window.contentView.layer = host->layer;

        [host->window makeKeyAndOrderFront:nil];
        [NSApp activateIgnoringOtherApps:YES];
        return (int64_t)(intptr_t)host;
    }
}

int64_t arca_ui_begin_frame(int64_t handle, uint32_t clear_rgba) {
    ArcaMacHost *host = (ArcaMacHost *)(intptr_t)handle;
    if (!host) return 0;
    host->quad_count = 0;
    host->clear_rgba = clear_rgba;
    return 1;
}

int64_t arca_ui_push_quad(int64_t handle, float x, float y, float w, float h, float radius, uint32_t rgba) {
    ArcaMacHost *host = (ArcaMacHost *)(intptr_t)handle;
    if (!host || host->quad_count >= ARCA_MAX_QUADS) return 0;
    ArcaQuad *q = &host->quads[host->quad_count++];
    q->x = x; q->y = y; q->w = w; q->h = h; q->radius = radius; q->rgba = rgba;
    return 1;
}

int64_t arca_ui_end_frame(int64_t handle) {
    ArcaMacHost *host = (ArcaMacHost *)(intptr_t)handle;
    if (!host) return 0;
    @autoreleasepool {
        id<CAMetalDrawable> drawable = [host->layer nextDrawable];
        if (!drawable) return 0;
        id<MTLCommandBuffer> cmd = [host->queue commandBuffer];
        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
        pass.colorAttachments[0].texture = drawable.texture;
        pass.colorAttachments[0].loadAction = MTLLoadActionClear;
        pass.colorAttachments[0].storeAction = MTLStoreActionStore;
        uint32_t c = host->clear_rgba;
        pass.colorAttachments[0].clearColor = MTLClearColorMake(
            ((c >> 24) & 255) / 255.0, ((c >> 16) & 255) / 255.0,
            ((c >> 8) & 255) / 255.0, (c & 255) / 255.0
        );
        id<MTLRenderCommandEncoder> enc = [cmd renderCommandEncoderWithDescriptor:pass];
        if (host->quad_count > 0) {
            [enc setRenderPipelineState:host->pipeline];
            float vp[2] = { host->width, host->height };
            [enc setVertexBytes:host->quads length:host->quad_count * sizeof(ArcaQuad) atIndex:0];
            [enc setVertexBytes:vp length:sizeof(vp) atIndex:1];
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:host->quad_count];
        }
        [enc endEncoding];
        [cmd presentDrawable:drawable];
        [cmd commit];
        return 1;
    }
}

int64_t arca_ui_poll_event(int64_t handle) {
    ArcaMacHost *host = (ArcaMacHost *)(intptr_t)handle;
    if (!host || host->closed) return 1; // 1 = close
    @autoreleasepool {
        NSEvent *ev = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:[NSDate distantPast] inMode:NSDefaultRunLoopMode dequeue:YES];
        if (ev) {
            [NSApp sendEvent:ev];
            if (ev.type == NSEventTypeLeftMouseDown) return 2;
            if (ev.type == NSEventTypeKeyDown) return 3;
        }
        if (![host->window isVisible]) {
            host->closed = 1;
            return 1;
        }
        return 0;
    }
}

void arca_ui_close(int64_t handle) {
    ArcaMacHost *host = (ArcaMacHost *)(intptr_t)handle;
    if (!host) return;
    @autoreleasepool {
        [host->window close];
        free(host);
    }
}
