// Real Apple Metal GPU Production Benchmark for Arca Native GPUI.
// Renders 1,024 animated rounded-rectangle SDF UI quads per frame at 1920x1080 on real Metal hardware
// with full GPU synchronization (`waitUntilCompleted`) to measure true GPU frame time & FPS.

#import <Cocoa/Cocoa.h>
#import <Metal/Metal.h>
#import <QuartzCore/CAMetalLayer.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

typedef struct {
    float rect[4]; // x, y, w, h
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

static double now_sec(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec + (double)ts.tv_nsec * 1e-9;
}

int64_t arca_gpui_run_metal_bench(int64_t frames, int64_t quads_per_frame, int64_t width, int64_t height) {
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device) {
            fprintf(stderr, "[gpui-bench] Error: no Metal GPU device available.\n");
            return -1;
        }
        printf("[gpui-bench] Metal GPU Device : %s\n", [[device name] UTF8String]);
        printf("[gpui-bench] Resolution       : %lldx%lld (BGRA8Unorm)\n", width, height);
        printf("[gpui-bench] Workload         : %lld frames x %lld SDF rounded-rect quads\n", frames, quads_per_frame);

        NSError *err = nil;
        id<MTLLibrary> lib = [device newLibraryWithSource:[NSString stringWithUTF8String:GPUI_BENCH_MSL]
                                                  options:nil
                                                    error:&err];
        if (!lib) {
            fprintf(stderr, "[gpui-bench] MSL compile error: %s\n", [[err localizedDescription] UTF8String]);
            return -2;
        }

        MTLRenderPipelineDescriptor *pdesc = [[MTLRenderPipelineDescriptor alloc] init];
        pdesc.vertexFunction = [lib newFunctionWithName:@"vs_quad"];
        pdesc.fragmentFunction = [lib newFunctionWithName:@"fs_quad"];
        pdesc.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
        pdesc.colorAttachments[0].blendingEnabled = YES;
        pdesc.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        pdesc.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;

        id<MTLRenderPipelineState> pipeline = [device newRenderPipelineStateWithDescriptor:pdesc error:&err];
        if (!pipeline) {
            fprintf(stderr, "[gpui-bench] Pipeline error: %s\n", [[err localizedDescription] UTF8String]);
            return -3;
        }

        MTLTextureDescriptor *tdesc = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm
                                                                                         width:(NSUInteger)width
                                                                                        height:(NSUInteger)height
                                                                                     mipmapped:NO];
        tdesc.usage = MTLTextureUsageRenderTarget;
        tdesc.storageMode = MTLStorageModePrivate;
        id<MTLTexture> target = [device newTextureWithDescriptor:tdesc];

        id<MTLCommandQueue> queue = [device newCommandQueue];
        id<MTLBuffer> quadBuf = [device newBufferWithLength:(NSUInteger)quads_per_frame * sizeof(BenchQuad)
                                                    options:MTLResourceStorageModeShared];
        BenchQuad *quads = (BenchQuad *)[quadBuf contents];
        float viewport[2] = { (float)width, (float)height };

        // Warmup 10 frames
        for (int w = 0; w < 10; w++) {
            @autoreleasepool {
                id<MTLCommandBuffer> cmd = [queue commandBuffer];
                MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
                rp.colorAttachments[0].texture = target;
                rp.colorAttachments[0].loadAction = MTLLoadActionClear;
                rp.colorAttachments[0].storeAction = MTLStoreActionStore;
                rp.colorAttachments[0].clearColor = MTLClearColorMake(0.06, 0.07, 0.09, 1.0);
                id<MTLRenderCommandEncoder> enc = [cmd renderCommandEncoderWithDescriptor:rp];
                [enc setRenderPipelineState:pipeline];
                [enc setVertexBuffer:quadBuf offset:0 atIndex:0];
                [enc setVertexBytes:viewport length:sizeof(viewport) atIndex:1];
                [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:(NSUInteger)quads_per_frame];
                [enc endEncoding];
                [cmd commit];
                [cmd waitUntilCompleted];
            }
        }

        double t0 = now_sec();
        for (int64_t f = 0; f < frames; f++) {
            @autoreleasepool {
                float phase = (float)f * 0.05f;
                for (int64_t i = 0; i < quads_per_frame; i++) {
                    float col = (float)(i % 32);
                    float row = (float)(i / 32);
                    quads[i].rect[0] = 24.0f + col * 58.0f + sinf(phase + row * 0.2f) * 8.0f;
                    quads[i].rect[1] = 24.0f + row * 32.0f + cosf(phase + col * 0.2f) * 6.0f;
                    quads[i].rect[2] = 50.0f;
                    quads[i].rect[3] = 24.0f;
                    quads[i].radius = 6.0f;
                    uint32_t r = (uint32_t)(80 + ((i * 7 + f) % 160));
                    uint32_t g = (uint32_t)(120 + ((i * 11) % 120));
                    uint32_t b = 235;
                    quads[i].rgba = (r << 24) | (g << 16) | (b << 8) | 0xE8;
                }

                id<MTLCommandBuffer> cmd = [queue commandBuffer];
                MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
                rp.colorAttachments[0].texture = target;
                rp.colorAttachments[0].loadAction = MTLLoadActionClear;
                rp.colorAttachments[0].storeAction = MTLStoreActionStore;
                rp.colorAttachments[0].clearColor = MTLClearColorMake(0.06, 0.07, 0.09, 1.0);

                id<MTLRenderCommandEncoder> enc = [cmd renderCommandEncoderWithDescriptor:rp];
                [enc setRenderPipelineState:pipeline];
                [enc setVertexBuffer:quadBuf offset:0 atIndex:0];
                [enc setVertexBytes:viewport length:sizeof(viewport) atIndex:1];
                [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:(NSUInteger)quads_per_frame];
                [enc endEncoding];
                [cmd commit];
                [cmd waitUntilCompleted];
            }
        }
        double elapsed = now_sec() - t0;
        double fps = (double)frames / elapsed;
        double ms_per_frame = (elapsed * 1000.0) / (double)frames;
        double mquads_sec = ((double)frames * (double)quads_per_frame) / (elapsed * 1e6);

        printf("[gpui-bench] Total Time       : %.2f ms\n", elapsed * 1000.0);
        printf("[gpui-bench] Avg Frame Time   : %.3f ms/frame\n", ms_per_frame);
        printf("[gpui-bench] Real Metal FPS   : %.1f FPS\n", fps);
        printf("[gpui-bench] Quad Throughput  : %.2f M quads/sec\n", mquads_sec);
        return (int64_t)(fps + 0.5);
    }
}
