// Generic, app-agnostic non-blocking HTTPS/HTTP line-streaming client for Arca `pkg/native`.
// Zero SSE/NDJSON/provider parsing here — all protocol logic lives in pure Arca!
#import <Cocoa/Cocoa.h>
#import <Foundation/Foundation.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

@interface ArcaHttpStream : NSObject <NSURLSessionDataDelegate> {
@public
    pthread_mutex_t lock;
    NSMutableArray<NSString *> *lines;
    NSMutableString *partial;
    int64_t status; // 0 = running, 1 = done, -1 = error
    NSString *errorMsg;
    NSURLSession *session;
    NSURLSessionDataTask *task;
}
@end

@implementation ArcaHttpStream
- (instancetype)init {
    self = [super init];
    if (self) {
        pthread_mutex_init(&lock, NULL);
        lines = [NSMutableArray array];
        partial = [NSMutableString string];
        status = 0;
        errorMsg = @"";
    }
    return self;
}

- (void)wakeApp {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (NSApp) {
            NSEvent *ev = [NSEvent otherEventWithType:NSEventTypeApplicationDefined
                                             location:NSZeroPoint
                                        modifierFlags:0
                                            timestamp:0
                                         windowNumber:0
                                              context:nil
                                              subtype:1001
                                                data1:0
                                                data2:0];
            [NSApp postEvent:ev atStart:NO];
        }
    });
}

- (void)URLSession:(NSURLSession *)s dataTask:(NSURLSessionDataTask *)t didReceiveData:(NSData *)data {
    (void)s; (void)t;
    NSString *chunk = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    if (!chunk) return;
    pthread_mutex_lock(&lock);
    [partial appendString:chunk];
    NSRange nl;
    while ((nl = [partial rangeOfString:@"\n"]).location != NSNotFound) {
        NSString *line = [partial substringToIndex:nl.location];
        if ([line hasSuffix:@"\r"]) line = [line substringToIndex:line.length - 1];
        [lines addObject:line];
        [partial deleteCharactersInRange:NSMakeRange(0, nl.location + 1)];
    }
    pthread_mutex_unlock(&lock);
    [self wakeApp];
}

- (void)URLSession:(NSURLSession *)s task:(NSURLSessionTask *)t didCompleteWithError:(NSError *)error {
    (void)s; (void)t;
    pthread_mutex_lock(&lock);
    if (partial.length > 0) {
        [lines addObject:[partial copy]];
        [partial setString:@""];
    }
    if (error) {
        status = -1;
        errorMsg = error.localizedDescription ?: @"HTTP error";
    } else {
        status = 1;
    }
    pthread_mutex_unlock(&lock);
    [self wakeApp];
}
@end

static char g_stream_line_buf[65536];

int64_t arca_native_http_stream_open(const char *url_c, const char *auth_c, const char *body_c) {
    @autoreleasepool {
        if (!url_c || !url_c[0]) return 0;
        NSURL *url = [NSURL URLWithString:[NSString stringWithUTF8String:url_c]];
        if (!url) return 0;

        ArcaHttpStream *st = [[ArcaHttpStream alloc] init];
        NSURLSessionConfiguration *cfg = [NSURLSessionConfiguration ephemeralSessionConfiguration];
        st->session = [NSURLSession sessionWithConfiguration:cfg delegate:st delegateQueue:nil];

        NSMutableURLRequest *req = [NSMutableURLRequest requestWithURL:url];
        req.HTTPMethod = (body_c && body_c[0]) ? @"POST" : @"GET";
        [req setValue:@"application/json" forHTTPHeaderField:@"Content-Type"];
        if (auth_c && auth_c[0]) {
            [req setValue:[NSString stringWithUTF8String:auth_c] forHTTPHeaderField:@"Authorization"];
        }
        if (body_c && body_c[0]) {
            req.HTTPBody = [[NSString stringWithUTF8String:body_c] dataUsingEncoding:NSUTF8StringEncoding];
        }
        st->task = [st->session dataTaskWithRequest:req];
        [st->task resume];
        return (int64_t)(intptr_t)(__bridge_retained void *)st;
    }
}

const char *arca_native_http_stream_poll_line(int64_t handle) {
    g_stream_line_buf[0] = '\0';
    if (!handle) return g_stream_line_buf;
    @autoreleasepool {
        ArcaHttpStream *st = (__bridge ArcaHttpStream *)(void *)(intptr_t)handle;
        pthread_mutex_lock(&st->lock);
        if (st->lines.count > 0) {
            NSString *line = st->lines[0];
            [st->lines removeObjectAtIndex:0];
            const char *utf8 = [line UTF8String];
            if (utf8) {
                strncpy(g_stream_line_buf, utf8, sizeof(g_stream_line_buf) - 1);
                g_stream_line_buf[sizeof(g_stream_line_buf) - 1] = '\0';
            }
        }
        pthread_mutex_unlock(&st->lock);
    }
    return g_stream_line_buf;
}

int64_t arca_native_http_stream_has_line(int64_t handle) {
    if (!handle) return 0;
    ArcaHttpStream *st = (__bridge ArcaHttpStream *)(void *)(intptr_t)handle;
    pthread_mutex_lock(&st->lock);
    int64_t n = (int64_t)st->lines.count;
    pthread_mutex_unlock(&st->lock);
    return n > 0 ? 1 : 0;
}

int64_t arca_native_http_stream_status(int64_t handle) {
    if (!handle) return -1;
    ArcaHttpStream *st = (__bridge ArcaHttpStream *)(void *)(intptr_t)handle;
    pthread_mutex_lock(&st->lock);
    int64_t s = st->status;
    pthread_mutex_unlock(&st->lock);
    return s;
}

const char *arca_native_http_stream_error(int64_t handle) {
    g_stream_line_buf[0] = '\0';
    if (!handle) return g_stream_line_buf;
    @autoreleasepool {
        ArcaHttpStream *st = (__bridge ArcaHttpStream *)(void *)(intptr_t)handle;
        pthread_mutex_lock(&st->lock);
        const char *utf8 = [st->errorMsg UTF8String];
        if (utf8) {
            strncpy(g_stream_line_buf, utf8, sizeof(g_stream_line_buf) - 1);
            g_stream_line_buf[sizeof(g_stream_line_buf) - 1] = '\0';
        }
        pthread_mutex_unlock(&st->lock);
    }
    return g_stream_line_buf;
}

void arca_native_http_stream_close(int64_t handle) {
    if (!handle) return;
    @autoreleasepool {
        ArcaHttpStream *st = (__bridge_transfer ArcaHttpStream *)(void *)(intptr_t)handle;
        [st->task cancel];
        [st->session invalidateAndCancel];
        pthread_mutex_destroy(&st->lock);
    }
}
