#import <WebKit/WebKit.h>

// Allow animation frames and pointer events without ordering a window onto the desktop.
@interface ProofWindow : NSWindow
@end
@implementation ProofWindow
- (BOOL)isKeyWindow { return YES; }
- (BOOL)isVisible { return YES; }
- (NSWindowOcclusionState)occlusionState { return NSWindowOcclusionStateVisible; }
@end

@interface Pointer : NSObject <WKScriptMessageHandlerWithReply>
@end

@implementation Pointer
- (void)userContentController:(WKUserContentController *)controller
      didReceiveScriptMessage:(WKScriptMessage *)message
                 replyHandler:(void (^)(id, NSString *))reply {
    WKWebView *view = message.webView;
    if (!message.frameInfo.mainFrame || ![message.body isKindOfClass:NSArray.class] ||
        [message.body count] != 2 || ![message.body[0] isKindOfClass:NSNumber.class] ||
        ![message.body[1] isKindOfClass:NSNumber.class]) { reply(nil, @"Invalid pointer"); return; }
    NSPoint point = NSMakePoint([message.body[0] doubleValue], [message.body[1] doubleValue]);
    if (!view.flipped) point.y = NSHeight(view.bounds) - point.y;
    if (!NSPointInRect(point, view.bounds)) { reply(nil, @"Pointer outside viewport"); return; }
    NSEvent *event = [NSEvent mouseEventWithType:NSEventTypeMouseMoved
        location:[view convertPoint:point toView:nil] modifierFlags:0
        timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:view.window.windowNumber
        context:nil eventNumber:0 clickCount:0 pressure:0];

    // WebKit filters mouseMoved: offscreen. The drag handler forwards the original move event.
    [view mouseDragged:event];
    reply(@YES, nil);
}
@end

@interface Render : NSObject <WKNavigationDelegate>
@property WKWebView *view;
@property NSDictionary *shot;
@property NSString *script;
@property NSUInteger nextStep;
@property BOOL done;
@property BOOL failed;
@end

@implementation Render
- (void)fail:(NSString *)reason {
    fprintf(stderr, "%s: %s\n", [(self.shot[@"viewport"] ?: self.shot[@"file"]) UTF8String], reason.UTF8String);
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

- (void)webView:(WKWebView *)view decidePolicyForNavigationAction:(WKNavigationAction *)action
 decisionHandler:(void (^)(WKNavigationActionPolicy))decide {
    if (self.shot[@"html"] && ![action.request.URL.scheme isEqual:@"about"]) {
        [self fail:@"Unexpected document navigation"];
        decide(WKNavigationActionPolicyCancel);
        return;
    }
    decide(WKNavigationActionPolicyAllow);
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

- (void)save:(NSImage *)image rect:(NSRect)rect scale:(CGFloat)scale {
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
}

- (void)renderPDF:(NSRect)rect {
    WKPDFConfiguration *config = [WKPDFConfiguration new];
    config.rect = rect;
    [self.view createPDFWithConfiguration:config completionHandler:^(NSData *data, NSError *error) {
        if (self.done) return;
        NSString *path = [[self.shot[@"file"] stringByDeletingPathExtension] stringByAppendingPathExtension:@"pdf"];
        NSPDFImageRep *page = data ? [NSPDFImageRep imageRepWithData:data] : nil;
        if (!page || page.pageCount != 1 || ![data writeToFile:path atomically:YES]) {
            [self fail:error.localizedDescription ?: @"Could not create single-page PDF"];
            return;
        }
        NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
            pixelsWide:rect.size.width * 2 pixelsHigh:rect.size.height * 2 bitsPerSample:8 samplesPerPixel:4
            hasAlpha:YES isPlanar:NO colorSpaceName:NSDeviceRGBColorSpace bytesPerRow:0 bitsPerPixel:0];
        [NSGraphicsContext saveGraphicsState];
        NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithBitmapImageRep:bitmap];
        BOOL drawn = [page drawInRect:NSMakeRect(0, 0, bitmap.pixelsWide, bitmap.pixelsHigh)];
        [NSGraphicsContext restoreGraphicsState];
        if (!drawn) { [self fail:@"Could not rasterize PDF"]; return; }
        NSImage *image = [[NSImage alloc] initWithCGImage:bitmap.CGImage size:rect.size];
        [self save:image rect:rect scale:2];
    }];
}

