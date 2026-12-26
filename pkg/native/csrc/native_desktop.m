// macOS Cocoa Desktop OS APIs for Arca `pkg/native` (menus, tray, dialogs, clipboard, dock badge, dark mode).
#import <Cocoa/Cocoa.h>
#include <stdint.h>

int64_t arca_native_clipboard_write(const char *text) {
    @autoreleasepool {
        if (!text) return 0;
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        [pb clearContents];
        return [pb setString:[NSString stringWithUTF8String:text] forType:NSPasteboardTypeString] ? 1 : 0;
    }
}

int64_t arca_native_clipboard_change_count(void) {
    @autoreleasepool {
        return (int64_t)[[NSPasteboard generalPasteboard] changeCount];
    }
}

int64_t arca_native_set_dock_badge(const char *label) {
    @autoreleasepool {
        NSString *s = label ? [NSString stringWithUTF8String:label] : @"";
        [[NSApp dockTile] setBadgeLabel:s];
        return 1;
    }
}

int64_t arca_native_is_dark_mode(void) {
    @autoreleasepool {
        NSAppearance *app = [NSApp effectiveAppearance];
        NSAppearanceName match = [app bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]];
        return [match isEqualToString:NSAppearanceNameDarkAqua] ? 1 : 0;
    }
}

int64_t arca_native_open_url(const char *url) {
    @autoreleasepool {
        if (!url) return 0;
        NSURL *u = [NSURL URLWithString:[NSString stringWithUTF8String:url]];
        return u ? ([[NSWorkspace sharedWorkspace] openURL:u] ? 1 : 0) : 0;
    }
}
