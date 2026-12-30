#import <WebKit/WebKit.h>

@interface Render : NSObject <WKNavigationDelegate>
@property WKWebView *view;
@property NSDictionary *shot;
@property NSString *script;
@property BOOL done;
@property BOOL failed;
@end

@implementation Render
- (void)fail:(NSString *)reason {
    fprintf(stderr, "%s: %s\n", [self.shot[@"viewport"] UTF8String], reason.UTF8String);
    self.failed = YES;
    self.done = YES;
}

- (void)webView:(WKWebView *)view didFailProvisionalNavigation:(WKNavigation *)nav withError:(NSError *)error {
    [self fail:error.localizedDescription];
}

- (void)webView:(WKWebView *)view didFailNavigation:(WKNavigation *)nav withError:(NSError *)error {
    [self fail:error.localizedDescription];
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)view {
    [self fail:@"WebKit content process terminated"];
}

- (void)webView:(WKWebView *)view decidePolicyForNavigationResponse:(WKNavigationResponse *)response
 decisionHandler:(void (^)(WKNavigationResponsePolicy))decide {
    if (response.isForMainFrame && [response.response isKindOfClass:NSHTTPURLResponse.class]) {
        NSInteger status = ((NSHTTPURLResponse *)response.response).statusCode;
        if (status >= 400) {
            [self fail:[NSString stringWithFormat:@"HTTP %ld", (long)status]];
            decide(WKNavigationResponsePolicyCancel);
            return;
        }
    }
    decide(WKNavigationResponsePolicyAllow);
}

- (void)webView:(WKWebView *)view didFinishNavigation:(WKNavigation *)nav {
    [view callAsyncJavaScript:self.script arguments:@{} inFrame:nil inContentWorld:WKContentWorld.pageWorld
        completionHandler:^(id state, NSError *error) {
        if (self.done) return;
        NSRect rect = view.bounds;
        if ([state isKindOfClass:NSDictionary.class]) {
            rect = NSIntersectionRect(rect, NSIntegralRect(NSMakeRect([state[@"x"] doubleValue], [state[@"y"] doubleValue],
                [state[@"width"] doubleValue], [state[@"height"] doubleValue])));
            if (NSIsEmptyRect(rect)) { [self fail:@"Empty fixture crop"]; return; }
        } else if (error || ![state isEqual:@"ready"]) {
            [self fail:error.userInfo[@"WKJavaScriptExceptionMessage"] ?: error.localizedDescription ?: [state description]];
            return;
        }
        CGFloat scale = [self.shot[@"scale"] doubleValue];
        WKSnapshotConfiguration *snapshot = [WKSnapshotConfiguration new];
        snapshot.rect = rect;
        snapshot.snapshotWidth = @(rect.size.width * scale);
        [view takeSnapshotWithConfiguration:snapshot completionHandler:^(NSImage *image, NSError *error) {
            if (self.done) return;
            if (!image) { [self fail:error.localizedDescription]; return; }
            CGImageRef pixels = [image CGImageForProposedRect:NULL context:nil hints:nil];
            if (!pixels || CGImageGetWidth(pixels) != rect.size.width * scale ||
                    CGImageGetHeight(pixels) != rect.size.height * scale) {
                [self fail:@"Unexpected snapshot size"];
                return;
            }
            NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithCGImage:pixels];
            NSData *png = [bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
            if (![png writeToFile:self.shot[@"file"] atomically:YES]) {
                [self fail:@"Could not write PNG"];
                return;
            }
            self.done = YES;
        }];
    }];
}
@end

static BOOL waitForWebKit(BOOL (^finished)(void)) {
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:3];
    while (!finished() && deadline.timeIntervalSinceNow > 0) {
        @autoreleasepool {
            [NSRunLoop.currentRunLoop runMode:NSDefaultRunLoopMode beforeDate:[NSDate dateWithTimeIntervalSinceNow:0.01]];
        }
    }
    return finished();
}

static WKContentRuleList *fixtureRules(NSURL *url) {
    if (![url.scheme isEqual:@"http"] || ![url.host isEqual:@"127.0.0.1"] || !url.port) return nil;
    static WKContentRuleList *rules;
    static NSNumber *port;
    if ([port isEqual:url.port]) return rules;
    NSString *json = [NSString stringWithFormat:
        @"[{\"trigger\":{\"url-filter\":\"^https?://\"},\"action\":{\"type\":\"block\"}},"
         "{\"trigger\":{\"url-filter\":\"^http://127[.]0[.]0[.]1:%@/\"},\"action\":{\"type\":\"ignore-previous-rules\"}}]",url.port];
    __block BOOL done = NO;
    __block WKContentRuleList *compiled;
    [WKContentRuleListStore.defaultStore compileContentRuleListForIdentifier:
        [@"proof-loopback-" stringByAppendingString:url.port.stringValue] encodedContentRuleList:json
        completionHandler:^(WKContentRuleList *list, NSError *error) {
            compiled = list;
            if (error) fprintf(stderr, "%s\n", error.localizedDescription.UTF8String);
            done = YES;
        }];
    if (!waitForWebKit(^BOOL{ return done; }) || !compiled) return nil;
    port = url.port;
    rules = compiled;
    return rules;
}

