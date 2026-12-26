// Generic, app-agnostic Cocoa UI widgets & HTTP JSON primitive for Arca `pkg/native`.
// Zero application logic here — all app state, layout, and routing live in `.arca` code.
#import <Cocoa/Cocoa.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static int64_t g_last_action_id = 0;
static char g_text_ret[65536];

@interface ArcaWidgetBridge : NSObject
- (void)onAction:(id)sender;
@end

@implementation ArcaWidgetBridge
- (void)onAction:(id)sender {
    if ([sender respondsToSelector:@selector(tag)]) {
        g_last_action_id = (int64_t)[sender tag];
    }
}
@end

static ArcaWidgetBridge *g_bridge = nil;
static ArcaWidgetBridge *get_bridge(void) {
    if (!g_bridge) g_bridge = [[ArcaWidgetBridge alloc] init];
    return g_bridge;
}

static NSView *win_content(int64_t win_handle) {
    if (!win_handle) return nil;
    NSWindow *w = (__bridge NSWindow *)(void *)(intptr_t)(*(intptr_t *)(intptr_t)win_handle);
    return w ? w.contentView : nil;
}

int64_t arca_native_ui_button(int64_t win_h, int64_t action_id, const char *title, double x, double y, double w, double h) {
    @autoreleasepool {
        NSView *cv = win_content(win_h);
        if (!cv) return 0;
        CGFloat ch = cv.bounds.size.height;
        NSButton *btn = [[NSButton alloc] initWithFrame:NSMakeRect(x, ch - y - h, w, h)];
        btn.title = title ? [NSString stringWithUTF8String:title] : @"";
        btn.target = get_bridge();
        btn.action = @selector(onAction:);
        btn.tag = (NSInteger)action_id;
        btn.bordered = NO;
        btn.wantsLayer = YES;
        btn.layer.cornerRadius = 8.0;
        btn.layer.backgroundColor = [NSColor colorWithCalibratedRed:0.16 green:0.16 blue:0.24 alpha:1.0].CGColor;
        btn.contentTintColor = [NSColor colorWithCalibratedRed:0.93 green:0.95 blue:0.99 alpha:1.0];
        [cv addSubview:btn];
        return (int64_t)(intptr_t)(__bridge void *)btn;
    }
}

int64_t arca_native_ui_label(int64_t win_h, const char *text, double x, double y, double w, double h, double size) {
    @autoreleasepool {
        NSView *cv = win_content(win_h);
        if (!cv) return 0;
        CGFloat ch = cv.bounds.size.height;
        NSTextField *lbl = [NSTextField labelWithString:(text ? [NSString stringWithUTF8String:text] : @"")];
        lbl.frame = NSMakeRect(x, ch - y - h, w, h);
        lbl.font = [NSFont systemFontOfSize:(CGFloat)size weight:NSFontWeightMedium];
        lbl.textColor = [NSColor colorWithCalibratedRed:0.93 green:0.95 blue:0.99 alpha:1.0];
        [cv addSubview:lbl];
        return (int64_t)(intptr_t)(__bridge void *)lbl;
    }
}

int64_t arca_native_ui_input(int64_t win_h, int64_t action_id, const char *placeholder, double x, double y, double w, double h) {
    @autoreleasepool {
        NSView *cv = win_content(win_h);
        if (!cv) return 0;
        CGFloat ch = cv.bounds.size.height;
        NSTextField *inp = [[NSTextField alloc] initWithFrame:NSMakeRect(x, ch - y - h, w, h)];
        inp.placeholderString = placeholder ? [NSString stringWithUTF8String:placeholder] : @"";
        inp.bordered = NO;
        inp.drawsBackground = NO;
        inp.focusRingType = NSFocusRingTypeNone;
        inp.textColor = [NSColor colorWithCalibratedRed:0.93 green:0.95 blue:0.99 alpha:1.0];
        inp.font = [NSFont systemFontOfSize:13.5];
        inp.target = get_bridge();
        inp.action = @selector(onAction:);
        inp.tag = (NSInteger)action_id;
        [cv addSubview:inp];
        return (int64_t)(intptr_t)(__bridge void *)inp;
    }
}

int64_t arca_native_ui_textview(int64_t win_h, double x, double y, double w, double h) {
    @autoreleasepool {
        NSView *cv = win_content(win_h);
        if (!cv) return 0;
        CGFloat ch = cv.bounds.size.height;
        NSScrollView *scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(x, ch - y - h, w, h)];
        scroll.hasVerticalScroller = YES;
        scroll.drawsBackground = NO;
        NSTextView *tv = [[NSTextView alloc] initWithFrame:scroll.bounds];
        tv.drawsBackground = NO;
        tv.textColor = [NSColor colorWithCalibratedRed:0.93 green:0.95 blue:0.99 alpha:1.0];
        tv.font = [NSFont systemFontOfSize:13.5];
        scroll.documentView = tv;
        [cv addSubview:scroll];
        return (int64_t)(intptr_t)(__bridge void *)tv;
    }
}

void arca_native_ui_set_text(int64_t widget_h, const char *text) {
    @autoreleasepool {
        if (!widget_h || !text) return;
        id obj = (__bridge id)(void *)(intptr_t)widget_h;
        NSString *s = [NSString stringWithUTF8String:text];
        if ([obj isKindOfClass:[NSTextView class]]) {
            [(NSTextView *)obj setString:s];
        } else if ([obj isKindOfClass:[NSTextField class]]) {
            [(NSTextField *)obj setStringValue:s];
        }
    }
}

const char *arca_native_ui_get_text(int64_t widget_h) {
    g_text_ret[0] = '\0';
    @autoreleasepool {
        if (!widget_h) return g_text_ret;
        id obj = (__bridge id)(void *)(intptr_t)widget_h;
        NSString *s = nil;
        if ([obj isKindOfClass:[NSTextView class]]) s = [(NSTextView *)obj string];
        else if ([obj isKindOfClass:[NSTextField class]]) s = [(NSTextField *)obj stringValue];
        if (s) {
            strncpy(g_text_ret, [s UTF8String], sizeof(g_text_ret) - 1);
            g_text_ret[sizeof(g_text_ret) - 1] = '\0';
        }
    }
    return g_text_ret;
}

int64_t arca_native_ui_take_action(void) {
    int64_t a = g_last_action_id;
    g_last_action_id = 0;
    return a;
}
