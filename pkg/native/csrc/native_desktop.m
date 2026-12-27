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

static char g_desktop_ret[16384];

const char *arca_native_clipboard_read(void) {
    g_desktop_ret[0] = '\0';
    @autoreleasepool {
        NSString *s = [[NSPasteboard generalPasteboard] stringForType:NSPasteboardTypeString];
        if (s) {
            const char *u = [s UTF8String];
            if (u) {
                strncpy(g_desktop_ret, u, sizeof(g_desktop_ret) - 1);
                g_desktop_ret[sizeof(g_desktop_ret) - 1] = '\0';
            }
        }
    }
    return g_desktop_ret;
}

const char *arca_native_open_file_dialog_path(const char *title) {
    g_desktop_ret[0] = '\0';
    @autoreleasepool {
        NSOpenPanel *panel = [NSOpenPanel openPanel];
        panel.canChooseFiles = YES;
        panel.canChooseDirectories = NO;
        if (title && title[0]) panel.title = [NSString stringWithUTF8String:title];
        if ([panel runModal] == NSModalResponseOK && panel.URL && panel.URL.path) {
            const char *u = [panel.URL.path UTF8String];
            if (u) {
                strncpy(g_desktop_ret, u, sizeof(g_desktop_ret) - 1);
                g_desktop_ret[sizeof(g_desktop_ret) - 1] = '\0';
            }
        }
    }
    return g_desktop_ret;
}

const char *arca_native_open_folder_dialog_path(const char *title) {
    g_desktop_ret[0] = '\0';
    @autoreleasepool {
        NSOpenPanel *panel = [NSOpenPanel openPanel];
        panel.canChooseFiles = NO;
        panel.canChooseDirectories = YES;
        panel.canCreateDirectories = YES;
        if (title && title[0]) panel.title = [NSString stringWithUTF8String:title];
        if ([panel runModal] == NSModalResponseOK && panel.URL && panel.URL.path) {
            const char *u = [panel.URL.path UTF8String];
            if (u) {
                strncpy(g_desktop_ret, u, sizeof(g_desktop_ret) - 1);
                g_desktop_ret[sizeof(g_desktop_ret) - 1] = '\0';
            }
        }
    }
    return g_desktop_ret;
}

int64_t arca_native_clipboard_save_png(const char *dest_path) {
    if (!dest_path || !dest_path[0]) return 0;
    @autoreleasepool {
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        NSData *png = [pb dataForType:NSPasteboardTypePNG];
        if (!png) {
            NSData *tiff = [pb dataForType:NSPasteboardTypeTIFF];
            if (tiff) {
                NSBitmapImageRep *rep = [NSBitmapImageRep imageRepWithData:tiff];
                if (rep) png = [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
            }
        }
        if (!png || png.length == 0) return 0;
        NSString *p = [NSString stringWithUTF8String:dest_path];
        if (!p) return 0;
        return [png writeToFile:p atomically:YES] ? 1 : 0;
    }
}

static int64_t g_arca_theme_mode = 0;

int64_t arca_native_set_window_appearance(int64_t is_light) {
    @autoreleasepool {
        NSAppearanceName name = is_light ? NSAppearanceNameAqua : NSAppearanceNameDarkAqua;
        [NSApp setAppearance:[NSAppearance appearanceNamed:name]];
        return 1;
    }
}

int64_t arca_native_get_theme_mode(void) {
    return g_arca_theme_mode;
}

void arca_native_set_theme_mode(int64_t mode) {
    if (mode < 0 || mode > 2) mode = 0;
    g_arca_theme_mode = mode;
    arca_native_set_window_appearance(mode == 2 ? 1 : 0);
}

int64_t arca_native_open_url(const char *url) {
    @autoreleasepool {
        if (!url) return 0;
        NSURL *u = [NSURL URLWithString:[NSString stringWithUTF8String:url]];
        return u ? ([[NSWorkspace sharedWorkspace] openURL:u] ? 1 : 0) : 0;
    }
}