// A URL differing only by its fragment may never fire didFinishNavigation.
// Unload the previous page before clearing state, preserving only resource caches.
static BOOL resetFixture(WKWebView *view) {
    view.navigationDelegate = nil;
    [view loadHTMLString:@"<html></html>" baseURL:nil];
    if (!waitForWebKit(^BOOL{ return !view.loading; })) return NO;
    NSMutableSet *types = [WKWebsiteDataStore.allWebsiteDataTypes mutableCopy];
    [types removeObject:WKWebsiteDataTypeMemoryCache];
    [types removeObject:WKWebsiteDataTypeDiskCache];
    __block BOOL cleared = NO;
    [view.configuration.websiteDataStore removeDataOfTypes:types modifiedSince:NSDate.distantPast
        completionHandler:^{ cleared = YES; }];
    return waitForWebKit(^BOOL{ return cleared; });
}

int proof_render(const char *json, bool shared) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
        NSArray *shots = [NSJSONSerialization JSONObjectWithData:[@(json) dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
        if (!shots.count) return 1;
        static NSMutableArray<WKWebView *> *sharedViews, *fixtureViews;
        if (shared && !sharedViews) sharedViews = [NSMutableArray array];
        BOOL fixture = [shots.firstObject[@"fixture"] boolValue] && shots.count == 1;
        if (fixture && !fixtureViews) fixtureViews = [NSMutableArray array];
        NSMutableArray<WKWebView *> *pool = fixture ? fixtureViews : shared ? sharedViews : nil;
        WKWebViewConfiguration *config = [WKWebViewConfiguration new];
        config.websiteDataStore = pool.firstObject.configuration.websiteDataStore ?: WKWebsiteDataStore.nonPersistentDataStore;
        if (fixture && pool.count) {
            config.userContentController = pool.firstObject.configuration.userContentController;
            [config.userContentController removeAllUserScripts];
        }
        if (fixture) {
            WKContentRuleList *rules = fixtureRules([NSURL URLWithString:shots.firstObject[@"url"]]);
            if (!rules) return 1;
            [config.userContentController removeAllContentRuleLists];
            [config.userContentController addContentRuleList:rules];
        }
        NSString *errors = @"window.__proofErrors = []; addEventListener('error', event => {"
            "const url = event.target?.src || event.target?.href;"
            "if (url) window.__proofErrors.push(new URL(url, location.href).pathname);"
            "}, true);";
        [config.userContentController addUserScript:[[WKUserScript alloc] initWithSource:errors
            injectionTime:WKUserScriptInjectionTimeAtDocumentStart forMainFrameOnly:YES]];
        NSString *init = shots.firstObject[@"init"];
        if (init.length) {
            [config.userContentController addUserScript:[[WKUserScript alloc] initWithSource:init
                injectionTime:WKUserScriptInjectionTimeAtDocumentStart forMainFrameOnly:YES]];
        }
        const NSUInteger parallelism = 4;
        for (NSUInteger i = 0; i < shots.count; i += parallelism) @autoreleasepool {
            NSRange range = NSMakeRange(i, MIN(parallelism, shots.count - i));
            NSMutableArray<Render *> *batch = [NSMutableArray array];
            for (NSDictionary *task in [shots subarrayWithRange:range]) {
                NSDictionary *shot = task[@"shot"];
                NSURL *address = [NSURL URLWithString:task[@"url"]];
                if (!address.host) return 1;
                Render *render = [Render new];
                render.script = [@"return " stringByAppendingString:task[@"script"]];
                render.shot = shot;
                NSRect frame = NSMakeRect(0, 0, [shot[@"width"] doubleValue], [shot[@"height"] doubleValue]);
                if (batch.count < pool.count) {
                    render.view = pool[batch.count];
                    render.view.frame = frame;
                } else {
                    render.view = [[WKWebView alloc] initWithFrame:frame configuration:config];
                    [pool addObject:render.view];
                }
                render.view.navigationDelegate = render;
                [batch addObject:render];
                [render.view loadRequest:[NSURLRequest requestWithURL:address
                    cachePolicy:NSURLRequestReloadIgnoringLocalCacheData timeoutInterval:20]];
            }
            NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:20];
            for (Render *render in batch) {
                while (!render.done && deadline.timeIntervalSinceNow > 0) {
                    @autoreleasepool {
                        [NSRunLoop.currentRunLoop runMode:NSDefaultRunLoopMode beforeDate:deadline];
                    }
                }
                if (!render.done) [render fail:@"WebKit navigation or capture timed out"];
                if (render.failed) {
                    for (Render *other in batch) {
                        other.done = YES;
                        other.view.navigationDelegate = nil;
                        [other.view stopLoading];
                    }
                    [pool removeAllObjects];
                    return 1;
                }
            }
        }
        if (fixture && !resetFixture(pool.firstObject)) [pool removeAllObjects];
        return 0;
    }
}
