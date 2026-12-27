// macOS WKWebView hybrid host bridge for Arca `pkg/native` (Studio Canvas HTML Renderer).
#import <Cocoa/Cocoa.h>
#import <WebKit/WebKit.h>
#include <math.h>
#include <stdint.h>

extern void *arca_native_get_nswindow(int64_t handle);

#define WV_MAX 16

typedef struct {
    __strong WKWebView *view;
    double lx, ly, lw, lh;
    int visible;
} ArcaWebViewSlot;

static ArcaWebViewSlot g_wvs[WV_MAX];

int64_t arca_native_webview_create(int64_t width, int64_t height) {
    @autoreleasepool {
        WKWebViewConfiguration *cfg = [[WKWebViewConfiguration alloc] init];
        WKWebView *wv = [[WKWebView alloc] initWithFrame:NSMakeRect(0, 0, (CGFloat)width, (CGFloat)height) configuration:cfg];
        return wv ? 1 : 0;
    }
}

static NSRect to_appkit_rect(NSWindow *win, double x, double y, double w, double h) {
    CGFloat ch = win.contentView.bounds.size.height;
    CGFloat ay = ch - (CGFloat)(y + h);
    if (w < 1.0) w = 1.0;
    if (h < 1.0) h = 1.0;
    return NSMakeRect((CGFloat)x, ay, (CGFloat)w, (CGFloat)h);
}

int64_t arca_native_webview_attach(int64_t win_handle, double x, double y, double w, double h) {
    @autoreleasepool {
        NSWindow *win = (__bridge NSWindow *)arca_native_get_nswindow(win_handle);
        if (!win || !win.contentView) return 0;
        int slot = 0;
        for (int i = 1; i < WV_MAX; i++) {
            if (!g_wvs[i].view) { slot = i; break; }
        }
        if (slot == 0) return 0;

        WKWebViewConfiguration *cfg = [[WKWebViewConfiguration alloc] init];
        cfg.websiteDataStore = [WKWebsiteDataStore nonPersistentDataStore];
        [cfg.preferences setValue:@YES forKey:@"allowFileAccessFromFileURLs"];
        NSRect frame = to_appkit_rect(win, x, y, w, h);
        WKWebView *wv = [[WKWebView alloc] initWithFrame:frame configuration:cfg];
        wv.wantsLayer = YES;
        [wv setValue:@NO forKey:@"drawsBackground"];
        wv.hidden = YES;
        [win.contentView addSubview:wv];

        g_wvs[slot].view = wv;
        g_wvs[slot].lx = x; g_wvs[slot].ly = y; g_wvs[slot].lw = w; g_wvs[slot].lh = h;
        g_wvs[slot].visible = 0;
        return (int64_t)slot;
    }
}

void arca_native_webview_set_frame(int64_t win_handle, int64_t wv_handle, double x, double y, double w, double h) {
    if (wv_handle <= 0 || wv_handle >= WV_MAX || !g_wvs[wv_handle].view) return;
    @autoreleasepool {
        NSWindow *win = (__bridge NSWindow *)arca_native_get_nswindow(win_handle);
        if (!win || !win.contentView) return;
        ArcaWebViewSlot *s = &g_wvs[wv_handle];
        if (fabs(s->lx - x) > 0.5 || fabs(s->ly - y) > 0.5 || fabs(s->lw - w) > 0.5 || fabs(s->lh - h) > 0.5) {
            s->view.frame = to_appkit_rect(win, x, y, w, h);
            s->lx = x; s->ly = y; s->lw = w; s->lh = h;
        }
    }
}

void arca_native_webview_set_visible(int64_t wv_handle, int64_t visible) {
    if (wv_handle <= 0 || wv_handle >= WV_MAX || !g_wvs[wv_handle].view) return;
    @autoreleasepool {
        int v = visible ? 1 : 0;
        if (g_wvs[wv_handle].visible != v) {
            g_wvs[wv_handle].visible = v;
            g_wvs[wv_handle].view.hidden = (v == 0);
        }
    }
}

int64_t arca_native_webview_load_file(int64_t wv_handle, const char *path) {
    if (wv_handle <= 0 || wv_handle >= WV_MAX || !g_wvs[wv_handle].view || !path || !path[0]) return 0;
    @autoreleasepool {
        NSString *p = [NSString stringWithUTF8String:path];
        if (!p) return 0;
        NSURL *url = [NSURL fileURLWithPath:p];
        NSURL *dir = [url URLByDeletingLastPathComponent];
        [g_wvs[wv_handle].view loadFileURL:url allowingReadAccessToURL:dir];
        return 1;
    }
}

int64_t arca_native_webview_load_html(int64_t wv_handle, const char *html, const char *base_dir) {
    if (wv_handle <= 0 || wv_handle >= WV_MAX || !g_wvs[wv_handle].view || !html) return 0;
    @autoreleasepool {
        NSString *h = [NSString stringWithUTF8String:html];
        if (!h) return 0;
        NSURL *base = nil;
        if (base_dir && base_dir[0]) {
            base = [NSURL fileURLWithPath:[NSString stringWithUTF8String:base_dir] isDirectory:YES];
        }
        [g_wvs[wv_handle].view loadHTMLString:h baseURL:base];
        return 1;
    }
}

int64_t arca_native_webview_load_url(int64_t wv_handle, const char *url) {
    if (wv_handle <= 0 || wv_handle >= WV_MAX || !g_wvs[wv_handle].view || !url || !url[0]) return 0;
    @autoreleasepool {
        NSString *s = [NSString stringWithUTF8String:url];
        if (!s) return 0;
        NSURL *u = [NSURL URLWithString:s];
        if (!u) return 0;
        [g_wvs[wv_handle].view loadRequest:[NSURLRequest requestWithURL:u]];
        return 1;
    }
}

void arca_native_webview_go_back(int64_t wv_handle) {
    if (wv_handle <= 0 || wv_handle >= WV_MAX || !g_wvs[wv_handle].view) return;
    @autoreleasepool { [g_wvs[wv_handle].view goBack]; }
}

void arca_native_webview_go_forward(int64_t wv_handle) {
    if (wv_handle <= 0 || wv_handle >= WV_MAX || !g_wvs[wv_handle].view) return;
    @autoreleasepool { [g_wvs[wv_handle].view goForward]; }
}

void arca_native_webview_reload(int64_t wv_handle) {
    if (wv_handle <= 0 || wv_handle >= WV_MAX || !g_wvs[wv_handle].view) return;
    @autoreleasepool { [g_wvs[wv_handle].view reload]; }
}

void arca_native_webview_eval_js(int64_t wv_handle, const char *js) {
    if (wv_handle <= 0 || wv_handle >= WV_MAX || !g_wvs[wv_handle].view || !js || !js[0]) return;
    @autoreleasepool {
        NSString *s = [NSString stringWithUTF8String:js];
        if (s) [g_wvs[wv_handle].view evaluateJavaScript:s completionHandler:nil];
    }
}

void arca_native_webview_destroy(int64_t wv_handle) {
    if (wv_handle <= 0 || wv_handle >= WV_MAX || !g_wvs[wv_handle].view) return;
    @autoreleasepool {
        WKWebView *wv = g_wvs[wv_handle].view;
        [wv stopLoading];
        [wv.configuration.userContentController removeAllUserScripts];
        [wv loadHTMLString:@"" baseURL:nil];
        [wv removeFromSuperview];
        g_wvs[wv_handle].view = nil;
        g_wvs[wv_handle].visible = 0;
    }
}
