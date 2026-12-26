// Thin Apple Metal GPU driver for Arca & Blood GPUI benchmarks.
// Zero frame/layout/animation loops here — all frame logic runs in Arca / Blood.

#import <Cocoa/Cocoa.h>
#import <Metal/Metal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

typedef struct {
    float rect[4];
    float radius;
    uint32_t rgba;
} BenchQuad;

static const char *GPUI_BENCH_MSL =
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
    id<MTLDevice> device;
    id<MTLCommandQueue> queue;
    id<MTLRenderPipelineState> pipeline;
    id<MTLTexture> target;
    id<MTLBuffer> quadBuf;
    BenchQuad *quads;
    int64_t max_quads;
    int64_t quad_count;
    float viewport[2];
} MetalCtx;

int64_t arca_metal_now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000LL + (int64_t)ts.tv_nsec;
}

int64_t arca_metal_init(int64_t width, int64_t height, int64_t max_quads) {
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device) return 0;
        printf("[gpui-bench] Metal GPU Device : %s\n", [[device name] UTF8String]);
        fflush(stdout);

        NSError *err = nil;
        id<MTLLibrary> lib = [device newLibraryWithSource:[NSString stringWithUTF8String:GPUI_BENCH_MSL]
                                                  options:nil error:&err];
        if (!lib) return 0;

        MTLRenderPipelineDescriptor *pdesc = [[MTLRenderPipelineDescriptor alloc] init];
        pdesc.vertexFunction = [lib newFunctionWithName:@"vs_quad"];
        pdesc.fragmentFunction = [lib newFunctionWithName:@"fs_quad"];
        pdesc.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
        pdesc.colorAttachments[0].blendingEnabled = YES;
        pdesc.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        pdesc.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;

        id<MTLRenderPipelineState> pipeline = [device newRenderPipelineStateWithDescriptor:pdesc error:&err];
        if (!pipeline) return 0;

        MTLTextureDescriptor *tdesc = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm
                                                                                         width:(NSUInteger)width
                                                                                        height:(NSUInteger)height
                                                                                     mipmapped:NO];
        tdesc.usage = MTLTextureUsageRenderTarget;
        tdesc.storageMode = MTLStorageModePrivate;

        MetalCtx *ctx = (MetalCtx *)calloc(1, sizeof(MetalCtx));
        ctx->device = device;
        ctx->queue = [device newCommandQueue];
        ctx->pipeline = pipeline;
        ctx->target = [device newTextureWithDescriptor:tdesc];
        ctx->quadBuf = [device newBufferWithLength:(NSUInteger)max_quads * sizeof(BenchQuad)
                                           options:MTLResourceStorageModeShared];
        ctx->quads = (BenchQuad *)[ctx->quadBuf contents];
        ctx->max_quads = max_quads;
        ctx->viewport[0] = (float)width;
        ctx->viewport[1] = (float)height;
        return (int64_t)(intptr_t)ctx;
    }
}

void arca_metal_begin_frame(int64_t handle) {
    MetalCtx *ctx = (MetalCtx *)(intptr_t)handle;
    if (ctx) ctx->quad_count = 0;
}

void arca_metal_push_quad(int64_t handle, double x, double y, double w, double h, double radius, int64_t rgba) {
    MetalCtx *ctx = (MetalCtx *)(intptr_t)handle;
    if (!ctx || ctx->quad_count >= ctx->max_quads) return;
    BenchQuad *q = &ctx->quads[ctx->quad_count++];
    q->rect[0] = (float)x;
    q->rect[1] = (float)y;
    q->rect[2] = (float)w;
    q->rect[3] = (float)h;
    q->radius = (float)radius;
    q->rgba = (uint32_t)rgba;
}

void arca_metal_end_frame(int64_t handle) {
    MetalCtx *ctx = (MetalCtx *)(intptr_t)handle;
    if (!ctx) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = [ctx->queue commandBuffer];
        MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
        rp.colorAttachments[0].texture = ctx->target;
        rp.colorAttachments[0].loadAction = MTLLoadActionClear;
        rp.colorAttachments[0].storeAction = MTLStoreActionStore;
        rp.colorAttachments[0].clearColor = MTLClearColorMake(0.06, 0.07, 0.09, 1.0);
        id<MTLRenderCommandEncoder> enc = [cmd renderCommandEncoderWithDescriptor:rp];
        if (ctx->quad_count > 0) {
            [enc setRenderPipelineState:ctx->pipeline];
            [enc setVertexBuffer:ctx->quadBuf offset:0 atIndex:0];
            [enc setVertexBytes:ctx->viewport length:sizeof(ctx->viewport) atIndex:1];
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:(NSUInteger)ctx->quad_count];
        }
        [enc endEncoding];
        [cmd commit];
        [cmd waitUntilCompleted];
    }
}
