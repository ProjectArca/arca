// macOS WKWebView hybrid host bridge for Arca `pkg/native`.
#import <Cocoa/Cocoa.h>
#import <WebKit/WebKit.h>
#include <stdint.h>

int64_t arca_native_webview_create(int64_t width, int64_t height) {
    @autoreleasepool {
        WKWebViewConfiguration *cfg = [[WKWebViewConfiguration alloc] init];
        WKWebView *wv = [[WKWebView alloc] initWithFrame:NSMakeRect(0, 0, (CGFloat)width, (CGFloat)height) configuration:cfg];
        return wv ? 1 : 0;
    }
}
