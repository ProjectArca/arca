// macOS Cocoa + Metal native host bridge for Arca `pkg/ui_app`.
#import <Cocoa/Cocoa.h>
#import <Metal/Metal.h>
#import <QuartzCore/CAMetalLayer.h>
#include <stdint.h>

int64_t arca_ui_host_init(const char *title, int64_t width, int64_t height) {
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device) {
            return 0;
        }
        (void)title;
        (void)width;
        (void)height;
        return 1;
    }
}

int64_t arca_ui_host_present(int64_t handle) {
    return handle > 0 ? 1 : 0;
}
