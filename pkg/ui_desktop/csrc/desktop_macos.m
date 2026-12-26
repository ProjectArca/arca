// macOS Cocoa Desktop OS APIs for Arca `pkg/ui_desktop` (ported from MyGo desktop patterns).
#import <Cocoa/Cocoa.h>
#include <stdint.h>

int64_t arca_desktop_clipboard_write(const char *text) {
    @autoreleasepool {
        if (!text) return 0;
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        [pb clearContents];
        BOOL ok = [pb setString:[NSString stringWithUTF8String:text] forType:NSPasteboardTypeString];
        return ok ? 1 : 0;
    }
}

int64_t arca_desktop_is_dark_mode(void) {
    @autoreleasepool {
        NSAppearance *app = [NSApp effectiveAppearance];
        NSAppearanceName match = [app bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]];
        return [match isEqualToString:NSAppearanceNameDarkAqua] ? 1 : 0;
    }
}

int64_t arca_desktop_open_url(const char *url) {
    @autoreleasepool {
        if (!url) return 0;
        NSURL *nsurl = [NSURL URLWithString:[NSString stringWithUTF8String:url]];
        if (!nsurl) return 0;
        return [[NSWorkspace sharedWorkspace] openURL:nsurl] ? 1 : 0;
    }
}

int64_t arca_desktop_open_file_dialog(const char *title) {
    @autoreleasepool {
        NSOpenPanel *panel = [NSOpenPanel openPanel];
        [panel setCanChooseFiles:YES];
        [panel setCanChooseDirectories:NO];
        if (title) {
            [panel setTitle:[NSString stringWithUTF8String:title]];
        }
        return ([panel runModal] == NSModalResponseOK) ? 1 : 0;
    }
}