- (void)webView:(WKWebView *)view didFinishNavigation:(WKNavigation *)nav {
    [view callAsyncJavaScript:self.script arguments:@{@"proofStep": @(self.nextStep)} inFrame:nil inContentWorld:WKContentWorld.pageWorld
        completionHandler:^(id state, NSError *error) {
        if (self.done) return;
        NSRect rect = view.bounds;
        if ([state isKindOfClass:NSNumber.class] && self.shot[@"html"]) {
            BOOL pdf = [self.shot[@"pdf"] boolValue];
            CGFloat height = ceil([state doubleValue] * view.pageZoom);
            if (height > (pdf ? rect.size.height : 8192)) { [self fail:@"Document exceeds page"]; return; }
            if (pdf) { [self renderPDF:rect]; return; }
            rect.size.height = MAX(height, rect.size.height);
            view.frame = rect;
        } else if ([state isKindOfClass:NSDictionary.class]) {
            if (state[@"reloadAt"]) {
                self.nextStep = [state[@"reloadAt"] unsignedIntegerValue];
                [view reload];
                return;
            }
            rect = NSIntersectionRect(rect, NSIntegralRect(NSMakeRect([state[@"x"] doubleValue], [state[@"y"] doubleValue],
                [state[@"width"] doubleValue], [state[@"height"] doubleValue])));
            if (NSIsEmptyRect(rect)) { [self fail:@"Empty fixture crop"]; return; }
        } else if (error || ![state isEqual:@"ready"]) {
            [self fail:error.userInfo[@"WKJavaScriptExceptionMessage"] ?: error.localizedDescription ?: [state description]];
            return;
        }
        CGFloat scale = self.shot[@"html"] ? 2 : [self.shot[@"scale"] doubleValue];
        WKSnapshotConfiguration *snapshot = [WKSnapshotConfiguration new];
        snapshot.rect = rect;
        snapshot.snapshotWidth = @(rect.size.width * scale / NSScreen.mainScreen.backingScaleFactor);
        [view takeSnapshotWithConfiguration:snapshot completionHandler:^(NSImage *image, NSError *error) {
            if (self.done) return;
            if (!image) { [self fail:error.localizedDescription]; return; }
            [self save:image rect:rect scale:scale];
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
    BOOL maps = [NSProcessInfo.processInfo.environment[@"PROOF_ARCGIS"] isEqual:@"1"];
    NSMutableArray *patterns = [NSMutableArray arrayWithObject:
        [NSString stringWithFormat:@"^http://127[.]0[.]0[.]1:%@/", url.port]];
    if (maps) {
        for (NSString *host in @[@"basemapstyles-api", @"basemaps-api", @"cdn"])
            [patterns addObject:[NSString stringWithFormat:@"^https://%@[.]arcgis[.]com/", host]];
    }
    NSMutableArray *filters = [NSMutableArray arrayWithObject:
        @{@"trigger": @{@"url-filter": @"^https?://"}, @"action": @{@"type": @"block"}}];
    for (NSString *pattern in patterns)
        [filters addObject:@{@"trigger": @{@"url-filter": pattern}, @"action": @{@"type": @"ignore-previous-rules"}}];
    NSData *data = [NSJSONSerialization dataWithJSONObject:filters options:0 error:nil];
    NSString *json = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    __block BOOL done = NO;
    __block WKContentRuleList *compiled;
    [WKContentRuleListStore.defaultStore compileContentRuleListForIdentifier:
        [NSString stringWithFormat:@"proof-%d-%@", maps, url.port] encodedContentRuleList:json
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
        BOOL documents = shots.firstObject[@"html"] != nil;
        if (documents) config.defaultWebpagePreferences.allowsContentJavaScript = NO;
        config.websiteDataStore = pool.firstObject.configuration.websiteDataStore ?: WKWebsiteDataStore.nonPersistentDataStore;
        if (fixture && !pool.count)
            [config.userContentController addScriptMessageHandlerWithReply:[Pointer new]
                contentWorld:WKContentWorld.pageWorld name:@"proofPointer"];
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
                NSDictionary *shot = documents ? task : task[@"shot"];
                NSURL *address = documents ? nil : [NSURL URLWithString:task[@"url"]];
                if (!documents && !address.host) return 1;
                Render *render = [Render new];
                render.script = documents ?
                    @"await document.fonts.ready; if ([...document.images].some(i=>!i.naturalWidth)) throw Error('Missing document image'); return document.documentElement.scrollHeight"
                    : [@"return " stringByAppendingString:task[@"script"]];
                render.shot = shot;
                NSRect frame = NSMakeRect(0, 0, [shot[@"width"] doubleValue], [shot[@"height"] doubleValue]);
                if (batch.count < pool.count) {
                    render.view = pool[batch.count];
                    render.view.frame = frame;
                } else {
                    render.view = [[WKWebView alloc] initWithFrame:frame configuration:config];
                    [pool addObject:render.view];
                }
                if (fixture) {
                    WKWebView *view = render.view;
                    static NSWindow *window;
                    if (!window) {
                        window = [[ProofWindow alloc] initWithContentRect:view.bounds styleMask:NSWindowStyleMaskBorderless
                            backing:NSBackingStoreBuffered defer:NO];
                        window.acceptsMouseMovedEvents = YES;
                    }
                    [window setContentSize:view.bounds.size];
                    if (window.contentView != view) window.contentView = view;
                    window.alphaValue = 0;
                    window.ignoresMouseEvents = YES;
                    [window makeFirstResponder:view];
                }
                render.view.navigationDelegate = render;
                [batch addObject:render];
                if (documents) {
                    if ([shot[@"pdf"] boolValue]) render.view.pageZoom = 72.0 / 96.0;
                    NSString *policy = @"<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; font-src data:; img-src data:\">";
                    [render.view loadHTMLString:[policy stringByAppendingString:shot[@"html"]] baseURL:nil];
                } else [render.view loadRequest:[NSURLRequest requestWithURL:address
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
